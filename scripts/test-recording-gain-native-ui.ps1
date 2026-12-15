# Device-free native S2a control input; never starts recording or discovers physical devices.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$EvidenceRoot,
    [Parameter(Mandatory = $true)][string]$Executable
)
$ErrorActionPreference = 'Stop'
$EvidenceRoot = [IO.Path]::GetFullPath($EvidenceRoot)
$null = New-Item -ItemType Directory -Path $EvidenceRoot -Force
$status = Join-Path $EvidenceRoot 'ui-status.txt'
'INCOMPLETE' | Set-Content -LiteralPath $status
$fixtureDir = $null

function Invoke-NativeGainProcess($start, $caseRoot, $CaseName, $Prefix) {
    $proc = [Diagnostics.Process]::new()
    $proc.StartInfo = $start
    $started = $false
    try {
        if (-not $proc.Start()) { throw "Could not start $CaseName." }
        $started = $true
        $nativePid = $proc.Id
        $stdout = $proc.StandardOutput.ReadToEndAsync()
        $stderr = $proc.StandardError.ReadToEndAsync()
        if (-not $proc.WaitForExit(180000)) { throw "$CaseName exceeded its timeout." }
        if ($proc.ExitCode -ne 0) { throw "$CaseName failed: exit $($proc.ExitCode)." }
    } finally {
        try {
            if ($started) {
                if (-not $proc.HasExited) { $proc.Kill($true); if (-not $proc.WaitForExit(10000)) { throw 'Native process did not terminate.' } }
                @("PID=$nativePid","EXIT=$($proc.ExitCode)") | Set-Content -LiteralPath (Join-Path $caseRoot "${Prefix}process-exit.txt")
                if (-not $stdout.Wait(10000) -or -not $stderr.Wait(10000)) { throw 'Native output streams did not close.' }
                $stdout.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $caseRoot "${Prefix}stdout.log")
                $stderrText = $stderr.GetAwaiter().GetResult()
                $stderrText | Set-Content -LiteralPath (Join-Path $caseRoot "${Prefix}stderr.log")
                if ($proc.ExitCode -ne 0) { Write-Host "Native diagnostic ($CaseName): $stderrText" }
            }
        } finally { $proc.Dispose() }
    }
    return $nativePid
}

