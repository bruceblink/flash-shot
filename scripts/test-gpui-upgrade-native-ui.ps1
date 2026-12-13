# Same dev-tools executable; separate isolated processes for native UI scenarios.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$EvidenceRoot,
    [Parameter(Mandatory = $true)][string]$Executable,
    [switch]$ScrollCorrectness
)
$ErrorActionPreference = 'Stop'
$EvidenceRoot = [IO.Path]::GetFullPath($EvidenceRoot)
$null = New-Item -ItemType Directory -Path $EvidenceRoot -Force
$status = Join-Path $EvidenceRoot 'ui-status.txt'
'INCOMPLETE' | Set-Content -LiteralPath $status
try {
    $sessionId = (Get-Process -Id $PID).SessionId
    if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
        [Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
        $sessionId -eq 0 -or -not [Environment]::UserInteractive) {
        throw 'GPUI upgrade requires an isolated interactive GitHub-hosted Windows desktop.'
    }
    $exe = (Resolve-Path -LiteralPath $Executable).Path
    $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant()
    $head = (& git rev-parse HEAD | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve checkout commit.' }
    $tree = (& git rev-parse 'HEAD^{tree}' | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve checkout tree.' }
    @("SHA=$head", "TREE=$tree", "EXE_SHA256=$sha", "SESSION_ID=$sessionId",
        "EXE_BYTES=$((Get-Item -LiteralPath $exe).Length)", "USER_INTERACTIVE=$([Environment]::UserInteractive)") |
        Set-Content -LiteralPath (Join-Path $EvidenceRoot 'identity.txt')

    # Each scenario owns a fresh isolated profile. B4 alone explicitly opts
    # into actual clipboard mutation on the disposable hosted desktop.
    $cases = if ($ScrollCorrectness) {
        @(
            @{ Name='scroll-grid-cancel'; Scenario='scroll-roundtrip'; Workflow='capture_scroll_roundtrip'; Result='scroll_roundtrip'; Fixture='color_grid'; Export='cancel'; Extra=@('--scroll-export','cancel') },
            @{ Name='scroll-sparse-cancel'; Scenario='scroll-roundtrip'; Workflow='capture_scroll_roundtrip'; Result='scroll_roundtrip'; Fixture='sparse_white'; Export='cancel'; Extra=@('--scroll-export','cancel') },
            @{ Name='scroll-sparse-copy'; Scenario='scroll-roundtrip'; Workflow='capture_scroll_roundtrip'; Result='scroll_roundtrip'; Fixture='sparse_white'; Export='copy'; Extra=@('--scroll-export','copy','--allow-system-clipboard') },
            @{ Name='scroll-sparse-save'; Scenario='scroll-roundtrip'; Workflow='capture_scroll_roundtrip'; Result='scroll_roundtrip'; Fixture='sparse_white'; Export='save'; Extra=@('--scroll-export','save') }
        )
    } else {
        @(
            @{ Name='copy-only'; Scenario='copy-only'; Workflow='capture_copy_only'; Result='capture_actions'; Extra=@() },
            @{ Name='pins-coexist'; Scenario='pins-coexist'; Workflow='capture_pins_coexist'; Result='pins_coexist'; Extra=@() },
            @{ Name='scroll-roundtrip'; Scenario='scroll-roundtrip'; Workflow='capture_scroll_roundtrip'; Result='scroll_roundtrip'; Fixture='color_grid'; Export='cancel'; Extra=@('--scroll-export','cancel') }
        )
    }
    foreach ($case in $cases) {
        $caseRoot = Join-Path $EvidenceRoot $case.Name
        $null = New-Item -ItemType Directory -Path $caseRoot
        $output = Join-Path $caseRoot 'sessions'
        $start = [Diagnostics.ProcessStartInfo]::new()
        $start.FileName = $exe
        $start.WorkingDirectory = (Get-Location).Path
        $start.UseShellExecute = $false
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $start.Environment['FLASH_SHOT_DEV_TOOL'] = 'overlay-interaction-acceptance'
        $null = $start.Environment.Remove('FLASH_SHOT_B4_SPARSE_FIXTURE')
        if ($case.Fixture -eq 'sparse_white') {
            $start.Environment['FLASH_SHOT_B4_SPARSE_FIXTURE'] = '1'
        }
        foreach ($arg in (@('--allow-input','--capture-scenario',$case.Scenario,'--locale','en','--theme','dark',
                    '--timeout-ms','30000','--output-dir',$output) + $case.Extra)) {
            $start.ArgumentList.Add($arg)
        }
        $proc = [Diagnostics.Process]::new()
        $proc.StartInfo = $start
        $started = $false
        $stdout = $null
        $stderr = $null
        $peakWorkingSet = [long]0
        $memorySamples = 0
        try {
            if (-not $proc.Start()) { throw "Could not start $($case.Name)." }
            $started = $true
            $nativePid = $proc.Id
            $stdout = $proc.StandardOutput.ReadToEndAsync()
            $stderr = $proc.StandardError.ReadToEndAsync()
            $clock = [Diagnostics.Stopwatch]::StartNew()
            while (-not $proc.WaitForExit(50)) {
                if ($clock.ElapsedMilliseconds -ge 300000) { throw "$($case.Name) exceeded 300-second bound." }
                try {
                    $proc.Refresh()
                    $peakWorkingSet = [Math]::Max($peakWorkingSet, $proc.PeakWorkingSet64)
                    $memorySamples++
                } catch {
                    # Exit can race a sample. Only tolerate that specific lifecycle.
                    if (-not $proc.HasExited) { throw }
                }
            }
            @("SAMPLES=$memorySamples","OBSERVED_OS_PEAK_WORKING_SET_BYTES=$peakWorkingSet",
                "BOUNDARY=live scenario process; final interval before exit may be unobserved; excludes child and GPU memory") |
                Set-Content -LiteralPath (Join-Path $caseRoot 'process-memory.txt')
            if ($case.Result -eq 'scroll_roundtrip' -and ($memorySamples -lt 1 -or $peakWorkingSet -le 0)) {
                throw 'Missing native scroll process memory observation.'
            }
            if ($proc.ExitCode -ne 0) { throw "$($case.Name) failed: exit $($proc.ExitCode)." }
        } finally {
            try {
                if ($started) {
                    if (-not $proc.HasExited) {
                        $proc.Kill($true)
                        if (-not $proc.WaitForExit(10000)) { throw 'Native process did not terminate.' }
                    }
                    @("PID=$nativePid","EXIT=$($proc.ExitCode)") |
                        Set-Content -LiteralPath (Join-Path $caseRoot 'process-exit.txt')
                    if ($null -ne $stdout -and $null -ne $stderr) {
                        if (-not $stdout.Wait(10000) -or -not $stderr.Wait(10000)) {
                            throw 'Native output streams did not close.'
                        }
                        $stdout.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $caseRoot 'stdout.log')
                        $stderr.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $caseRoot 'stderr.log')
                        Get-Content -LiteralPath (Join-Path $caseRoot 'stderr.log') -Tail 15 |
                            ForEach-Object { Write-Host "$($case.Name): $_" }
                    }
                }
            } finally { $proc.Dispose() }
        }
        $reports = @(Get-ChildItem -LiteralPath $output -Filter report.json -Recurse -File)
        if ($reports.Count -ne 1) { throw "Expected one $($case.Name) report." }
        $report = Get-Content -Raw -LiteralPath $reports[0].FullName | ConvertFrom-Json
        $result = $report.($case.Result)
        if ($report.status -ne 'passed' -or $report.workflow -ne $case.Workflow -or
            $report.process_id -ne $nativePid -or $null -eq $result) {
            throw "$($case.Name) report failed: $($report.error)"
        }
        if ($case.Result -eq 'scroll_roundtrip') {
            $displacement = $result.fixture_offset_after - $result.fixture_offset_before
            foreach ($field in @('auto_input_to_accepted_ms','finish_input_to_editor_ms')) {
                $value = $result.$field
                if ($null -eq $value -or -not [double]::IsFinite([double]$value) -or [double]$value -le 0) {
                    throw "Missing or invalid native timing: $field"
                }
            }
            Write-Host "RESOURCE: $($case.Name) auto=$($result.auto_input_to_accepted_ms)ms finish=$($result.finish_input_to_editor_ms)ms observed_peak_ws=$peakWorkingSet bytes"

            if ($report.schema_version -lt 36 -or
                $result.wheel_target_window -ne $result.fixture_window.handle -or
                $result.wheel_target_window -eq 0 -or $result.wheel_count -ne 1 -or
                $result.last_wheel_delta -ne -360 -or $result.fixture_offset_before -ne 0 -or
                $result.fixture_offset_after -ne 288 -or $result.cursor_restored -ne $true -or
                $result.fixture_kind -ne $case.Fixture -or
                $result.stitched_height_increased -ne $true -or
                $result.stitched_frame.width -ne $result.initial_frame.width -or
                $result.second_frame.width -ne $result.initial_frame.width -or
                $result.second_frame.height -ne $result.initial_frame.height -or
                $result.expected_overlap_rows -ne ($result.initial_frame.height - $displacement) -or
                $result.expected_overlap_rows -le 0 -or
                $result.expected_stitched_height -ne ($result.initial_frame.height + $displacement) -or
                $result.stitched_frame.height -ne $result.expected_stitched_height -or
                $result.stitched_content.exact_match -ne $true -or
                $result.stitched_content.source_fingerprint -ne $result.stitched_content.result_fingerprint -or
                $result.stitched_frame.screenshot -ne 'screenshots/04-scroll-stitched-source.png' -or
                $result.export.action -ne $case.Export) {
                throw 'Scroll roundtrip displacement, exact stitched pixels or requested exit evidence is incomplete.'
            }
            if ($case.Export -eq 'copy') {
                if ($result.export.clipboard_sequence_changed -ne $true -or
                    $result.export.png_format_available -ne $true -or
                    $result.export.dib_format_available -ne $true -or
                    $result.export.width -ne $result.stitched_frame.width -or
                    $result.export.height -ne $result.stitched_frame.height -or
                    $result.export.png_content.exact_match -ne $true -or
                    $result.export.dib_content.exact_match -ne $true -or
                    $result.export.consumer_image_content.exact_match -ne $true -or
                    $result.export.editor_retained_after_copy -ne $true -or
                    $result.export.cleanup_after_escape -ne $true) {
                    throw 'Scroll Copy did not preserve the verified image and editor lifecycle.'
                }
            }
            if ($case.Export -eq 'save') {
                if ($result.export.width -ne $result.stitched_frame.width -or
                    $result.export.height -ne $result.stitched_frame.height -or
                    $result.export.bytes -le 0 -or $result.export.content.exact_match -ne $true) {
                    throw 'Scroll Save did not preserve the verified image.'
                }
            }
            $manual = $result.manual_scroll_cleanup
            if ($null -eq $manual -or $manual.state -ne 'idle' -or
                $manual.frame_count -ne 0 -or $manual.can_finish -ne $false -or
                $manual.capture_in_flight -ne $false -or $manual.finish_in_flight -ne $false -or
                $manual.auto_capture_pending -ne $false -or $null -ne $manual.selection -or
                $manual.more_actions_visible -ne $false -or $manual.annotation_controls_visible -ne $false) {
                throw 'Scroll session resources were not released.'
            }
            foreach ($name in @('00-scroll-selected.png','01-scroll-initial-frame.png','02-scroll-more.png',
                                '03-scroll-control-ready.png','03-scroll-second-frame.png',
                                '04-scroll-stitched-overlay.png','04-scroll-stitched-source.png')) {
                $path = Join-Path $reports[0].DirectoryName "screenshots/$name"
                if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Item -LiteralPath $path).Length -le 8) {
                    throw "Missing scroll roundtrip screenshot or source: $name"
                }
            }
        }
        $cleanup = $result.cleanup
        $allowedStates = @('idle')
        if ($case.Result -eq 'scroll_roundtrip') { $allowedStates += @('completed','cancelled') }
        if ($null -eq $cleanup -or $cleanup.session_state -notin $allowedStates -or
            $cleanup.overlay_count -ne 0 -or $cleanup.pinned_count -ne 0 -or
            $cleanup.visible_process_windows -ne 0 -or
            $cleanup.capture_teardown_pending -ne $false -or $cleanup.capture_preflight_ready -ne $true) {
            throw "$($case.Name) window lifecycle cleanup incomplete."
        }
        $screenshots = @(Get-ChildItem -LiteralPath (Join-Path $reports[0].DirectoryName 'screenshots') -Filter *.png -File)
        if ($screenshots.Count -lt 1) { throw "$($case.Name) has no native screenshot evidence." }
        Write-Host "PASS: $($case.Name), native report, $($screenshots.Count) screenshots and cleanup"
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant() -ne $sha) {
        throw 'Executable changed during validation.'
    }
    if ($ScrollCorrectness) {
        'PASS: exact grid and sparse scroll stitching, Cancel/Copy/Save and cleanup' | Set-Content -LiteralPath $status
    } else {
        'PASS: capture Copy, Pin coexistence, scroll roundtrip and window cleanup' | Set-Content -LiteralPath $status
    }
} catch {
    ("FAILED: " + $_.Exception.Message) | Set-Content -LiteralPath $status
    throw
}
