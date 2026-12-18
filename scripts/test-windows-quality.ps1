# Shared Windows quality gate. Both CI and Release execute this exact script.
param(
    [Parameter(Mandatory = $true)][string]$EvidenceRoot,
    [switch]$BuildRelease
)

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Push-Location $root
try {
    $ErrorActionPreference = 'Stop'
    $PSNativeCommandUseErrorActionPreference = $false
    $evidence = [IO.Path]::GetFullPath($EvidenceRoot)
    New-Item -ItemType Directory -Force -Path $evidence | Out-Null
    function Invoke-CheckedCargo {
      param([string]$Name, [string[]]$CargoArgs)
      $log = Join-Path $evidence "$Name.log"
      & cargo @CargoArgs 2>&1 | Tee-Object -FilePath $log
      $code = $LASTEXITCODE
      "EXIT=$code" | Add-Content -LiteralPath $log
      if ($code -ne 0) { throw "$Name failed: $code" }
    }
    function Assert-ExecutedTest {
      param([string]$LogName, [string]$TestName)
      $log = Get-Content -Raw -LiteralPath (Join-Path $evidence "$LogName.log")
      $pattern = '(?m)^test ' + [regex]::Escape($TestName) + ' \.\.\. ok[ \t]*\r?$'
      if ([regex]::Matches($log, $pattern).Count -ne 1) {
        throw "Required native regression must have exactly one successful result in $LogName : $TestName"
      }
    }
    . (Join-Path $PSScriptRoot "windows-build-environment.ps1")
    Initialize-FlashShotWindowsBuild
    $compiler = & rustc -Vv
    if ($LASTEXITCODE -ne 0) { throw "Cannot query Rust compiler." }
    $compiler | Tee-Object -FilePath (Join-Path $evidence "rustc.txt")
    $link = (Get-Command link.exe -ErrorAction Stop).Source
    $cl = (Get-Command cl.exe -ErrorAction Stop).Source
    $cmake = (Get-Command cmake.exe -ErrorAction Stop).Source
    $head = (& git rev-parse HEAD | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve checked-out SHA.' }
    $tree = (& git rev-parse 'HEAD^{tree}' | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve checked-out tree.' }
    @("SHA=$head", "TREE=$tree", "OS=$([Environment]::OSVersion.VersionString)", "CL=$cl", "LINK=$link", "CMAKE=$cmake", "SDK=$env:WindowsSdkDir", "SDK_VERSION=$env:WindowsSDKVersion") + $compiler |
      Tee-Object -FilePath (Join-Path $evidence 'environment.txt')
    Invoke-CheckedCargo -Name 'fmt' -CargoArgs @('fmt','--all','--','--check')
    Invoke-CheckedCargo -Name 'check' -CargoArgs @('check','--workspace','--all-targets','--all-features','--locked','--target','x86_64-pc-windows-msvc')
    Invoke-CheckedCargo -Name 'clippy' -CargoArgs @('clippy','--workspace','--all-targets','--all-features','--locked','--target','x86_64-pc-windows-msvc','--','-D','warnings')
    # Ordinary tests must not inherit native desktop authorization.
    Remove-Item Env:FLASH_SHOT_ALLOW_NATIVE_DESKTOP_TESTS -ErrorAction SilentlyContinue
    Invoke-CheckedCargo -Name 'workspace-tests' -CargoArgs @('test','--workspace','--locked','--target','x86_64-pc-windows-msvc')
    Invoke-CheckedCargo -Name 'workspace-all-features-tests' -CargoArgs @('test','--workspace','--all-features','--locked','--target','x86_64-pc-windows-msvc')

    # The full all-feature workspace already contains the domain/image tests
    # and all seven former app filters. Assert the critical regressions in
    # its actual log instead of compiling and running those subsets again.
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'export_file::tests::windows_destination_without_delete_sharing_is_preserved_and_retryable'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'image::tests::windows_image_exports_preserve_locked_destination_and_retry'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'app::workflow::tests::annotation_document_save_preserves_locked_destination_and_retry'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'app::workflow::file_io::project_save::tests::editable_project_windows_locked_sidecar_restores_png_and_retries'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'app::workflow::file_io::save_target::tests::final_save_project_requires_group_consent_for_pair_and_orphan_sidecar'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'app::workflow::file_io::save_target::tests::final_save_rechecks_members_after_authorization'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'history::b9_tests::history_b9_windows_locked_retention_preserves_files_and_retries'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'history::b9_tests::history_b9_windows_locked_cleanup_index_preserves_committed_registration'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'history::b9_tests::history_b9_windows_direct_limit_retains_locked_entry_and_previous_limit'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'history::b9_tests::history_b9_windows_direct_remove_retains_locked_entry_for_retry'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'app::workflow::exporting::tests::history_b9_all_save_sources_keep_success_and_report_retention_warning'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b4_tests::b4_sparse_white_page_preserves_both_black_rows'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b4_tests::b4_historical_native_fixture_preserves_all_668_rows'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b4_tests::b4_repeating_pattern_has_multiple_informative_alignments'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b4_tests::b4_rejected_frame_preserves_session_and_allows_retry'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11a_tests::b11a_worker_checks_without_mutating_and_commit_reuses_verified_joins'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11a_tests::b11a_cancelled_worker_cannot_mutate_new_session_or_release_its_lease'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11a_tests::b11a_changed_finish_options_revalidate_previously_tolerated_noise'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'app::workflow::scrolling::tests::b11a_append_completion_requires_current_generation_busy_collecting'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11b_tests::b11b_frame_limit_counts_actual_stride_and_rejects_before_claim'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11b_tests::b11b_frame_and_retained_input_limits_preserve_finishable_session'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11b_tests::b11b_output_limits_are_checked_after_exact_join_before_commit'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11b_tests::b11b_scan_budget_cannot_return_partial_or_unchecked_alignment'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11b_tests::b11b_full_rescan_has_per_pair_and_aggregate_limits'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11b_tests::b11b_cancel_and_drop_signal_pending_workers_and_release_pixel_storage'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11b_tests::b11b_cancelled_finish_and_scan_checkpoints_fail_closed'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'scroll::b11b_tests::b11b_finish_rejection_is_recoverable_without_losing_accepted_rows'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'app::workflow::scrolling::tests::b11b_budget_feedback_preserves_finish_and_retry_choices'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'app::render_image::tests::b11b_preview_copy_observes_cancellation_between_rows'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'ocr::command::tests::b5_ocr_stdout_and_stderr_and_both_large_outputs_are_exact'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'ocr::command::tests::b5_ocr_small_output_and_nonzero_exit_are_preserved'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'ocr::command::tests::b5_ocr_output_cap_rejects_instead_of_truncating_success'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'ocr::command::tests::b5_ocr_timeout_reaps_direct_child_and_inherited_pipe_is_bounded'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'ocr::command::tests::b5_ocr_active_and_pre_spawn_cancellation_are_bounded'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'ocr::command::tests::b5_ocr_pipe_read_failure_and_exact_retention_boundary'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'ocr::command::tests::b5_ocr_stop_reaps_a_real_owned_child'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'ocr::command::tests::b5_ocr_read_failure_after_spawn_uses_bounded_cleanup'
    if ($env:FLASH_SHOT_B5_OCR_REQUIRED -eq 'true') {
      if (-not $IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
        throw 'Real OCR support gate requires a disposable hosted Windows runner.'
      }
      # OCR and the shared-reader FFmpeg acceptance slices recheck the real tool.
      # The regular PR/main/Release gate keeps the deterministic child tests.
      function Find-RealTesseract {
        $candidates = @(
          (Join-Path $env:ProgramFiles 'Tesseract-OCR\tesseract.exe'),
          (Join-Path ${env:ProgramFiles(x86)} 'Tesseract-OCR\tesseract.exe')
        )
        foreach ($candidate in $candidates) {
          if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            return (Resolve-Path -LiteralPath $candidate).Path
          }
        }
        $tool = Get-Command tesseract.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($null -ne $tool) { return $tool.Source }
        return $null
      }
      $tesseract = Find-RealTesseract
      if ($null -eq $tesseract) {
        & choco install tesseract --no-progress --yes 2>&1 | Tee-Object -FilePath (Join-Path $evidence 'b5-ocr-install.log')
        if ($LASTEXITCODE -ne 0) { throw 'Tesseract installation failed on the disposable runner.' }
        $tesseract = Find-RealTesseract
      }
      if ($null -eq $tesseract) { throw 'Actual Tesseract is unavailable.' }
      @("PATH=$tesseract", "SHA256=$((Get-FileHash -Algorithm SHA256 -LiteralPath $tesseract).Hash.ToLowerInvariant())") |
        Set-Content -LiteralPath (Join-Path $evidence 'b5-ocr-tool.txt')
      $previousExecutable = $env:FLASH_SHOT_TESSERACT
      $previousRequired = $env:FLASH_SHOT_B5_OCR_REAL_REQUIRED
      try {
        $env:FLASH_SHOT_TESSERACT = $tesseract
        $env:FLASH_SHOT_B5_OCR_REAL_REQUIRED = '1'
        Invoke-CheckedCargo -Name 'b5-ocr-real-support' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','ocr::tests::b5_ocr_real_tesseract_support_when_requested','--','--exact','--nocapture')
        $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 'b5-ocr-real-support.log')
        if ([regex]::Matches($log,'B5_OCR_REAL_SUPPORT_PASS version=tesseract [^\r\n]+ language=eng available=true',[Text.RegularExpressions.RegexOptions]::IgnoreCase).Count -ne 1 -or
            $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;') {
          throw 'Actual OCR version and language check did not produce the required pass evidence.'
        }
        'PASS: actual Tesseract version and English language checked through production OCR runner' |
          Set-Content -LiteralPath (Join-Path $evidence 'b5-ocr-real-gate.txt')
      } finally {
        $env:FLASH_SHOT_TESSERACT = $previousExecutable
        $env:FLASH_SHOT_B5_OCR_REAL_REQUIRED = $previousRequired
      }
    }
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::probe_tests::b5_probe_all_large_output_paths_preserve_exact_bytes'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::probe_tests::b5_probe_caps_reject_without_truncation_and_exact_boundary_succeeds'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::probe_tests::b5_probe_nonzero_device_listing_is_preserved_but_regular_probe_rejects'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::probe_tests::b5_probe_timeout_and_inherited_writers_use_the_same_deadline'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::probe_tests::b5_probe_cancelled_request_stops_child_and_does_not_start_next_probe'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::probe_tests::b5_probe_live_read_error_and_owned_child_reap'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::probe_tests::b5_probe_missing_executable_and_read_only_arguments'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::support::recording_probe::tests::s2b_silent_probe_inspects_all_streams_and_rejects_unexpected_audio'
    foreach ($logName in @('workspace-tests','workspace-all-features-tests')) {
      Assert-ExecutedTest -LogName $logName -TestName 'recording::tests::s2b_dshow_tagged_audio_listing_preserves_names_and_rejects_non_audio'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::tests::s2b_dshow_explicit_type_overrides_legacy_section'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::tests::s2b_dshow_input_context_requires_explicit_audio_type'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_endpoint::tests::s2b_native_render_inventory_has_stable_exact_identity_and_optional_default'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_endpoint::tests::s2b_native_render_inventory_rejects_inconsistent_or_excessive_snapshots'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_pcm::tests::s2b_pcm_formats_preserve_exact_encoding_rate_and_layout'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_pcm::tests::s2b_pcm_formats_reject_malformed_or_unsupported_mix_formats'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_pcm::tests::s2b_pcm_packets_preserve_bytes_silence_and_continuity_flags'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_pcm::tests::s2b_pcm_packets_reject_unknown_flags_lengths_and_excessive_frames'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_pcm::tests::s2b_pcm_contract_matches_windows_sdk_layout_and_packet_flags'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::tests::s2b_native_session_requires_explicit_authorization_and_bounded_exact_identity'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::tests::s2b_native_session_bounds_engine_buffer_before_exposing_session'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::native::tests::s2b_native_mix_format_guard_rejects_null_and_bounded_malformed_headers'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture::tests::s2b_capture_start_read_stop_and_owned_packet_outlives_backend'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture::tests::s2b_capture_silence_preserves_flags_and_invalid_timestamp_never_reads_data'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture::tests::s2b_capture_empty_and_probe_or_acquire_failures_never_release'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture::tests::s2b_capture_malformed_acquisitions_release_zero_and_poison'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture::tests::s2b_capture_release_stop_and_start_failures_do_not_retry'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture::tests::s2b_capture_unwind_releases_zero_and_drop_stops_once'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::transport::tests::s2b_pcm_transport_limits_and_format_are_exact'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::transport::tests::s2b_pcm_transport_fifo_backpressure_preserves_rejected_packet'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::transport::tests::s2b_pcm_transport_finish_drains_and_cancel_after_drain_is_noop'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::transport::tests::s2b_pcm_transport_cancel_discards_and_wakes_receiver'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::transport::tests::s2b_pcm_transport_endpoint_drop_is_terminal_not_graceful'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::transport::tests::s2b_pcm_transport_cross_thread_transfer_finish_and_timeout'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::transport::tests::s2b_pcm_transport_repeated_backpressure_preserves_every_sequence'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::transport::tests::s2b_pcm_transport_mutex_poison_fails_closed'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::named_pipe::tests::s2b_pcm_pipe_partial_and_zero_writes_preserve_exact_bytes'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::named_pipe::tests::s2b_pcm_pipe_deadline_and_cancel_are_terminal'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::named_pipe::tests::s2b_pcm_pipe_failure_does_not_retry_or_round_partial_prefix'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::named_pipe::tests::native::s2b_pcm_pipe_native_early_client_roundtrip_and_eof'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::named_pipe::tests::native::s2b_pcm_pipe_native_connect_timeout_cancel_and_peer_loss'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::named_pipe::tests::native::s2b_pcm_pipe_native_late_client_and_cancelled_write'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::named_pipe::tests::native::s2b_pcm_pipe_native_stalled_reader_has_bounded_failure'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::pipe_stream::tests::s2b_pipe_pump_fifo_silence_and_exact_receipt'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::pipe_stream::tests::s2b_pipe_pump_rejects_continuity_flags_before_writing'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::pipe_stream::tests::s2b_pipe_pump_idle_cancel_abort_and_sink_failure_are_terminal'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture_worker::tests::s2b_capture_worker_prepares_then_starts_stops_and_drains'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture_worker::tests::s2b_capture_worker_cancel_before_start_never_opens_capture'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture_worker::tests::s2b_capture_worker_backpressure_and_consumer_loss_stop_capture'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture_worker::tests::s2b_capture_worker_pending_packet_survives_stop_and_backpressure'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture_worker::tests::s2b_capture_worker_errors_never_publish_normal_finish'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture_worker::tests::s2b_capture_worker_timeout_keeps_join_handle_and_preparation_expires'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::capture_worker::tests::s2b_capture_worker_running_cancel_wakes_fifo_and_joins'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::audio_pipeline::tests::s2b_audio_pipeline_prepares_before_start_and_drains_exact_receipts'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::audio_pipeline::tests::s2b_audio_pipeline_setup_or_child_spawn_failure_never_starts_capture'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::audio_pipeline::tests::s2b_audio_pipeline_early_pipe_exit_cancels_capture'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::audio_pipeline::tests::s2b_audio_pipeline_capture_or_stop_error_never_publishes_receipt'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::audio_pipeline::tests::s2b_audio_pipeline_rejects_empty_or_unequal_receipts'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::audio_pipeline::tests::s2b_audio_pipeline_join_timeout_retains_unfinished_capture'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::audio_pipeline::tests::s2b_audio_pipeline_native_pipe_exact_bytes_and_eof'
      Assert-ExecutedTest -LogName $logName -TestName 'audio_session::audio_pipeline::tests::s2b_audio_pipeline_poll_join_pending_preserves_normal_finish'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_command_exact_pcm_and_explicit_mapping'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_authorization_and_pause_gain_gate'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_waits_for_eof_and_polls_child_while_draining'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_prepare_spawn_and_start_fail_cleanup'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_early_child_or_audio_failure_cannot_succeed'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_drain_timeout_cleanup_and_finalization_failures'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_real_process_adapter_reaps_after_audio_join'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_phase_marks_first_progress_before_stop'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_phase_allows_late_first_progress_and_natural_exit'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_evidence_requires_published_and_joined_worker'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_evidence_requires_successful_thread_join'
      Assert-ExecutedTest -LogName $logName -TestName 'recording::native_audio::tests::s2b_native_recording_eof_timeout_and_failed_receipt_after_exit_are_rejected'
    }
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::support::recording_probe::tests::s2b_audio_probe_requires_exactly_one_valid_aac_track'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::recording_acceptance::tests::s2b_audio_acceptance_requires_explicit_authorization_and_exact_configuration'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::recording_acceptance::tests::s2b_audio_acceptance_never_substitutes_a_missing_candidate'
    if ($env:FLASH_SHOT_S2B_NATIVE_CAPTURE_REQUIRED -eq 'true') {
      if (-not $IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
        throw 'Native WASAPI capture lifecycle gate requires a disposable hosted Windows runner.'
      }
      $previousCaptureRequired = $env:FLASH_SHOT_S2B_NATIVE_CAPTURE_REQUIRED
      try {
        $env:FLASH_SHOT_S2B_NATIVE_CAPTURE_REQUIRED = '1'
        Invoke-CheckedCargo -Name 's2b-native-capture' -CargoArgs @('test','--locked','-p','flash-shot-infra-windows','--lib','--target','x86_64-pc-windows-msvc','audio_session::tests::s2b_native_capture_lifecycle_when_requested','--','--exact','--nocapture')
        $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2b-native-capture.log')
        $blocked = [regex]::Matches($log,'S2B_NATIVE_CAPTURE_BLOCKED no_default=true active_count=([0-9]+) capture_started=false')
        $started = [regex]::Matches($log,'S2B_NATIVE_CAPTURE_LIFECYCLE_STARTED packets=([01]) stopped=true persisted=false')
        if ($log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or ($blocked.Count + $started.Count) -ne 1) {
          throw 'Native WASAPI capture lifecycle evidence is missing or ambiguous.'
        }
        if ($blocked.Count -eq 1) {
          if ([int]$blocked[0].Groups[1].Value -gt 1024) { throw 'Invalid active render endpoint count.' }
          'BLOCKED: no default render endpoint; capture lifecycle and packets not verified' | Set-Content -LiteralPath (Join-Path $evidence 's2b-native-capture-gate.txt')
        } elseif ($started[0].Groups[1].Value -eq '0') {
          'PASS: native Start/Stop only; BLOCKED: no packet observed; no samples persisted' | Set-Content -LiteralPath (Join-Path $evidence 's2b-native-capture-gate.txt')
        } else {
          'PASS: native Start/Stop and one bounded packet; no samples persisted; no end-to-end verification' | Set-Content -LiteralPath (Join-Path $evidence 's2b-native-capture-gate.txt')
        }
      } finally {
        $env:FLASH_SHOT_S2B_NATIVE_CAPTURE_REQUIRED = $previousCaptureRequired
      }
    }
    if ($env:FLASH_SHOT_S2B_NATIVE_SESSION_REQUIRED -eq 'true') {
      if (-not $IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
        throw 'Native WASAPI preparation gate requires a disposable hosted Windows runner.'
      }
      $previousSessionRequired = $env:FLASH_SHOT_S2B_NATIVE_SESSION_REQUIRED
      try {
        $env:FLASH_SHOT_S2B_NATIVE_SESSION_REQUIRED = '1'
        Invoke-CheckedCargo -Name 's2b-native-session' -CargoArgs @('test','--locked','-p','flash-shot-infra-windows','--lib','--target','x86_64-pc-windows-msvc','audio_session::tests::s2b_native_session_preparation_when_requested','--','--exact','--nocapture')
        $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2b-native-session.log')
        $blocked = [regex]::Matches($log,'S2B_NATIVE_SESSION_BLOCKED no_default=true active_count=([0-9]+) capture_started=false')
        $prepared = [regex]::Matches($log,'S2B_NATIVE_SESSION_PREPARED rate=([0-9]+) channels=([12]) buffer_frames=([0-9]+) capture_started=false')
        if ($log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or ($blocked.Count + $prepared.Count) -ne 1) {
          throw 'Native WASAPI preparation evidence is missing or ambiguous.'
        }
        if ($blocked.Count -eq 1) {
          if ([int]$blocked[0].Groups[1].Value -gt 1024) { throw 'Invalid active render endpoint count.' }
          'BLOCKED: no default render endpoint; preparation not verified; capture not started' | Set-Content -LiteralPath (Join-Path $evidence 's2b-native-session-gate.txt')
        } else {
          $rate = [int]$prepared[0].Groups[1].Value
          $frames = [int]$prepared[0].Groups[3].Value
          if ($rate -lt 8000 -or $rate -gt 192000 -or $frames -lt 1 -or $frames -gt $rate) { throw 'Invalid prepared WASAPI engine metadata.' }
          'PASS: shared loopback preparation only; capture not started' | Set-Content -LiteralPath (Join-Path $evidence 's2b-native-session-gate.txt')
        }
      } finally {
        $env:FLASH_SHOT_S2B_NATIVE_SESSION_REQUIRED = $previousSessionRequired
      }
    }
    if ($env:FLASH_SHOT_S2B_CORE_AUDIO_REQUIRED -eq 'true') {
      if (-not $IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
        throw 'Native render endpoint metadata gate requires a disposable hosted Windows runner.'
      }
      $previousCoreAudioReport = $env:FLASH_SHOT_S2B_CORE_AUDIO_REPORT
      $coreAudioReportPath = Join-Path $evidence 's2b-core-audio-inventory.json'
      try {
        $env:FLASH_SHOT_S2B_CORE_AUDIO_REPORT = $coreAudioReportPath
        Invoke-CheckedCargo -Name 's2b-core-audio-inventory' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::probe_tests::s2b_real_native_render_inventory_when_requested','--','--exact','--nocapture')
        $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2b-core-audio-inventory.log')
        $report = Get-Content -Raw -LiteralPath $coreAudioReportPath | ConvertFrom-Json
        $ids = @($report.active_endpoint_ids)
        $defaultPresent = $null -ne $report.default_endpoint_id
        $expectedMarker = "S2B_CORE_AUDIO_INVENTORY_PASS active_endpoints=$($ids.Count) default_present=$($defaultPresent.ToString().ToLowerInvariant()) loopback_verified=false"
        if ([regex]::Matches($log,[regex]::Escape($expectedMarker)).Count -ne 1 -or
            $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
            $report.schema_version -ne 1 -or $report.source -cne 'Windows Core Audio IMMDeviceEnumerator' -or
            $report.flow -cne 'render' -or $report.state -cne 'active' -or $report.default_role -cne 'multimedia' -or
            $report.native_loopback_verified -ne $false -or $report.capture_performed -ne $false -or $report.capture_verified -ne $false -or
            ($defaultPresent -and $ids -cnotcontains $report.default_endpoint_id) -or
            $ids.Count -gt 1024 -or @($ids | Where-Object { [string]::IsNullOrWhiteSpace($_) }).Count -ne 0) {
          throw 'Native Core Audio inventory evidence is invalid.'
        }
        'PASS: active native render endpoint inventory only; BLOCKED: loopback capture not verified' |
          Set-Content -LiteralPath (Join-Path $evidence 's2b-core-audio-inventory-gate.txt')
      } finally {
        $env:FLASH_SHOT_S2B_CORE_AUDIO_REPORT = $previousCoreAudioReport
      }
    }
    if ($env:FLASH_SHOT_S2B_PIPE_REQUIRED -eq 'true' -and $env:FLASH_SHOT_B5_PROBE_REQUIRED -ne 'true') {
      throw 'Real FFmpeg PCM pipe gate requires the real FFmpeg support gate.'
    }
    if ($env:FLASH_SHOT_S2B_NATIVE_MEDIA_REQUIRED -eq 'true' -and $env:FLASH_SHOT_B5_PROBE_REQUIRED -ne 'true') {
      throw 'Native audio media gate requires real FFmpeg support.'
    }
    if ($env:FLASH_SHOT_S2C_NATIVE_FAILURE_REQUIRED -eq 'true' -and $env:FLASH_SHOT_S2B_NATIVE_MEDIA_REQUIRED -ne 'true') {
      throw 'Native audio failure/retry gate requires the baseline native media gate.'
    }
    if ($env:FLASH_SHOT_S2C_UNAVAILABLE_ENDPOINT_REQUIRED -eq 'true' -and $env:FLASH_SHOT_S2C_NATIVE_FAILURE_REQUIRED -ne 'true') {
      throw 'Unavailable endpoint gate requires the active audio failure/retry gate.'
    }
    if ($env:FLASH_SHOT_S2C_START_FAILURE_REQUIRED -eq 'true' -and $env:FLASH_SHOT_S2C_UNAVAILABLE_ENDPOINT_REQUIRED -ne 'true') {
      throw 'Native Start failure gate requires the unavailable endpoint gate.'
    }
    if ($env:FLASH_SHOT_S2C_FFMPEG_SPAWN_FAILURE_REQUIRED -eq 'true' -and $env:FLASH_SHOT_S2C_UNAVAILABLE_ENDPOINT_REQUIRED -ne 'true') {
      throw 'FFmpeg spawn failure gate requires the unavailable endpoint gate.'
    }
    if ($env:FLASH_SHOT_S2C_FFMPEG_EARLY_EXIT_REQUIRED -eq 'true' -and $env:FLASH_SHOT_S2C_NATIVE_FAILURE_REQUIRED -ne 'true') {
      throw 'FFmpeg early exit gate requires the active audio failure/retry gate.'
    }
    if ($env:FLASH_SHOT_B5_PROBE_REQUIRED -eq 'true') {
      if (-not $IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
        throw 'Real FFmpeg support gate requires a disposable hosted Windows runner.'
      }
      # No display, camera or audio-device input is opened by this check.
      function Find-RealFfmpeg {
        # Prefer the installed binary, not a Chocolatey shim.
        $chocoRoot = $env:ChocolateyInstall
        if ($chocoRoot) {
          $tools = Join-Path $chocoRoot 'lib\ffmpeg\tools'
          if (Test-Path -LiteralPath $tools -PathType Container) {
            $binaries = @(Get-ChildItem -LiteralPath $tools -Filter ffmpeg.exe -Recurse -File)
            if ($binaries.Count -gt 1) { throw 'Ambiguous installed FFmpeg binaries.' }
            if ($binaries.Count -eq 1) { return $binaries[0].FullName }
          }
        }
        $tool = Get-Command ffmpeg.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($null -ne $tool -and (-not $chocoRoot -or
            -not $tool.Source.StartsWith((Join-Path $chocoRoot 'bin\'), [StringComparison]::OrdinalIgnoreCase))) {
          return (Resolve-Path -LiteralPath $tool.Source).Path
        }
        return $null
      }
      $ffmpeg = Find-RealFfmpeg
      if ($null -eq $ffmpeg) {
        & choco install ffmpeg --no-progress --yes 2>&1 | Tee-Object -FilePath (Join-Path $evidence 'b5-probe-install.log')
        if ($LASTEXITCODE -ne 0) { throw 'FFmpeg installation failed on the disposable runner.' }
        $ffmpeg = Find-RealFfmpeg
      }
      if ($null -eq $ffmpeg) { throw 'Actual FFmpeg executable is unavailable.' }
      $toolHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpeg).Hash.ToLowerInvariant()
      @("PATH=$ffmpeg", "SHA256=$toolHash") | Set-Content -LiteralPath (Join-Path $evidence 'b5-probe-tool.txt')
      $previousExecutable = $env:FLASH_SHOT_FFMPEG
      $previousRequired = $env:FLASH_SHOT_B5_PROBE_REAL_REQUIRED
      try {
        $env:FLASH_SHOT_FFMPEG = $ffmpeg
        $env:FLASH_SHOT_B5_PROBE_REAL_REQUIRED = '1'
        Invoke-CheckedCargo -Name 'b5-probe-real-support' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::probe_tests::b5_probe_real_ffmpeg_support_when_requested','--','--exact','--nocapture')
        $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 'b5-probe-real-support.log')
        if ([regex]::Matches($log,'B5_PROBE_REAL_SUPPORT_PASS version=[^\r\n]+ inputs=[1-9][0-9]* display=true').Count -ne 1 -or
            $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;') {
          throw 'Actual FFmpeg support check did not produce required pass evidence.'
        }
        if ($env:FLASH_SHOT_S2B_NATIVE_MEDIA_REQUIRED -eq 'true') {
          $previousNativeMedia = $env:FLASH_SHOT_S2B_NATIVE_MEDIA_ROOT
          $nativeMediaRoot = Join-Path $evidence 's2b-native-audio-media'
          try {
            $env:FLASH_SHOT_S2B_NATIVE_MEDIA_ROOT = $nativeMediaRoot
            $ffprobe = Join-Path (Split-Path -Parent $ffmpeg) 'ffprobe.exe'
            if (-not (Test-Path -LiteralPath $ffprobe -PathType Leaf)) { throw 'Actual FFprobe executable is unavailable.' }
            $probeHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobe).Hash.ToLowerInvariant()
            Invoke-CheckedCargo -Name 's2b-native-audio-media' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::native_audio::real_media::s2b_real_native_audio_media_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2b-native-audio-media.log')
            $report = Get-Content -Raw -LiteralPath (Join-Path $nativeMediaRoot 'report.json') | ConvertFrom-Json
            if ([regex]::Matches($log,'S2B_NATIVE_AUDIO_MEDIA_PASS synthetic=true full_decode=true worker_joined=true early_failure_rejected=true physical_capture=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 5 -or $report.source -cne 'synthetic_pcm_capture_worker_windows_named_pipe_lavfi' -or
                $report.physical_capture_performed -ne $false -or $report.av_sync_verified -ne $false -or $report.gain_verified -ne $false -or
                $report.full_decode -ne $true -or $report.worker_joined -ne $true -or $report.staging_absent -ne $true -or
                $report.early_failure_rejected -ne $true -or $report.failure_resources_released -ne $true -or
                [string]::IsNullOrWhiteSpace($report.ffmpeg_version) -or $report.video_codec -cne 'h264' -or $report.audio_codec -cne 'aac' -or
                $report.width -ne 160 -or $report.height -ne 120 -or $report.audio_sample_rate -ne 48000 -or $report.audio_channels -ne 1 -or
                $report.audio_duration_seconds -lt 0.25 -or $report.audio_duration_seconds -gt 12.5 -or
                $report.video_duration_seconds -le 0 -or $report.video_duration_seconds -gt 30 -or
                $report.container_duration_seconds -le 0 -or $report.container_duration_seconds -gt 30 -or
                $report.decoded_samples -lt 12000 -or $report.decoded_samples -gt 720000 -or
                $report.decoded_rms -le 2000 -or $report.decoded_rms -ge 15000 -or $report.decoded_peak -le 3000 -or $report.decoded_peak -gt 32768) {
              throw 'Actual native audio media evidence is invalid.'
            }
            $timeline = $report.pcm_timeline
            $progress = $report.ffmpeg_final_progress
            if ($null -eq $timeline -or $null -eq $progress -or
                $timeline.packets -lt 1 -or $timeline.packets -gt 1200 -or
                $timeline.frames -ne (480 * $timeline.packets) -or $timeline.bytes -ne (2 * $timeline.frames) -or
                $timeline.sample_rate_hz -ne 48000 -or $timeline.positioned_packets -ne 0 -or
                $timeline.unpositioned_packets -ne $timeline.packets -or $timeline.timestamp_error_packets -ne 0 -or
                $timeline.discontinuity_packets -ne 0 -or $timeline.position_overflow_packets -ne 0 -or
                $null -ne $timeline.first_position -or $null -ne $timeline.last_position -or $null -ne $timeline.last_end_device_frame -or
                $timeline.device_gap_frames -ne 0 -or $timeline.device_overlap_frames -ne 0 -or $timeline.qpc_regressions -ne 0 -or
                $progress.finished -ne $true -or $progress.frame -le 0 -or
                ($null -ne $progress.output_time_us -and $progress.output_time_us -lt 0)) {
              throw 'Native audio recording timing receipt is invalid.'
            }
            $phase = $report.phase_timing
            $stopProgress = $report.ffmpeg_progress_at_stop
            if ($null -eq $phase -or $phase.clock -cne 'session_monotonic_elapsed' -or
                $null -eq $stopProgress -or $stopProgress.frame -lt 15 -or $stopProgress.finished -ne $false -or
                ($null -ne $stopProgress.output_time_us -and $stopProgress.output_time_us -lt 0)) {
              throw 'Native audio recording phase observation is invalid.'
            }
            $phaseOrder = @('input_prepared_us', 'child_spawned_us', 'audio_started_us', 'started_event_sent_us',
                'stop_observed_us', 'audio_stop_request_returned_us', 'audio_join_confirmed_us',
                'final_progress_observed_us')
            $previous = 0
            foreach ($name in $phaseOrder) {
              $offset = $phase.$name
              if ($null -eq $offset -or $offset -lt $previous) {
                throw "Native audio recording phase order is invalid: $name"
              }
              $previous = $offset
            }
            if ($null -eq $phase.first_video_progress_observed_us -or
                $phase.first_video_progress_observed_us -lt $phase.started_event_sent_us -or
                $phase.first_video_progress_observed_us -gt $phase.stop_observed_us -or
                $null -ne $phase.graceful_stop_started_us -or
                $null -eq $phase.child_exit_confirmed_us -or
                $phase.child_exit_confirmed_us -lt $phase.audio_stop_request_returned_us -or
                $phase.child_exit_confirmed_us -gt $phase.final_progress_observed_us) {
              throw 'Native audio first video/child exit observation is invalid.'
            }
            $encoded = $report.encoded_stream_timing
            $diagnostics = $report.timeline_diagnostics
            foreach ($track in @($encoded.video, $encoded.audio)) {
              if ($null -eq $track -or $null -eq $track.start_pts -or $null -eq $track.end_pts -or
                  $track.time_base_numerator -le 0 -or $track.time_base_denominator -le 0 -or $track.duration_ts -le 0 -or
                  [decimal]$track.end_pts -ne ([decimal]$track.start_pts + [decimal]$track.duration_ts)) {
                throw 'Native audio encoded stream timing is invalid.'
              }
            }
            $videoBase = [double]$encoded.video.time_base_numerator / $encoded.video.time_base_denominator
            $audioBase = [double]$encoded.audio.time_base_numerator / $encoded.audio.time_base_denominator
            $videoSeconds = $encoded.video.duration_ts * $videoBase
            $audioSeconds = $encoded.audio.duration_ts * $audioBase
            $pcmSeconds = $timeline.frames / [double]$timeline.sample_rate_hz
            $aacFrameSeconds = 1024.0 / $timeline.sample_rate_hz
            if ([math]::Abs($pcmSeconds - $audioSeconds) -gt ($aacFrameSeconds + 0.000000001) -or
                [math]::Abs($videoSeconds - $audioSeconds) -gt ((1.0 / 15.0) + $aacFrameSeconds + 0.000000001)) {
              throw 'Native synthetic recording did not conserve PCM duration or fixture endpoints.'
            }
            $checks = [ordered]@{
              pcm_accepted_duration_seconds = $pcmSeconds
              pcm_minus_encoded_audio_duration_seconds = $pcmSeconds - $audioSeconds
              video_minus_audio_duration_seconds = $videoSeconds - $audioSeconds
              video_minus_audio_start_seconds = $encoded.video.start_pts * $videoBase - $encoded.audio.start_pts * $audioBase
              video_minus_audio_end_seconds = $encoded.video.end_pts * $videoBase - $encoded.audio.end_pts * $audioBase
            }
            if ($null -eq $encoded -or $null -eq $diagnostics -or
                [math]::Abs($report.video_duration_seconds - $videoSeconds) -gt 0.000001 -or
                [math]::Abs($report.audio_duration_seconds - $audioSeconds) -gt 0.000001) {
              throw 'Native media track duration is inconsistent.'
            }
            foreach ($name in $checks.Keys) {
              if ($null -eq $diagnostics.$name -or [math]::Abs($diagnostics.$name - $checks[$name]) -gt 0.000001) {
                throw "Native media timeline diagnostic is inconsistent: $name"
              }
            }
            $media = Join-Path $nativeMediaRoot 'synthetic.mp4'
            $raw = Join-Path $nativeMediaRoot 'decoded.pcm'
            if ($report.media_bytes -le 0 -or (Get-Item -LiteralPath $media).Length -ne $report.media_bytes -or
                (Get-Item -LiteralPath $raw).Length -ne (2 * $report.decoded_samples) -or
                (Test-Path -LiteralPath (Join-Path $nativeMediaRoot 'rejected.mp4')) -or
                @(Get-ChildItem -LiteralPath $nativeMediaRoot -Force | Where-Object { $_.Name.Contains('.part-') }).Count -ne 0) {
              throw 'Actual native audio media artifacts are invalid.'
            }
            [ordered]@{ffmpeg_sha256=$toolHash; ffprobe_sha256=$probeHash; media_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $media).Hash.ToLowerInvariant(); pcm_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $raw).Hash.ToLowerInvariant()} |
              ConvertTo-Json | Set-Content -LiteralPath (Join-Path $nativeMediaRoot 'hashes.json')
            'PASS: synthetic PCM worker, actual FFmpeg H.264/AAC MP4, full decode and failure cleanup; physical audio, gain and AV sync not verified' |
              Set-Content -LiteralPath (Join-Path $nativeMediaRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2B_NATIVE_MEDIA_ROOT = $previousNativeMedia
          }
        }
        if ($env:FLASH_SHOT_S2C_NATIVE_FAILURE_REQUIRED -eq 'true') {
          $previousFailureRoot = $env:FLASH_SHOT_S2C_NATIVE_FAILURE_ROOT
          $failureRoot = Join-Path $evidence 's2c-native-failure-retry'
          try {
            $env:FLASH_SHOT_S2C_NATIVE_FAILURE_ROOT = $failureRoot
            Invoke-CheckedCargo -Name 's2c-native-failure-retry' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::native_audio::real_media::s2c_real_native_audio_failure_and_retry_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2c-native-failure-retry.log')
            $report = Get-Content -Raw -LiteralPath (Join-Path $failureRoot 'report.json') | ConvertFrom-Json
            if ([regex]::Matches($log,'S2C_NATIVE_AUDIO_FAILURE_RETRY_PASS synthetic=true failed_after_video=true cleanup=true retry=true physical_capture=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 1 -or $report.source -cne 'synthetic_pcm_read_failure_windows_native_recording_worker' -or
                $report.physical_capture_performed -ne $false -or $report.failure_video_frame -lt 15 -or
                $report.failure_message -cnotmatch 'synthetic injected PCM read failure' -or
                $null -eq $report.failure_elapsed_ms -or $report.failure_elapsed_ms -lt 0 -or $report.failure_elapsed_ms -gt 25000 -or
                $report.retry_pcm_packets -lt 1 -or $report.retry_pcm_packets -gt 1200 -or
                $report.retry_pcm_frames -ne (480 * $report.retry_pcm_packets) -or $report.retry_pcm_bytes -ne (2 * $report.retry_pcm_frames)) {
              throw 'Actual active audio failure/retry receipt is invalid.'
            }
            foreach ($name in @('failure_staging_removed','failure_resources_released','failure_worker_joined',
                'failure_output_absent','failure_event_confirmed','failure_native_evidence_absent',
                'retry_same_destination','retry_worker_joined','retry_finished_event_confirmed','retry_full_decode',
                'staging_absent','unrelated_file_unchanged')) {
              if ($report.$name -ne $true) { throw "Missing active audio failure/retry guarantee: $name" }
            }
            $encoded = $report.retry_encoded_stream_timing
            foreach ($track in @($encoded.video, $encoded.audio)) {
              if ($null -eq $track -or $null -eq $track.start_pts -or $null -eq $track.end_pts -or
                  $track.time_base_numerator -le 0 -or $track.time_base_denominator -le 0 -or $track.duration_ts -le 0 -or
                  [decimal]$track.end_pts -ne ([decimal]$track.start_pts + [decimal]$track.duration_ts)) {
                throw 'Retry encoded stream timing is invalid.'
              }
            }
            $videoSeconds = $encoded.video.duration_ts * ([double]$encoded.video.time_base_numerator / $encoded.video.time_base_denominator)
            $audioSeconds = $encoded.audio.duration_ts * ([double]$encoded.audio.time_base_numerator / $encoded.audio.time_base_denominator)
            $aacFrameSeconds = 1024.0 / 48000.0
            if ([math]::Abs($report.retry_pcm_frames / 48000.0 - $audioSeconds) -gt ($aacFrameSeconds + 0.000000001) -or
                [math]::Abs($videoSeconds - $audioSeconds) -gt ((1.0 / 15.0) + $aacFrameSeconds + 0.000000001) -or
                $null -eq $report.retry_audio_duration_seconds -or $null -eq $report.retry_video_duration_seconds -or
                [math]::Abs($report.retry_audio_duration_seconds - $audioSeconds) -gt 0.000001 -or
                [math]::Abs($report.retry_video_duration_seconds - $videoSeconds) -gt 0.000001) {
              throw 'Retry PCM or encoded track durations differ.'
            }
            $media = Join-Path $failureRoot 'retry.mp4'
            $sentinel = Join-Path $failureRoot 'unrelated.txt'
            $actualNames = @(Get-ChildItem -LiteralPath $failureRoot -Force | ForEach-Object { $_.Name } | Sort-Object)
            if ($report.retry_media_bytes -le 0 -or (Get-Item -LiteralPath $media).Length -ne $report.retry_media_bytes -or
                (Get-Content -Raw -LiteralPath $sentinel) -cne 'preserve unrelated file' -or
                ($actualNames -join '|') -cne 'report.json|retry.mp4|unrelated.txt') {
              throw 'Active failure/retry artifacts are invalid.'
            }
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpeg).Hash.ToLowerInvariant() -cne $toolHash -or
                (Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobe).Hash.ToLowerInvariant() -cne $probeHash) {
              throw 'The FFmpeg/FFprobe binary identity changed between native tests.'
            }
            [ordered]@{ffmpeg_sha256=$toolHash; ffprobe_sha256=$probeHash; media_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $media).Hash.ToLowerInvariant()} |
              ConvertTo-Json | Set-Content -LiteralPath (Join-Path $failureRoot 'hashes.json')
            'PASS: active synthetic PCM read failure, worker/process cleanup and same-destination retry; physical audio not verified' |
              Set-Content -LiteralPath (Join-Path $failureRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2C_NATIVE_FAILURE_ROOT = $previousFailureRoot
          }
        }
        if ($env:FLASH_SHOT_S2C_UNAVAILABLE_ENDPOINT_REQUIRED -eq 'true') {
          $previousUnavailableRoot = $env:FLASH_SHOT_S2C_UNAVAILABLE_ENDPOINT_ROOT
          $unavailableRoot = Join-Path $evidence 's2c-unavailable-endpoint-retry'
          try {
            $env:FLASH_SHOT_S2C_UNAVAILABLE_ENDPOINT_ROOT = $unavailableRoot
            Invoke-CheckedCargo -Name 's2c-unavailable-endpoint-retry' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::native_audio::real_media::unavailable_endpoint::s2c_real_unavailable_endpoint_and_retry_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2c-unavailable-endpoint-retry.log')
            $report = Get-Content -Raw -LiteralPath (Join-Path $unavailableRoot 'report.json') | ConvertFrom-Json
            if ([regex]::Matches($log,'S2C_UNAVAILABLE_ENDPOINT_RETRY_PASS actual_get_device=true cases=2 cleanup=true synthetic_retry=true physical_capture=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 1 -or $report.source -cne 'actual_core_audio_get_device_rejection_and_synthetic_retry' -or
                $report.physical_capture_performed -ne $false -or $report.endpoint_absent_from_active_inventory -ne $true -or
                $null -eq $report.active_render_endpoint_count -or $report.active_render_endpoint_count -lt 0 -or $report.active_render_endpoint_count -gt 1024 -or
                $report.default_multimedia_present -isnot [bool] -or $report.retry_source -cne 'synthetic_pcm') {
              throw 'Actual unavailable endpoint receipt is invalid.'
            }
            foreach ($name in @('absent_destination','occupied_destination')) {
              $case = $report.$name
              if ($null -eq $case -or $case.existing_destination -ne ($name -ceq 'occupied_destination') -or
                  $case.failure_message -cnotmatch 'WASAPI GetDevice failed \(HRESULT 0x[0-9a-f]{8}\)' -or
                  $null -eq $case.elapsed_ms -or $case.elapsed_ms -lt 0 -or $case.elapsed_ms -gt 25000) {
                throw "Invalid actual endpoint rejection: $name"
              }
              foreach ($flag in @('destination_preserved','staging_removed','resources_released','worker_joined','only_failed_event','native_evidence_absent')) {
                if ($case.$flag -ne $true) { throw "Missing endpoint rejection guarantee: $name / $flag" }
              }
            }
            foreach ($flag in @('retry_same_destination','retry_worker_joined','retry_finished_event_confirmed','retry_full_decode','existing_destination_unchanged','staging_absent')) {
              if ($report.$flag -ne $true) { throw "Missing unavailable endpoint retry guarantee: $flag" }
            }
            if ($report.retry_pcm_packets -lt 1 -or $report.retry_pcm_packets -gt 1200 -or
                $report.retry_pcm_frames -ne (480 * $report.retry_pcm_packets) -or $report.retry_pcm_bytes -ne (2 * $report.retry_pcm_frames)) {
              throw 'Unavailable endpoint retry PCM receipt is invalid.'
            }
            $encoded = $report.retry_encoded_stream_timing
            foreach ($track in @($encoded.video, $encoded.audio)) {
              if ($null -eq $track -or $null -eq $track.start_pts -or $null -eq $track.end_pts -or
                  $track.time_base_numerator -le 0 -or $track.time_base_denominator -le 0 -or $track.duration_ts -le 0 -or
                  [decimal]$track.end_pts -ne ([decimal]$track.start_pts + [decimal]$track.duration_ts)) {
                throw 'Unavailable endpoint retry encoded timing is invalid.'
              }
            }
            $videoSeconds = $encoded.video.duration_ts * ([double]$encoded.video.time_base_numerator / $encoded.video.time_base_denominator)
            $audioSeconds = $encoded.audio.duration_ts * ([double]$encoded.audio.time_base_numerator / $encoded.audio.time_base_denominator)
            $aacFrameSeconds = 1024.0 / 48000.0
            if ([math]::Abs($report.retry_pcm_frames / 48000.0 - $audioSeconds) -gt ($aacFrameSeconds + 0.000000001) -or
                [math]::Abs($videoSeconds - $audioSeconds) -gt ((1.0 / 15.0) + $aacFrameSeconds + 0.000000001) -or
                $null -eq $report.retry_audio_duration_seconds -or $null -eq $report.retry_video_duration_seconds -or
                [math]::Abs($report.retry_audio_duration_seconds - $audioSeconds) -gt 0.000001 -or
                [math]::Abs($report.retry_video_duration_seconds - $videoSeconds) -gt 0.000001) {
              throw 'Unavailable endpoint retry durations differ.'
            }
            $media = Join-Path $unavailableRoot 'retry.mp4'
            $existing = Join-Path $unavailableRoot 'existing.mp4'
            $actualNames = @(Get-ChildItem -LiteralPath $unavailableRoot -Force | ForEach-Object { $_.Name } | Sort-Object)
            if ($report.retry_media_bytes -le 0 -or (Get-Item -LiteralPath $media).Length -ne $report.retry_media_bytes -or
                (Get-Content -Raw -LiteralPath $existing) -cne 'preserve existing destination' -or
                ($actualNames -join '|') -cne 'existing.mp4|report.json|retry.mp4') {
              throw 'Unavailable endpoint retry artifacts are invalid.'
            }
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpeg).Hash.ToLowerInvariant() -cne $toolHash -or
                (Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobe).Hash.ToLowerInvariant() -cne $probeHash) {
              throw 'The FFmpeg/FFprobe binary identity changed during endpoint tests.'
            }
            [ordered]@{ffmpeg_sha256=$toolHash; ffprobe_sha256=$probeHash; media_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $media).Hash.ToLowerInvariant(); existing_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $existing).Hash.ToLowerInvariant()} |
              ConvertTo-Json | Set-Content -LiteralPath (Join-Path $unavailableRoot 'hashes.json')
            'PASS: actual Core Audio lookup rejection, absent/existing destination preservation, cleanup and synthetic retry; physical audio not verified' |
              Set-Content -LiteralPath (Join-Path $unavailableRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2C_UNAVAILABLE_ENDPOINT_ROOT = $previousUnavailableRoot
          }
        }
        if ($env:FLASH_SHOT_S2C_START_FAILURE_REQUIRED -eq 'true') {
          $previousStartFailureRoot = $env:FLASH_SHOT_S2C_START_FAILURE_ROOT
          $startFailureRoot = Join-Path $evidence 's2c-native-start-failure-retry'
          try {
            $env:FLASH_SHOT_S2C_START_FAILURE_ROOT = $startFailureRoot
            Invoke-CheckedCargo -Name 's2c-native-start-failure-retry' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::native_audio::real_media::start_failure::s2c_real_native_start_failure_and_retry_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2c-native-start-failure-retry.log')
            $report = Get-Content -Raw -LiteralPath (Join-Path $startFailureRoot 'report.json') | ConvertFrom-Json
            if ([regex]::Matches($log,'S2C_NATIVE_START_FAILURE_RETRY_PASS synthetic=true failed_after_spawn=true cleanup=true retry=true physical_capture=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 1 -or $report.source -cne 'synthetic_pcm_start_failure_after_actual_tracked_ffmpeg_spawn' -or
                $report.physical_capture_performed -ne $false -or
                $report.failure_message -cnotmatch 'synthetic injected PCM start failure' -or
                $null -eq $report.failure_elapsed_ms -or $report.failure_elapsed_ms -lt 0 -or $report.failure_elapsed_ms -gt 25000 -or
                $report.existing_destination_bytes -ne 30 -or
                $report.existing_failure_message -cnotmatch 'synthetic injected PCM start failure' -or
                $report.retry_pcm_packets -lt 1 -or $report.retry_pcm_packets -gt 1200 -or
                $report.retry_pcm_frames -ne (480 * $report.retry_pcm_packets) -or $report.retry_pcm_bytes -ne (2 * $report.retry_pcm_frames)) {
              throw 'Actual native Start failure/retry receipt is invalid.'
            }
            foreach ($name in @('failure_staging_removed','failure_resources_released','failure_worker_joined',
                'failure_output_absent','failure_only_failed_event','failure_native_evidence_absent',
                'existing_destination_preserved',
                'retry_same_destination','retry_worker_joined','retry_finished_event_confirmed','retry_full_decode',
                'staging_absent','unrelated_file_unchanged')) {
              if ($report.$name -ne $true) { throw "Missing native Start failure/retry guarantee: $name" }
            }
            $encoded = $report.retry_encoded_stream_timing
            foreach ($track in @($encoded.video, $encoded.audio)) {
              if ($null -eq $track -or $null -eq $track.start_pts -or $null -eq $track.end_pts -or
                  $track.time_base_numerator -le 0 -or $track.time_base_denominator -le 0 -or $track.duration_ts -le 0 -or
                  [decimal]$track.end_pts -ne ([decimal]$track.start_pts + [decimal]$track.duration_ts)) {
                throw 'Retry encoded stream timing is invalid.'
              }
            }
            $videoSeconds = $encoded.video.duration_ts * ([double]$encoded.video.time_base_numerator / $encoded.video.time_base_denominator)
            $audioSeconds = $encoded.audio.duration_ts * ([double]$encoded.audio.time_base_numerator / $encoded.audio.time_base_denominator)
            $aacFrameSeconds = 1024.0 / 48000.0
            if ([math]::Abs($report.retry_pcm_frames / 48000.0 - $audioSeconds) -gt ($aacFrameSeconds + 0.000000001) -or
                [math]::Abs($videoSeconds - $audioSeconds) -gt ((1.0 / 15.0) + $aacFrameSeconds + 0.000000001) -or
                $null -eq $report.retry_audio_duration_seconds -or $null -eq $report.retry_video_duration_seconds -or
                [math]::Abs($report.retry_audio_duration_seconds - $audioSeconds) -gt 0.000001 -or
                [math]::Abs($report.retry_video_duration_seconds - $videoSeconds) -gt 0.000001) {
              throw 'Retry PCM or encoded track durations differ.'
            }
            $media = Join-Path $startFailureRoot 'retry.mp4'
            $existing = Join-Path $startFailureRoot 'existing.mp4'
            $sentinel = Join-Path $startFailureRoot 'unrelated.txt'
            $actualNames = @(Get-ChildItem -LiteralPath $startFailureRoot -Force | ForEach-Object { $_.Name } | Sort-Object)
            if ($report.retry_media_bytes -le 0 -or (Get-Item -LiteralPath $media).Length -ne $report.retry_media_bytes -or
                (Get-Content -Raw -LiteralPath $existing) -cne 'pre-existing destination bytes' -or
                (Get-Content -Raw -LiteralPath $sentinel) -cne 'preserve unrelated file' -or
                ($actualNames -join '|') -cne 'existing.mp4|report.json|retry.mp4|unrelated.txt') {
              throw 'Native Start failure/retry artifacts are invalid.'
            }
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpeg).Hash.ToLowerInvariant() -cne $toolHash -or
                (Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobe).Hash.ToLowerInvariant() -cne $probeHash) {
              throw 'The FFmpeg/FFprobe binary identity changed between native tests.'
            }
            [ordered]@{ffmpeg_sha256=$toolHash; ffprobe_sha256=$probeHash; media_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $media).Hash.ToLowerInvariant()} |
              ConvertTo-Json | Set-Content -LiteralPath (Join-Path $startFailureRoot 'hashes.json')
            'PASS: synthetic PCM Start failure after actual tracked child spawn, worker/process cleanup and same-destination retry; physical audio not verified' |
              Set-Content -LiteralPath (Join-Path $startFailureRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2C_START_FAILURE_ROOT = $previousStartFailureRoot
          }
        }
        if ($env:FLASH_SHOT_S2C_FFMPEG_SPAWN_FAILURE_REQUIRED -eq 'true') {
          $previousSpawnFailureRoot = $env:FLASH_SHOT_S2C_FFMPEG_SPAWN_FAILURE_ROOT
          $spawnFailureRoot = Join-Path $evidence 's2c-ffmpeg-spawn-failure-retry'
          try {
            $env:FLASH_SHOT_S2C_FFMPEG_SPAWN_FAILURE_ROOT = $spawnFailureRoot
            Invoke-CheckedCargo -Name 's2c-ffmpeg-spawn-failure-retry' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::native_audio::real_media::spawn_failure::s2c_real_native_ffmpeg_spawn_failure_and_retry_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2c-ffmpeg-spawn-failure-retry.log')
            $report = Get-Content -Raw -LiteralPath (Join-Path $spawnFailureRoot 'report.json') | ConvertFrom-Json
            if ([regex]::Matches($log,'S2C_NATIVE_FFMPEG_SPAWN_FAILURE_RETRY_PASS synthetic=true pipe_prepared=true child_created=false cleanup=true retry=true physical_capture=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 1 -or $report.source -cne 'synthetic_pcm_ffmpeg_spawn_failure_after_pipe_prepare' -or
                $report.physical_capture_performed -ne $false -or
                $report.pipe_prepared_before_spawn_attempt -ne $true -or $report.child_created -ne $false -or
                [string]::IsNullOrWhiteSpace($report.failure_message) -or
                $null -eq $report.failure_elapsed_ms -or $report.failure_elapsed_ms -lt 0 -or $report.failure_elapsed_ms -gt 25000 -or
                $report.existing_destination_bytes -ne 30 -or
                [string]::IsNullOrWhiteSpace($report.existing_failure_message) -or
                $report.retry_media_bytes -le 0 -or
                $report.retry_audio_duration_seconds -le 0 -or $report.retry_video_duration_seconds -le 0) {
              throw 'FFmpeg spawn failure receipt is invalid.'
            }
            foreach ($name in @('failure_staging_removed','failure_resources_released','failure_worker_joined',
                'failure_output_absent','failure_only_failed_event','failure_native_evidence_absent',
                'existing_destination_preserved',
                'retry_same_destination','retry_worker_joined','retry_finished_event_confirmed','retry_full_decode',
                'staging_absent','unrelated_file_unchanged')) {
              if ($report.$name -ne $true) { throw "Missing FFmpeg spawn failure guarantee: $name" }
            }
            $media = Join-Path $spawnFailureRoot 'retry.mp4'
            $existing = Join-Path $spawnFailureRoot 'existing.mp4'
            $sentinel = Join-Path $spawnFailureRoot 'unrelated.txt'
            $actualNames = @(Get-ChildItem -LiteralPath $spawnFailureRoot -Force | ForEach-Object { $_.Name } | Sort-Object)
            if ((Get-Item -LiteralPath $media).Length -ne $report.retry_media_bytes -or
                (Get-Content -Raw -LiteralPath $existing) -cne 'pre-existing destination bytes' -or
                (Get-Content -Raw -LiteralPath $sentinel) -cne 'preserve unrelated file' -or
                ($actualNames -join '|') -cne 'existing.mp4|report.json|retry.mp4|unrelated.txt') {
              throw 'FFmpeg spawn failure retry artifacts are invalid.'
            }
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpeg).Hash.ToLowerInvariant() -cne $toolHash -or
                (Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobe).Hash.ToLowerInvariant() -cne $probeHash) {
              throw 'The FFmpeg/FFprobe binary identity changed during spawn failure tests.'
            }
            [ordered]@{ffmpeg_sha256=$toolHash; ffprobe_sha256=$probeHash; media_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $media).Hash.ToLowerInvariant()} |
              ConvertTo-Json | Set-Content -LiteralPath (Join-Path $spawnFailureRoot 'hashes.json')
            'PASS: actual pipe preparation, FFmpeg process creation failure cleanup and same-destination synthetic retry; physical audio not verified' |
              Set-Content -LiteralPath (Join-Path $spawnFailureRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2C_FFMPEG_SPAWN_FAILURE_ROOT = $previousSpawnFailureRoot
          }
        }
        if ($env:FLASH_SHOT_S2C_FFMPEG_EARLY_EXIT_REQUIRED -eq 'true') {
          $previousEarlyExitRoot = $env:FLASH_SHOT_S2C_FFMPEG_EARLY_EXIT_ROOT
          $earlyExitRoot = Join-Path $evidence 's2c-ffmpeg-early-exit-retry'
          try {
            $env:FLASH_SHOT_S2C_FFMPEG_EARLY_EXIT_ROOT = $earlyExitRoot
            Invoke-CheckedCargo -Name 's2c-ffmpeg-early-exit-retry' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::native_audio::real_media::early_exit::s2c_real_native_ffmpeg_early_exit_and_retry_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2c-ffmpeg-early-exit-retry.log')
            $report = Get-Content -Raw -LiteralPath (Join-Path $earlyExitRoot 'report.json') | ConvertFrom-Json
            if ([regex]::Matches($log,'S2C_NATIVE_FFMPEG_EARLY_EXIT_RETRY_PASS synthetic=true cases=4 physical_capture=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 1 -or $report.physical_capture_performed -ne $false -or
                $report.staging_absent -ne $true -or @($report.cases).Count -ne 4) {
              throw 'Invalid FFmpeg early exit receipt.'
            }
            foreach ($name in @('zero-absent','zero-existing','nonzero-absent','nonzero-existing')) {
              $cases = @($report.cases | Where-Object { $_.name -ceq $name })
              if ($cases.Count -ne 1) { throw "Missing or duplicate early exit case: $name" }
              $case = $cases[0]
              $nonzero = $name.StartsWith('nonzero-')
              $existing = $name.EndsWith('-existing')
              $expected = if ($nonzero) { 'FFmpeg exited with' } else { 'FFmpeg exited before confirmed audio drain' }
              if ($case.nonzero_exit -ne $nonzero -or $case.existing_destination -ne $existing -or
                  $case.cleanup_confirmed -ne $true -or $case.destination_preserved -ne $true -or
                  $case.single_failure -ne $true -or $case.message -cnotmatch $expected -or
                  $null -eq $case.elapsed_ms -or $case.elapsed_ms -lt 0 -or $case.elapsed_ms -gt 25000) {
                throw "Invalid early exit case: $name"
              }
              $media = Join-Path $earlyExitRoot "$name.mp4"
              if ($existing) {
                if ($null -ne $case.retry_media_bytes -or (Get-Content -Raw -LiteralPath $media) -cne 'pre-existing destination bytes') {
                  throw "Existing destination changed: $name"
                }
              } elseif ($case.retry_media_bytes -le 0 -or (Get-Item -LiteralPath $media).Length -ne $case.retry_media_bytes) {
                throw "Missing retry media: $name"
              }
            }
            $names = @(Get-ChildItem -LiteralPath $earlyExitRoot -Force | ForEach-Object { $_.Name } | Sort-Object)
            if (($names -join '|') -cne 'nonzero-absent.mp4|nonzero-existing.mp4|report.json|unrelated.txt|zero-absent.mp4|zero-existing.mp4' -or
                (Get-Content -Raw -LiteralPath (Join-Path $earlyExitRoot 'unrelated.txt')) -cne 'preserve unrelated file' -or
                (Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpeg).Hash.ToLowerInvariant() -cne $toolHash -or
                (Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobe).Hash.ToLowerInvariant() -cne $probeHash) {
              throw 'Invalid early exit artifacts or FFmpeg binary identity.'
            }
            'PASS: tracked FFmpeg early exit matrix and same-path retries; physical audio not verified' |
              Set-Content -LiteralPath (Join-Path $earlyExitRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2C_FFMPEG_EARLY_EXIT_ROOT = $previousEarlyExitRoot
          }
        }
        if ($env:FLASH_SHOT_S2B_PIPE_REQUIRED -eq 'true') {
          $previousPipeRoot = $env:FLASH_SHOT_S2B_PIPE_EVIDENCE_ROOT
          $pipeRoot = Join-Path $evidence 's2b-ffmpeg-pipe'
          try {
            $env:FLASH_SHOT_S2B_PIPE_EVIDENCE_ROOT = $pipeRoot
            Invoke-CheckedCargo -Name 's2b-ffmpeg-pipe' -CargoArgs @('test','--locked','-p','flash-shot-infra-windows','--lib','--target','x86_64-pc-windows-msvc','audio_session::pipe_stream::tests::real::s2b_real_ffmpeg_named_pipe_roundtrip_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2b-ffmpeg-pipe.log')
            if ([regex]::Matches($log,'S2B_PCM_PIPE_ROUNDTRIP_PASS cases=8 bytes=1603407 peer_exit_rejected=true physical_capture=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;') {
              throw 'Actual FFmpeg named pipe roundtrip did not provide exact pass evidence.'
            }
            $samples = [ordered]@{s16le=2;s24le=3;s32le=4;f32le=4}
            $receipts = @()
            foreach ($format in $samples.Keys) {
              foreach ($channels in @(1,2)) {
                $name = "$format-$channels"
                $bytes = 41113 * $channels * $samples[$format]
                $marker = "S2B_PCM_PIPE_CASE name=$name frames=41113 bytes=$bytes exit=0 exact=true"
                if ([regex]::Matches($log,[regex]::Escape($marker)).Count -ne 1) { throw "Missing actual FFmpeg pipe case $name" }
                $expected = Join-Path $pipeRoot "$name-expected.raw"
                $received = Join-Path $pipeRoot "$name-received.raw"
                $expectedHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $expected).Hash.ToLowerInvariant()
                $receivedHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $received).Hash.ToLowerInvariant()
                if ((Get-Item -LiteralPath $expected).Length -ne $bytes -or
                    (Get-Item -LiteralPath $received).Length -ne $bytes -or $expectedHash -cne $receivedHash) {
                  throw "Actual FFmpeg pipe payload mismatch: $name"
                }
                $receipts += [ordered]@{name=$name; frames=41113; bytes=$bytes; expected_sha256=$expectedHash; received_sha256=$receivedHash}
              }
            }
            [ordered]@{schema_version=1; source='synthetic_pcm_fifo_named_pipe'; ffmpeg_sha256=$toolHash; physical_capture_performed=$false; peer_exit_rejected=$true; cases=$receipts} |
              ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $pipeRoot 'report.json')
            'PASS: actual FFmpeg named pipe exact PCM through EOF; peer early exit rejected; no device opened' |
              Set-Content -LiteralPath (Join-Path $pipeRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2B_PIPE_EVIDENCE_ROOT = $previousPipeRoot
          }
        }
        if ($env:FLASH_SHOT_S2B_PCM_REQUIRED -eq 'true') {
          $previousPcmRoot = $env:FLASH_SHOT_S2B_PCM_EVIDENCE_ROOT
          $pcmRoot = Join-Path $evidence 's2b-pcm-roundtrip'
          try {
            $env:FLASH_SHOT_S2B_PCM_EVIDENCE_ROOT = $pcmRoot
            Invoke-CheckedCargo -Name 's2b-pcm-roundtrip' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','dev_tools::support::recording_probe::tests::s2b_real_pcm_roundtrip_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2b-pcm-roundtrip.log')
            $report = Get-Content -Raw -LiteralPath (Join-Path $pcmRoot 'report.json') | ConvertFrom-Json
            if ([regex]::Matches($log,'S2B_PCM_ROUNDTRIP_PASS cases=8 lossless=true physical_capture=false live_transport=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 1 -or $report.source -cne 'deterministic_pcm_fixture' -or
                $report.raw_pcm_verified -ne $true -or $report.physical_capture_performed -ne $false -or
                $report.native_loopback_verified -ne $false -or $report.live_transport_verified -ne $false -or
                @($report.cases).Count -ne 8) {
              throw 'PCM roundtrip did not provide the required synthetic evidence.'
            }
            $sampleBytes = @{s16le=2;s24le=3;s32le=4;f32le=4}
            $expectedCodec = @{s16le='pcm_s16le';s24le='pcm_s24le';s32le='pcm_s32le';f32le='pcm_f32le'}
            $seen = @{}
            foreach ($case in $report.cases) {
              $format = [string]$case.raw_format
              $channels = [int]$case.channels
              $name = "$format-$channels"
              if ($format -cnotin @('s16le','s24le','s32le','f32le') -or $channels -notin @(1,2) -or
                  $case.name -cne $name -or $seen.ContainsKey($name) -or $case.codec -cne $expectedCodec[$format] -or
                  $case.sample_rate -ne 48000 -or $case.frames -ne 300 -or $case.silent_frames -ne 60 -or
                  [Math]::Abs([double]$case.duration_seconds - 0.00625) -gt 0.000001 -or
                  $case.raw_bytes -ne (300 * $channels * $sampleBytes[$format])) { throw 'Invalid PCM fixture identity or metadata.' }
              $seen[$name] = $true
              $raw = Join-Path $pcmRoot "$name.raw"
              $wav = Join-Path $pcmRoot "$name.wav"
              $roundtrip = Join-Path $pcmRoot "$name-roundtrip.raw"
              if ((Get-Item -LiteralPath $raw).Length -ne $case.raw_bytes -or
                  (Get-Item -LiteralPath $roundtrip).Length -ne $case.raw_bytes -or
                  (Get-FileHash -Algorithm SHA256 -LiteralPath $raw).Hash.ToLowerInvariant() -cne $case.raw_sha256 -or
                  (Get-FileHash -Algorithm SHA256 -LiteralPath $roundtrip).Hash.ToLowerInvariant() -cne $case.roundtrip_sha256 -or
                  (Get-FileHash -Algorithm SHA256 -LiteralPath $wav).Hash.ToLowerInvariant() -cne $case.wav_sha256 -or
                  $case.raw_sha256 -cne $case.roundtrip_sha256) { throw 'PCM roundtrip file bytes or digests disagree.' }
            }
            'PASS: 8 exact synthetic PCM roundtrips; no physical capture or live transport' |
              Set-Content -LiteralPath (Join-Path $pcmRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2B_PCM_EVIDENCE_ROOT = $previousPcmRoot
          }
        }
        if ($env:FLASH_SHOT_S2B_AUDIO_MEDIA_REQUIRED -eq 'true') {
          $previousMediaRoot = $env:FLASH_SHOT_S2B_AUDIO_MEDIA_ROOT
          $mediaRoot = Join-Path $evidence 's2b-audio-media-verifier'
          try {
            $env:FLASH_SHOT_S2B_AUDIO_MEDIA_ROOT = $mediaRoot
            Invoke-CheckedCargo -Name 's2b-audio-media-verifier' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','dev_tools::support::recording_probe::tests::s2b_real_audio_media_verifier_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2b-audio-media-verifier.log')
            $report = Get-Content -Raw -LiteralPath (Join-Path $mediaRoot 'report.json') | ConvertFrom-Json
            if ([regex]::Matches($log,'S2B_AUDIO_MEDIA_VERIFIER_PASS synthetic=true full_decode=true physical_capture=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 1 -or $report.source -cne 'lavfi_synthetic' -or
                $report.physical_capture_performed -ne $false -or $report.full_decode -ne $true -or
                $report.silent_rejected_by_audio_gate -ne $true -or $report.aac_rejected_by_silent_gate -ne $true -or
                $report.audio_sample_rate -ne 48000 -or $report.audio_channels -ne 1 -or
                $report.audio_duration_seconds -le 0) {
              throw 'Synthetic audio verifier failed to provide required evidence.'
            }
            'PASS: synthetic AAC positive/silent negative, full decode; no physical audio capture' |
              Set-Content -LiteralPath (Join-Path $mediaRoot 'gate.txt')
          } finally {
            $env:FLASH_SHOT_S2B_AUDIO_MEDIA_ROOT = $previousMediaRoot
          }
        }
        if ($env:FLASH_SHOT_S2B_AUDIO_PREFLIGHT_REQUIRED -eq 'true') {
          $previousReport = $env:FLASH_SHOT_S2B_AUDIO_PREFLIGHT_REPORT
          $reportPath = Join-Path $evidence 's2b-audio-preflight.json'
          try {
            $env:FLASH_SHOT_S2B_AUDIO_PREFLIGHT_REPORT = $reportPath
            Invoke-CheckedCargo -Name 's2b-audio-preflight' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::probe_tests::s2b_real_audio_inventory_when_requested','--','--exact','--nocapture')
            $log = Get-Content -Raw -LiteralPath (Join-Path $evidence 's2b-audio-preflight.log')
            $report = Get-Content -Raw -LiteralPath $reportPath | ConvertFrom-Json
            if ([regex]::Matches($log,'S2B_AUDIO_PREFLIGHT_PASS dshow=(true|false) microphone_candidates=[0-9]+ wasapi=(true|false) capture_verified=false').Count -ne 1 -or
                $log -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;' -or
                $report.schema_version -ne 1 -or $report.ffmpeg_executable -cne $ffmpeg -or
                [string]::IsNullOrWhiteSpace($report.ffmpeg_version) -or
                $report.capture_performed -ne $false -or $report.capture_verified -ne $false -or
                $report.probe_cleanup_confirmed -ne $true) {
              throw 'Real audio inventory preflight did not produce the required read-only evidence.'
            }
            $micCount = @($report.microphone_candidates).Count
            $systemCount = @($report.system_audio_candidates).Count
            $expectedMic = if (-not $report.dshow_supported) { 'backend_unsupported' } elseif ($micCount -eq 0) { 'no_candidate_listed' } else { 'candidate_listed_unverified' }
            $expectedSystem = if ($report.wasapi_supported) { 'default_candidate_unverified' } else { 'backend_unsupported' }
            if ($report.microphone_status -cne $expectedMic -or $report.system_audio_status -cne $expectedSystem -or
                ($report.dshow_supported -and [string]::IsNullOrWhiteSpace($report.dshow_listing)) -or
                (-not $report.dshow_supported -and ($micCount -ne 0 -or $null -ne $report.dshow_listing)) -or
                ($report.wasapi_supported -and ($systemCount -ne 1 -or $report.system_audio_candidates[0] -cne 'default')) -or
                (-not $report.wasapi_supported -and $systemCount -ne 0)) {
              throw 'Audio inventory candidate and capability evidence disagree.'
            }
            'PASS: actual read-only audio inventory; BLOCKED: device capture not verified' |
              Set-Content -LiteralPath (Join-Path $evidence 's2b-audio-preflight-gate.txt')
          } finally {
            $env:FLASH_SHOT_S2B_AUDIO_PREFLIGHT_REPORT = $previousReport
          }
        }
        if ($env:FLASH_SHOT_B6B2_REQUIRED -eq 'true') {
          $previousSyntheticRequired = $env:FLASH_SHOT_B6B2_REAL_REQUIRED
          try {
            $env:FLASH_SHOT_B6B2_REAL_REQUIRED = '1'
            Invoke-CheckedCargo -Name 'b6b2-real-synthetic-mp4' -CargoArgs @('test','--locked','-p','flash-shot-app','--lib','--all-features','--target','x86_64-pc-windows-msvc','recording::cleanup_tests::b6b2_real_ffmpeg_synthetic_mp4_stop_when_requested','--','--exact','--nocapture')
            $syntheticLog = Get-Content -Raw -LiteralPath (Join-Path $evidence 'b6b2-real-synthetic-mp4.log')
            if ([regex]::Matches($syntheticLog,'B6B2_REAL_SYNTHETIC_MP4_PASS version=[^\r\n]+ bytes=[1-9][0-9]* decoded=true worker_joined=true staging_absent=true').Count -ne 1 -or
                $syntheticLog -notmatch 'test result: ok\. 1 passed; 0 failed; 0 ignored;') {
              throw 'Actual FFmpeg synthetic recording did not produce required stop/decode evidence.'
            }
            'PASS: actual FFmpeg synthetic MP4 worker stopped, joined, published and fully decoded; no capture device opened' |
              Set-Content -LiteralPath (Join-Path $evidence 'b6b2-real-synthetic-gate.txt')
          } finally {
            $env:FLASH_SHOT_B6B2_REAL_REQUIRED = $previousSyntheticRequired
          }
        }
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpeg).Hash.ToLowerInvariant() -ne $toolHash) {
          throw 'FFmpeg binary changed during acceptance.'
        }
        'PASS: actual FFmpeg version, formats and devices through read-only production discovery; no device opened' |
          Set-Content -LiteralPath (Join-Path $evidence 'b5-probe-real-gate.txt')
      } finally {
        $env:FLASH_SHOT_FFMPEG = $previousExecutable
        $env:FLASH_SHOT_B5_PROBE_REAL_REQUIRED = $previousRequired
      }
    }
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b6a_stop_wait_joins_worker_after_publication'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b6a_paused_worker_resumes_before_graceful_stop'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b6a_cancel_before_spawn_preserves_unrelated_files_and_receipt'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b6a_start_failure_receipt_is_retained_without_event_receiver'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b6a_cleanup_failure_and_missing_receipt_do_not_report_success'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b6a_conflicting_output_abandons_only_current_staging'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b6a_published_receipt_survives_full_event_queue'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b6a_worker_stop_timeout_reports_abandonment_after_cleanup'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b1_quit_without_recording_seals_admission_and_is_idempotent'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b1_pending_start_is_not_mistaken_for_idle_and_cannot_launch_after_seal'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b1_timeout_reopen_does_not_admit_a_second_pending_start'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b1_quit_waits_for_registered_worker_and_publishes_before_success'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b1_stale_ui_control_drop_does_not_drop_exit_tracking'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b1_already_stopping_worker_can_be_waited_by_quit'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b1_cleanup_unconfirmed_is_not_permission_to_quit'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::cleanup_tests::b6b2_large_dual_output_is_drained_and_tail_retained'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::cleanup_tests::b6b2_inherited_writers_cannot_turn_exit_into_unbounded_join'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::cleanup_tests::b6b2_oversized_progress_line_fails_closed'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::cleanup_tests::b6b2_unconfirmed_resources_preserve_staging_even_if_removable'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_cleanup_retry_accepts_only_absence_after_confirmed_resources'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording_quit_phase_tests::b6b2_quit_phase_requires_exact_state_flags'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::overlay_interaction_acceptance::tests::b6b2_parser_accepts_only_explicit_recording_quit_phases'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::overlay_interaction_acceptance::recording_controls::tests::b6b2_live_record_control_tracks_shifted_row_and_changed_label_width'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::overlay_interaction_acceptance::recording_controls::tests::b6b2_live_record_control_rejects_absent_ambiguous_and_malformed_targets'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_pending_cancelled_task_stays_registered_until_drop'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_shutdown_reaps_two_live_children_before_receipt'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_normal_error_and_unstarted_drop_release_admission'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_unconfirmed_cleanup_is_sticky_across_ui_reopen'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_running_unwind_never_reports_verified_cleanup'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_startup_is_cancelled_by_gate_and_unconfirmed_fault_survives_drop'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::probe_tests::b6b2_probe_closed_pipes_with_live_job_member_rejects_success'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_retry_reaps_all_retained_jobs_before_quit'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_retry_does_not_clear_an_unrelated_unknown_fault'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'recording::exit_gate::tests::b6b2_startup_probe_retry_preserves_ownership_after_permit_drop'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_retry_reaps_all_retained_jobs_before_quit'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_probe_retry_does_not_clear_an_unrelated_unknown_fault'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::exit_gate::tests::b6b2_startup_probe_retry_preserves_ownership_after_permit_drop'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'recording::completion_tests::b7_ui_recovers_published_terminal_when_queue_is_full'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'recording::completion_tests::b7_ui_recovers_failed_terminal_when_queue_is_full'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'recording::completion_tests::b7_ui_receiver_closure_stops_live_worker_and_observes_receipt'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'recording::completion_tests::b7_ui_uses_authoritative_receipt_and_rejects_stale_worker_identity'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'recording::completion_tests::b7_ui_missing_receipt_is_failure_not_idle_success'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b7_ui_recovers_published_terminal_when_queue_is_full'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b7_ui_recovers_failed_terminal_when_queue_is_full'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b7_ui_receiver_closure_stops_live_worker_and_observes_receipt'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b7_ui_uses_authoritative_receipt_and_rejects_stale_worker_identity'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'recording::completion_tests::b7_ui_missing_receipt_is_failure_not_idle_success'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'settings::tests::s2a_audio_gain_commit_is_source_specific_and_reloads'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'settings::tests::s2a_audio_gain_failed_write_preserves_both_values_and_saved_bytes'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'settings::tests::s2a_audio_gain_no_op_does_not_write'
    Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'settings::tests::s2a_audio_gain_locked_target_preserves_saved_bytes_and_allows_retry'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'settings::tests::s2a_audio_gain_commit_is_source_specific_and_reloads'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'settings::tests::s2a_audio_gain_failed_write_preserves_both_values_and_saved_bytes'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'settings::tests::s2a_audio_gain_no_op_does_not_write'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'settings::tests::s2a_audio_gain_locked_target_preserves_saved_bytes_and_allows_retry'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::settings_interaction_acceptance::native::snapshot_deadline_tests::delayed_response_uses_the_remaining_operation_budget'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::settings_interaction_acceptance::native::snapshot_deadline_tests::full_queue_obeys_deadline_without_replacing_pending_command'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::settings_interaction_acceptance::native::snapshot_deadline_tests::late_reply_is_not_reused_by_the_next_observation'
    Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::settings_interaction_acceptance::native::snapshot_deadline_tests::closed_queue_fails_without_waiting_for_timeout'
    # Keep native system regressions, but execute them through a separately
    # authorized isolated desktop entry. The script verifies the default
    # test log, the complete ignored inventory, and all denial guards.
    $nativeDesktopEvidence = Join-Path $evidence 'native-desktop-tests'
    $refused = $false
    try {
      & .\scripts\test-native-desktop.ps1 -EvidenceRoot $nativeDesktopEvidence
    } catch {
      if ($_.Exception.Message -notlike 'Native desktop tests require explicit -AllowDesktopAccess*') { throw }
      $refused = $true
    }
    if (-not $refused) { throw 'Native desktop runner accepted an unauthorized invocation.' }
    & .\scripts\test-native-desktop.ps1 -EvidenceRoot $nativeDesktopEvidence -AllowDesktopAccess -RequireHostedRunner -OrdinaryTestLog @((Join-Path $evidence 'workspace-tests.log'), (Join-Path $evidence 'workspace-all-features-tests.log'))
    if ($env:FLASH_SHOT_Q1A_NONINTERACTIVE_REQUIRED -eq 'true') {
      $noninteractiveRefused = $false
      try {
        & .\scripts\test-noninteractive-workspace.ps1 -EvidenceRoot (Join-Path $evidence 'noninteractive-workspace')
      } catch {
        if ($_.Exception.Message -notlike 'Noninteractive workspace tests require explicit authorization*') { throw }
        $noninteractiveRefused = $true
      }
      if (-not $noninteractiveRefused) { throw 'Noninteractive runner accepted an unauthorized invocation.' }
      & .\scripts\test-noninteractive-workspace.ps1 -EvidenceRoot (Join-Path $evidence 'noninteractive-workspace') -OrdinaryTestLog (Join-Path $evidence 'workspace-tests.log') -AllowNoninteractive
    }
    if ($env:FLASH_SHOT_GPUI_UI_REQUIRED -eq 'true') {
      # The application must use a coherent Kit default backend, not a second
      # legacy GPUI or platform dependency. Check the actual Windows graph.
      Invoke-CheckedCargo -Name 'gpui-dependency-tree' -CargoArgs @('tree','--locked','-p','flash-shot','--target','x86_64-pc-windows-msvc','-e','normal','--prefix','none')
      $gpuiTree = Get-Content -Raw -LiteralPath (Join-Path $evidence 'gpui-dependency-tree.log')
      foreach ($dependency in @('gpui-kit v1.0.0','gpui-base v1.0.0','gpui-component v1.0.0','gpui v0.3.0','gpui_platform v0.3.0')) {
        if ($gpuiTree -notmatch ('(?m)^' + [regex]::Escape($dependency) + '(?: \(\*\))?\r?$')) { throw "Missing expected GPUI dependency: $dependency" }
      }
      if ($gpuiTree -match '(?m)^(?:gpui-pre|gpui-pre-platform|gpui-fast|gpui-fast-platform) v') {
        throw 'Mixed GPUI engine or platform in the application graph.'
      }
      Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'tests::components_render_and_dispatch_events'
      Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::overlay_interaction_acceptance::tests::gpui_upgrade_live_result_buttons_follow_expanded_toolbar'
      Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::overlay_interaction_acceptance::tests::gpui_upgrade_pin_fixture_fits_hosted_desktop_without_overlapping'
      Assert-ExecutedTest -LogName 'workspace-all-features-tests' -TestName 'dev_tools::overlay_interaction_acceptance::pin_ui::gpui_upgrade_pin_parking_preserves_fixture_and_window_sizes'
      Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'scroll::tests::scroll_target_within_virtual_desktop_and_clip'
      Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'scroll::tests::scroll_cursor_restore_does_not_override_user_input'
      Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'scroll::tests::scroll_wheel_delta_rejects_overflow_and_preserves_direction'
      Assert-ExecutedTest -LogName 'workspace-tests' -TestName 'scroll::tests::wheel_message_preserves_signed_delta_and_screen_coordinates'
    }
    if ($env:FLASH_SHOT_B3_UI_REQUIRED -eq 'true' -or $env:FLASH_SHOT_B8_UI_REQUIRED -eq 'true' -or $env:FLASH_SHOT_GPUI_UI_REQUIRED -eq 'true' -or $env:FLASH_SHOT_B4_UI_REQUIRED -eq 'true' -or $env:FLASH_SHOT_B6B2_QUIT_REQUIRED -eq 'true' -or $env:FLASH_SHOT_S2A_GAIN_UI_REQUIRED -eq 'true' -or $env:FLASH_SHOT_S2B_SILENT_REQUIRED -eq 'true') {
      $uiEvidence = Join-Path $evidence 'b3-native-ui'
      New-Item -ItemType Directory -Path $uiEvidence -Force | Out-Null
      $sessionId = (Get-Process -Id $PID).SessionId
      @("RUNNER_ENVIRONMENT=$env:RUNNER_ENVIRONMENT", "SESSION_ID=$sessionId", "USER_INTERACTIVE=$([Environment]::UserInteractive)") |
        Set-Content -LiteralPath (Join-Path $uiEvidence 'desktop-preflight.txt')
      if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $sessionId -eq 0 -or -not [Environment]::UserInteractive) {
        'FAILED: no isolated interactive desktop; no input injected.' |
          Set-Content -LiteralPath (Join-Path $uiEvidence 'ui-status.txt')
        throw 'B3 desktop gate requires an isolated interactive GitHub-hosted Windows runner.'
      }
      Invoke-CheckedCargo -Name 'b3-release-build' -CargoArgs @('build','--release','-p','flash-shot','--features','dev-tools','--locked','--target','x86_64-pc-windows-msvc')
      $metadata = & cargo metadata --format-version 1 --no-deps --locked
      if ($LASTEXITCODE -ne 0) { throw 'Cannot determine the Release target directory.' }
      $targetDirectory = ($metadata | ConvertFrom-Json).target_directory
      $exe = Join-Path $targetDirectory 'x86_64-pc-windows-msvc\release\flash-shot.exe'
      if ($env:FLASH_SHOT_B3_UI_REQUIRED -eq 'true' -or $env:FLASH_SHOT_B8_UI_REQUIRED -eq 'true' -or $env:FLASH_SHOT_GPUI_UI_REQUIRED -eq 'true') {
        & .\scripts\test-b3-native-ui.ps1 -EvidenceRoot $uiEvidence -Executable $exe
      }
      if ($env:FLASH_SHOT_S2A_GAIN_UI_REQUIRED -eq 'true') {
        & .\scripts\test-recording-gain-native-ui.ps1 -EvidenceRoot (Join-Path $evidence 's2a-gain-native-ui') -Executable $exe
      }
      if ($env:FLASH_SHOT_S2B_SILENT_REQUIRED -eq 'true') {
        if (-not $ffmpeg -or -not (Test-Path -LiteralPath $ffmpeg -PathType Leaf)) {
          throw 'S2b silent matrix requires the actual previously verified FFmpeg executable.'
        }
        & .\scripts\test-recording-silent-matrix.ps1 -EvidenceRoot (Join-Path $evidence 's2b-silent-matrix') -Executable $exe -Ffmpeg $ffmpeg
      }
      if ($env:FLASH_SHOT_B4_UI_REQUIRED -eq 'true') {
        & .\scripts\test-gpui-upgrade-native-ui.ps1 -EvidenceRoot (Join-Path $evidence 'b4-native-ui') -Executable $exe -ScrollCorrectness
      }
      if ($env:FLASH_SHOT_B6B2_QUIT_REQUIRED -eq 'true') {
        if (-not $ffmpeg -or -not (Test-Path -LiteralPath $ffmpeg -PathType Leaf)) {
          throw 'Recording Quit gate requires the actual previously verified FFmpeg executable.'
        }
        & .\scripts\test-recording-quit-native-ui.ps1 -EvidenceRoot (Join-Path $evidence 'b6b2-quit-native-ui') -Executable $exe -Ffmpeg $ffmpeg -VerifyTerminalRecovery:($env:FLASH_SHOT_B7_REQUIRED -eq 'true')
      }
      if ($env:FLASH_SHOT_GPUI_UI_REQUIRED -eq 'true') {
        & .\scripts\test-gpui-upgrade-native-ui.ps1 -EvidenceRoot (Join-Path $evidence 'gpui-native-ui') -Executable $exe
      }
    }
    if ($BuildRelease) {
        Invoke-CheckedCargo -Name 'release-build' -CargoArgs @('build','--release','--locked','-p','flash-shot','--target','x86_64-pc-windows-msvc')
    }
    'PASS' | Set-Content -LiteralPath (Join-Path $evidence 'native-gate.txt')
}
finally {
    Pop-Location
}