try {
    $sessionId = (Get-Process -Id $PID).SessionId
    if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
        [Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
        $sessionId -eq 0 -or -not [Environment]::UserInteractive) {
        throw 'S2a requires an isolated interactive GitHub-hosted Windows desktop.'
    }
    $exe = (Resolve-Path -LiteralPath $Executable).Path
    $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant()
    $head = (& git rev-parse HEAD | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve checkout commit.' }
    $tree = (& git rev-parse 'HEAD^{tree}' | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve checkout tree.' }
    @("SHA=$head", "TREE=$tree", "EXE_SHA256=$sha", "SESSION_ID=$sessionId", "DEVICE_FREE_FIXTURE=true") |
        Set-Content -LiteralPath (Join-Path $EvidenceRoot 'identity.txt')
    # Compile a standalone, device-free fixture; never use the host FFmpeg for this scenario.
    $fixtureDir = Join-Path ([IO.Path]::GetTempPath()) ("flash-shot-s2a-" + [Guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $fixtureDir
    $fixture = Join-Path $fixtureDir 's2a-audio-fixture.exe'
    & rustc --edition=2024 -D warnings --target x86_64-pc-windows-msvc (Join-Path $PSScriptRoot 'fixtures/s2a-audio-probe.rs') -o $fixture
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $fixture -PathType Leaf)) { throw 'Cannot compile audio probe fixture.' }
    "AUDIO_FIXTURE_SHA256=$((Get-FileHash -Algorithm SHA256 -LiteralPath $fixture).Hash.ToLowerInvariant())" |
        Add-Content -LiteralPath (Join-Path $EvidenceRoot 'identity.txt')
    $cases = @(
        @{ Name='microphone-en'; Source='microphone'; Locale='en'; ReportLocale='English'; Mic=1; System=-6; Labels=@('off','mic: S2a fixture micropho...','system audio','auto'); Error='Could not save recording audio gain:' },
        @{ Name='system-zh'; Source='system'; Locale='zh-CN'; ReportLocale='简体中文'; Mic=-6; System=1; Labels=@('关闭','麦克风：S2a fixture micropho...','系统声音','自动'); Error='无法保存录屏音频增益：' }
    )
    $actions = @('gain-mouse-increase','gain-keyboard-coarse','gain-keyboard-fine','gain-shift-mouse-increase','gain-shift-mouse-decrease','gain-mouse-decrease','gain-mouse-reset','gain-locked-save','gain-retry')
    $gains = @(1,7,6,12,6,5,0,0,1)
    foreach ($case in $cases) {
        $caseRoot = Join-Path $EvidenceRoot $case.Name
        $null = New-Item -ItemType Directory -Path $caseRoot
        $start = [Diagnostics.ProcessStartInfo]::new()
        $start.FileName = $exe
        $start.WorkingDirectory = (Get-Location).Path
        $start.UseShellExecute = $false
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $start.Environment['FLASH_SHOT_DEV_TOOL'] = 'settings-interaction-acceptance'
        $start.Environment['FLASH_SHOT_FFMPEG'] = $fixture
        $start.Environment['FLASH_SHOT_S2A_AUDIO_FIXTURE_LOG'] = Join-Path $caseRoot 'audio-probes.log'
        $null = $start.Environment.Remove('FLASH_SHOT_RECORDING_MICROPHONE')
        $null = $start.Environment.Remove('FLASH_SHOT_RECORDING_SYSTEM_AUDIO')
        if ($case.Source -eq 'microphone') { $start.Environment['FLASH_SHOT_RECORDING_MICROPHONE'] = 'S2a fixture microphone' }
        else { $start.Environment['FLASH_SHOT_RECORDING_SYSTEM_AUDIO'] = 'S2a fixture system' }
        foreach ($arg in @('--allow-input','--exercise-record-gain','--exercise-record-gain-source-cycle','--locale',$case.Locale,'--theme','dark',
                '--width','980','--height','700','--timeout-ms','20000','--output-dir',$caseRoot)) {
            $start.ArgumentList.Add($arg)
        }
        $nativePid = Invoke-NativeGainProcess $start $caseRoot $case.Name ''
        $session = Join-Path $caseRoot "session-$nativePid"
        $report = Get-Content -Raw -LiteralPath (Join-Path $session 'report.json') | ConvertFrom-Json
        $gain = $report.recording_gain
        if ($report.schema -ne 13 -or $report.status -ne 'passed' -or -not $report.input_authorized -or
            $report.locale -ne $case.ReportLocale -or
            $gain.source -ne $case.Source -or -not $gain.locked_save_preserved_bytes -or
            $gain.steps.Count -ne $actions.Count -or -not $report.cleanup.cursor_restored -or
            -not $report.cleanup.input_released -or -not $report.cleanup.window_demoted -or
            -not $report.cleanup.process_exit_requested -or $gain.saved_values.Count -ne 2 -or
            $gain.saved_values[0] -ne ($case.Mic + 1) -or $gain.saved_values[1] -ne ($case.System + 1)) {
            throw "Invalid gain evidence for $($case.Name)."
        }
        for ($i = 0; $i -lt $actions.Count; $i++) {
            $step = $gain.steps[$i]
            if ($step.action -ne $actions[$i] -or $step.observed_gain -ne $gains[$i] -or
                $step.screenshot -ne "$($actions[$i]).png" -or
                (Get-Item -LiteralPath (Join-Path $session $step.screenshot)).Length -le 0) {
                throw "Missing or invalid native action $($actions[$i])."
            }
        }
        if (-not $gain.steps[7].observed_status.StartsWith($case.Error)) { throw 'Missing localized failure.' }
        $cycles = $gain.source_cycle_steps
        if ($cycles.Count -ne 10) { throw 'Missing source cycle evidence.' }
        $cycleNames = @('disabled','microphone','system','automatic')
        $cycleDevices = @($null,'S2a fixture microphone','default',$null)
        $mic = $case.Mic
        $system = $case.System
        $i = 0
        for ($pass = 1; $pass -le 2; $pass++) {
            for ($j = 0; $j -lt 4; $j++) {
                $name = $cycleNames[$j]
                $expectedGain = switch ($name) {
                    'disabled' { $null }
                    'microphone' { $mic }
                    'system' { $system }
                    'automatic' { if ($case.Source -eq 'microphone') { $mic } else { $system } }
                }
                $action = "cycle-$pass-$name"
                $step = $cycles[$i++]
                if ($step.action -ne $action -or $step.selection -cne $case.Labels[$j] -or
                    $step.selection_kind -cne $name -or $step.explicit_device -cne $cycleDevices[$j] -or
                    $step.observed_gain -ne $expectedGain -or $step.saved_values.Count -ne 2 -or
                    $step.saved_values[0] -ne $mic -or $step.saved_values[1] -ne $system -or
                    $step.screenshot -ne "$action.png" -or
                    (Get-Item -LiteralPath (Join-Path $session $step.screenshot)).Length -le 0) {
                    throw "Invalid source cycle action $action."
                }
                if ($pass -eq 1 -and ($name -eq 'microphone' -or $name -eq 'system')) {
                    if ($name -eq 'microphone') { $mic++; $expectedGain = $mic }
                    else { $system++; $expectedGain = $system }
                    $action = "cycle-$pass-$name-adjust"
                    $step = $cycles[$i++]
                    if ($step.action -ne $action -or $step.selection -cne $case.Labels[$j] -or
                        $step.selection_kind -cne $name -or $step.explicit_device -cne $cycleDevices[$j] -or
                        $step.observed_gain -ne $expectedGain -or $step.saved_values.Count -ne 2 -or
                        $step.saved_values[0] -ne $mic -or $step.saved_values[1] -ne $system -or
                        $step.screenshot -ne "$action.png" -or
                        (Get-Item -LiteralPath (Join-Path $session $step.screenshot)).Length -le 0) {
                        throw "Invalid source adjustment $action."
                    }
                }
            }
        }
        $probeLog = @(Get-Content -LiteralPath (Join-Path $caseRoot 'audio-probes.log'))
        $expectedProbes = @('version','formats','devices','listing') * 8
        if (($probeLog -join ',') -cne ($expectedProbes -join ',')) { throw 'Unexpected probe fixture invocation sequence.' }
        $settings = Get-Content -Raw -LiteralPath (Join-Path $session 'settings.json') | ConvertFrom-Json
        if ($settings.recording_microphone_gain_db -ne $mic -or $settings.recording_system_audio_gain_db -ne $system) {
            throw 'Persisted profile differs from the report.'
        }
        Write-Host "S2A_GAIN_UI_PASS $($case.Name) actions=$($gain.steps.Count) saved=$($gain.saved_values -join ',')"
        Write-Host "S2A_SOURCE_CYCLE_PASS $($case.Name) actions=$($cycles.Count) probes=$($probeLog.Count) saved=$($gain.saved_values -join ',')"

        # Restart the same executable only after the first process exited successfully.
        # The new process must read the original session settings; no copied or reseeded profile.
        $profile = Join-Path $session 'settings.json'
        $beforeHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $profile).Hash
        $start.ArgumentList.Clear()
        $start.Environment['FLASH_SHOT_S2A_AUDIO_FIXTURE_LOG'] = Join-Path $caseRoot 'restart-audio-probes.log'
        foreach ($arg in @('--allow-input','--resume-record-gain-session',"session-$nativePid",'--locale',$case.Locale,'--theme','dark',
                '--width','980','--height','700','--timeout-ms','20000','--output-dir',$caseRoot)) {
            $start.ArgumentList.Add($arg)
        }
        $restartPid = Invoke-NativeGainProcess $start $caseRoot "$($case.Name)-restart" 'restart-'
        if ($restartPid -eq $nativePid) { throw 'Restart must have a distinct process identity.' }
        $restartSession = Join-Path $caseRoot "session-$restartPid"
        $restartReport = Get-Content -Raw -LiteralPath (Join-Path $restartSession 'report.json') | ConvertFrom-Json
        $restart = $restartReport.recording_gain_restart
        $automaticGain = if ($case.Source -eq 'microphone') { $mic } else { $system }
        if ($restartReport.schema -ne 14 -or $restartReport.status -ne 'passed' -or -not $restartReport.input_authorized -or
            $restartReport.locale -ne $case.ReportLocale -or $restartReport.theme -ne $report.theme -or
            $null -ne $restartReport.recording_gain -or $restart.previous_pid -ne $nativePid -or $restart.process_pid -ne $restartPid -or
            -not $restart.settings_preserved_bytes -or $restart.saved_values.Count -ne 2 -or
            $restart.saved_values[0] -ne $mic -or $restart.saved_values[1] -ne $system -or
            $restart.initial_gain -ne $automaticGain -or $restart.initial_screenshot -ne 'restart-initial.png' -or
            (Get-Item -LiteralPath (Join-Path $restartSession $restart.initial_screenshot)).Length -le 0 -or
            -not $restartReport.cleanup.cursor_restored -or -not $restartReport.cleanup.input_released -or
            -not $restartReport.cleanup.window_demoted -or -not $restartReport.cleanup.process_exit_requested) {
            throw "Invalid restart evidence for $($case.Name)."
        }
        $restartCycles = $restart.source_cycle_steps
        if ($restartCycles.Count -ne 4) { throw 'Missing restart source switches.' }
        $restartGains = @($null, $mic, $system, $automaticGain)
        for ($j = 0; $j -lt 4; $j++) {
            $step = $restartCycles[$j]
            $name = $cycleNames[$j]
            $action = "cycle-1-$name"
            if ($step.action -ne $action -or $step.selection -cne $case.Labels[$j] -or
                $step.selection_kind -cne $name -or $step.explicit_device -cne $cycleDevices[$j] -or
                $step.observed_gain -ne $restartGains[$j] -or $step.saved_values.Count -ne 2 -or
                $step.saved_values[0] -ne $mic -or $step.saved_values[1] -ne $system -or
                $step.screenshot -ne "$action.png" -or
                (Get-Item -LiteralPath (Join-Path $restartSession $step.screenshot)).Length -le 0) {
                throw "Invalid restart source switch $action."
            }
        }
        $restartProbes = @(Get-Content -LiteralPath (Join-Path $caseRoot 'restart-audio-probes.log'))
        $expectedRestartProbes = @('version','formats','devices','listing') * 4
        $afterHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $profile).Hash
        if (($restartProbes -join ',') -cne ($expectedRestartProbes -join ',') -or $afterHash -cne $beforeHash -or
            (Test-Path -LiteralPath (Join-Path $restartSession 'settings.json'))) {
            throw 'Restart probe sequence or unchanged original settings check failed.'
        }
        @("PREVIOUS_PID=$nativePid","RESTART_PID=$restartPid","BEFORE_SHA256=$beforeHash","AFTER_SHA256=$afterHash") |
            Set-Content -LiteralPath (Join-Path $caseRoot 'restart-profile-identity.txt')
        Write-Host "S2A_RESTART_PASS $($case.Name) previous=$nativePid new=$restartPid switches=$($restartCycles.Count) probes=$($restartProbes.Count) saved=$($restart.saved_values -join ',')"
    }
    'PASS' | Set-Content -LiteralPath $status
} catch {
    "FAILED: $_" | Set-Content -LiteralPath $status
    throw
} finally {
    if ($fixtureDir -and (Test-Path -LiteralPath $fixtureDir -PathType Container)) {
        Remove-Item -LiteralPath $fixtureDir -Recurse -Force
    }
}
