# Verify actual app exit and decode the published recording outside the app.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$EvidenceRoot,
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string]$Ffmpeg,
    [switch]$VerifyTerminalRecovery
)
$ErrorActionPreference = 'Stop'
$EvidenceRoot = [IO.Path]::GetFullPath($EvidenceRoot)
$null = New-Item -ItemType Directory -Path $EvidenceRoot -Force
$status = Join-Path $EvidenceRoot 'ui-status.txt'
'INCOMPLETE' | Set-Content -LiteralPath $status
$sessionId = (Get-Process -Id $PID).SessionId
if (-not $IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $sessionId -eq 0 -or -not [Environment]::UserInteractive) {
    throw 'Recording Quit acceptance requires an isolated interactive hosted Windows runner.'
}
$exe = (Resolve-Path -LiteralPath $Executable).Path
$ffmpegExe = (Resolve-Path -LiteralPath $Ffmpeg).Path
$ffprobeExe = (Resolve-Path -LiteralPath (Join-Path (Split-Path -Parent $ffmpegExe) 'ffprobe.exe')).Path
$head = (& git rev-parse HEAD | Out-String).Trim()
if ($LASTEXITCODE -ne 0) { throw 'Cannot determine checkout commit.' }
$tree = (& git rev-parse 'HEAD^{tree}' | Out-String).Trim()
if ($LASTEXITCODE -ne 0) { throw 'Cannot determine checkout tree.' }
@("SHA=$head", "TREE=$tree", "EXE_SHA256=$((Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant())",
    "FFMPEG_SHA256=$((Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpegExe).Hash.ToLowerInvariant())",
    "FFPROBE_SHA256=$((Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobeExe).Hash.ToLowerInvariant())",
    "SESSION_ID=$sessionId", "USER_INTERACTIVE=$([Environment]::UserInteractive)") |
    Set-Content -LiteralPath (Join-Path $EvidenceRoot 'identity.txt')

function Invoke-QuitEvidenceProcess {
    param([string]$Program, [string[]]$Arguments, [string]$OutputRoot,
          [string]$Name, [int]$TimeoutMs, [switch]$Application)
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $Program
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    if ($Application) {
        $start.Environment['FLASH_SHOT_DEV_TOOL'] = 'overlay-interaction-acceptance'
        $start.Environment['FLASH_SHOT_FFMPEG'] = $ffmpegExe
        $null = $start.Environment.Remove('FLASH_SHOT_RECORDING_MICROPHONE')
        $null = $start.Environment.Remove('FLASH_SHOT_RECORDING_SYSTEM_AUDIO')
    }
    foreach ($arg in $Arguments) { $start.ArgumentList.Add($arg) }
    $proc = [Diagnostics.Process]::new()
    $proc.StartInfo = $start
    $started = $false
    $naturalExit = $false
    $stdout = $null
    $stderr = $null
    try {
        if (-not $proc.Start()) { throw "Could not start $Name." }
        $started = $true
        $processId = $proc.Id
        $stdout = $proc.StandardOutput.ReadToEndAsync()
        $stderr = $proc.StandardError.ReadToEndAsync()
        if (-not $proc.WaitForExit($TimeoutMs)) {
            throw "$Name exceeded its outer deadline; natural exit not confirmed."
        }
        $naturalExit = $true
        if ($proc.ExitCode -ne 0) { throw "$Name exited $($proc.ExitCode)." }
        if (-not $stdout.Wait(10000) -or -not $stderr.Wait(10000)) {
            throw "$Name output streams did not close."
        }
        return [pscustomobject]@{ ProcessId=$processId; Stdout=$stdout.GetAwaiter().GetResult() }
    } finally {
        try {
            if ($started) {
                if (-not $proc.HasExited) {
                    # Failure cleanup only; a killed app cannot pass.
                    $proc.Kill($true)
                    if (-not $proc.WaitForExit(10000)) { throw "$Name failure cleanup did not terminate." }
                }
                @("PID=$processId","EXIT=$($proc.ExitCode)","NATURAL_EXIT=$naturalExit") |
                    Set-Content -LiteralPath (Join-Path $OutputRoot "$Name-exit.txt")
                if ($null -ne $stdout -and $null -ne $stderr) {
                    if (-not $stdout.Wait(10000) -or -not $stderr.Wait(10000)) {
                        throw "$Name failure cleanup left output streams open."
                    }
                    $stdout.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $OutputRoot "$Name-stdout.log")
                    $stderr.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $OutputRoot "$Name-stderr.log")
                    Get-Content -LiteralPath (Join-Path $OutputRoot "$Name-stderr.log") -Tail 15 |
                        ForEach-Object { Write-Host ("{0}: {1}" -f $Name, $_) }
                }
            }
        } finally { $proc.Dispose() }
    }
}

foreach ($phase in @('active','paused','starting','stopping','support','audio')) {
    $caseRoot = Join-Path $EvidenceRoot $phase
    $null = New-Item -ItemType Directory -Path $caseRoot
    $sessions = Join-Path $caseRoot 'sessions'
    $before = @(Get-Process -Name ffmpeg -ErrorAction SilentlyContinue | Where-Object SessionId -eq $sessionId | ForEach-Object Id)
    $run = Invoke-QuitEvidenceProcess -Program $exe -Arguments @(
        '--allow-input','--capture-scenario',"recording-quit-$phase",'--locale','en','--theme','dark',
        '--timeout-ms','30000','--output-dir',$sessions
    ) -OutputRoot $caseRoot -Name 'app' -TimeoutMs 120000 -Application
    $probePhase = $phase -in @('support','audio')
    $outcome = if ($phase -eq 'starting' -or $probePhase) { 'no_worker' } else { 'published' }
    foreach ($marker in @("B6B2_APP_QUIT_CONFIRMED phase=$phase outcome=$outcome","B6B2_NATIVE_QUIT_RETURNED phase=$phase")) {
        if ([regex]::Matches($run.Stdout,"(?m)^$([regex]::Escape($marker))\r?$").Count -ne 1) {
            throw "Missing unique production Quit or natural return marker: $marker"
        }
    }
    $reports = @(Get-ChildItem -LiteralPath $sessions -Filter report.json -Recurse -File)
    if ($reports.Count -ne 1) { throw "Expected one $phase report." }
    $report = Get-Content -Raw -LiteralPath $reports[0].FullName | ConvertFrom-Json
    if ($report.status -ne 'passed' -or $report.workflow -ne 'recording_quit' -or
        $report.process_id -ne $run.ProcessId) {
        throw "$phase native report failed: $($report.error)"
    }
    $states = @($report.recording_states | Where-Object stage -eq 'quit_requested')
    if ($states.Count -ne 1) { throw 'Expected one actual pre-Quit state.' }
    $state = $states[0]
    $valid = switch ($phase) {
        'active' { $state.active -and -not $state.starting -and -not $state.paused -and -not $state.stopping }
        'paused' { $state.active -and -not $state.starting -and $state.paused -and -not $state.stopping }
        'starting' { -not $state.active -and $state.starting -and -not $state.paused -and -not $state.stopping }
        'stopping' { $state.active -and -not $state.starting -and -not $state.paused -and $state.stopping }
        'support' { -not $state.active -and -not $state.starting -and -not $state.paused -and -not $state.stopping -and $state.support_probe -and -not $state.audio_probe -and $state.probe_pid -gt 0 }
        'audio' { -not $state.active -and -not $state.starting -and -not $state.paused -and -not $state.stopping -and $state.audio_probe -and -not $state.support_probe -and $state.probe_pid -gt 0 }
    }
    if (-not $valid) { throw "$phase pre-Quit state did not match the requested phase." }
    if (-not $probePhase -and ($state.support_probe -or $state.audio_probe -or $null -ne $state.probe_pid)) {
        throw "$phase unexpectedly had an active probe."
    }
    if ($probePhase) {
        $probePid = [uint32]$state.probe_pid
        if ($probePid -in $before -or $probePid -eq $run.ProcessId) {
            throw "$phase did not observe a new owned probe child."
        }
        $receipt = "B6B2_PROBE_CANCELLED phase=$phase pid=$probePid cleanup_confirmed=true"
        $receiptPattern = "(?m)^$([regex]::Escape($receipt))\r?$"
        if ([regex]::Matches($run.Stdout,$receiptPattern).Count -ne 1) {
            throw "$phase missing verified cancellation and process-group cleanup receipt for PID $probePid."
        }
        $receiptIndex = $run.Stdout.IndexOf($receipt,[StringComparison]::Ordinal)
        $quitIndex = $run.Stdout.IndexOf("B6B2_APP_QUIT_CONFIRMED phase=$phase outcome=no_worker",[StringComparison]::Ordinal)
        if ($receiptIndex -lt 0 -or $quitIndex -lt 0 -or $receiptIndex -ge $quitIndex) {
            throw "$phase did not confirm probe cleanup before approving Quit."
        }
        $liveChild = Get-Process -Id $probePid -ErrorAction SilentlyContinue
        if ($null -ne $liveChild -and $liveChild.ProcessName -eq 'ffmpeg') {
            throw "$phase observed probe PID $probePid still running after Quit."
        }
    }
    $recordings = Join-Path $reports[0].Directory.FullName 'recordings'
    $files = @()
    if (Test-Path -LiteralPath $recordings -PathType Container) {
        $files = @(Get-ChildItem -LiteralPath $recordings -Force -Recurse -File)
    }
    if (@($files | Where-Object Name -Match '\.part[-.]').Count -ne 0) {
        throw "$phase left a staging recording."
    }
    $live = @(Get-Process -Name ffmpeg -ErrorAction SilentlyContinue |
        Where-Object { $_.SessionId -eq $sessionId -and $_.Id -notin $before })
    if ($live.Count -ne 0) { throw "$phase left new FFmpeg processes in the isolated session." }
    if ($phase -eq 'starting' -or $probePhase) {
        if ($files.Count -ne 0) { throw "$phase unexpectedly created recording files." }
        if ($probePhase) {
            @("PASS: $phase; owned live probe cancelled; verified cleanup before Quit; no recording files; natural exit",
                "PROBE_PID=$probePid") | Set-Content -LiteralPath (Join-Path $caseRoot 'verified.txt')
        } else {
            'PASS: starting; no worker; no recording files; natural exit' | Set-Content -LiteralPath (Join-Path $caseRoot 'verified.txt')
        }
        continue
    }
    if ($state.target -ne 'display' -or $state.progress_frame -lt 10 -or $state.progress_time_us -le 0) {
        throw "$phase missing real display recording evidence."
    }
    if ($files.Count -ne 1 -or $files[0].Extension -ne '.mp4' -or $files[0].Length -le 0) {
        throw "$phase did not publish exactly one nonempty MP4."
    }
    $video = $files[0]
    $probe = Invoke-QuitEvidenceProcess -Program $ffprobeExe -Arguments @(
        '-v','error','-show_streams','-show_format','-of','json',$video.FullName
    ) -OutputRoot $caseRoot -Name 'ffprobe' -TimeoutMs 15000
    $media = $probe.Stdout | ConvertFrom-Json
    $streams = @($media.streams)
    $width = [int]($report.display.bounds.right - $report.display.bounds.left)
    $height = [int]($report.display.bounds.bottom - $report.display.bounds.top)
    if ($streams.Count -ne 1 -or $streams[0].codec_type -ne 'video' -or
        $streams[0].codec_name -ne 'h264' -or
        $streams[0].width -ne (($width + 1) -band -2) -or
        $streams[0].height -ne (($height + 1) -band -2) -or
        [double]::Parse($media.format.duration,[Globalization.CultureInfo]::InvariantCulture) -le 0) {
        throw "$phase MP4 streams or dimensions failed independent verification."
    }
    $null = Invoke-QuitEvidenceProcess -Program $ffmpegExe -Arguments @(
        '-hide_banner','-v','error','-xerror','-nostdin','-i',$video.FullName,
        '-map','0:v:0','-f','null','-'
    ) -OutputRoot $caseRoot -Name 'full-decode' -TimeoutMs 30000
    @("PASS: $phase; H.264 full decode; no staging; no new live FFmpeg; natural exit",
        "BYTES=$($video.Length)","SHA256=$((Get-FileHash -Algorithm SHA256 -LiteralPath $video.FullName).Hash.ToLowerInvariant())",
        "DURATION=$($media.format.duration)","WIDTH=$($streams[0].width)","HEIGHT=$($streams[0].height)") |
        Set-Content -LiteralPath (Join-Path $caseRoot 'verified.txt')
}
if ($VerifyTerminalRecovery) {
    $caseRoot = Join-Path $EvidenceRoot 'b7-terminal-recovery'
    $null = New-Item -ItemType Directory -Path $caseRoot
    $b7Status = Join-Path $caseRoot 'verified.txt'
    'INCOMPLETE' | Set-Content -LiteralPath $b7Status
    $sessions = Join-Path $caseRoot 'sessions'
    $before = @(Get-Process -Name ffmpeg -ErrorAction SilentlyContinue | Where-Object SessionId -eq $sessionId | ForEach-Object Id)
    # This existing real Record-page scenario exits through the acceptance
    # worker, unlike the six production Quit cases. Suppress both legacy
    # terminal events inside the explicitly selected dev-tools scenario.
    $run = Invoke-QuitEvidenceProcess -Program $exe -Arguments @(
        '--allow-input','--capture-scenario','recording-failure-retry','--locale','en','--theme','dark',
        '--timeout-ms','30000','--output-dir',$sessions
    ) -OutputRoot $caseRoot -Name 'app' -TimeoutMs 180000 -Application
    foreach ($outcome in @('abandoned','published')) {
        $marker = "B7_LEGACY_TERMINAL_SUPPRESSED outcome=$outcome"
        if ([regex]::Matches($run.Stdout,"(?m)^$([regex]::Escape($marker))\r?$").Count -ne 1) {
            throw "Missing unique B7 suppressed legacy terminal evidence: $marker"
        }
    }
    $reports = @(Get-ChildItem -LiteralPath $sessions -Filter report.json -Recurse -File)
    if ($reports.Count -ne 1) { throw 'Expected one B7 Record recovery report.' }
    $report = Get-Content -Raw -LiteralPath $reports[0].FullName | ConvertFrom-Json
    if ($report.status -ne 'passed' -or $report.workflow -ne 'recording_failure_retry' -or
        $report.process_id -ne $run.ProcessId -or -not $report.recording.pause_observed -or
        -not $report.recording.resume_observed -or $report.recording.maximum_progress_frame -lt 10) {
        throw "B7 Record recovery report did not confirm failure/retry/pause/resume/stop: $($report.error)"
    }
    foreach ($stage in @('failed','saved')) {
        $states = @($report.recording_states | Where-Object stage -eq $stage)
        if ($states.Count -ne 1 -or $states[0].active -or $states[0].starting -or
            $states[0].stopping -or $states[0].paused -or $null -ne $states[0].target) {
            throw "B7 $stage did not return to an idle lifecycle."
        }
    }
    $recordings = Join-Path $reports[0].Directory.FullName 'recordings'
    $files = @(Get-ChildItem -LiteralPath $recordings -Force -Recurse -File)
    if ($files.Count -ne 1 -or $files[0].Extension -ne '.mp4' -or $files[0].Length -le 0 -or
        $files[0].Name -match '\.part[-.]' -or $files[0].Length -ne $report.recording.output_bytes) {
        throw 'B7 did not publish exactly one verified recording without staging.'
    }
    $live = @(Get-Process -Name ffmpeg -ErrorAction SilentlyContinue |
        Where-Object { $_.SessionId -eq $sessionId -and $_.Id -notin $before })
    if ($live.Count -ne 0) { throw 'B7 left new FFmpeg processes in the isolated session.' }
    $video = $files[0]
    $null = Invoke-QuitEvidenceProcess -Program $ffmpegExe -Arguments @(
        '-hide_banner','-v','error','-xerror','-nostdin','-i',$video.FullName,
        '-map','0:v:0','-f','null','-'
    ) -OutputRoot $caseRoot -Name 'full-decode' -TimeoutMs 30000
    @('PASS: legacy failure/success terminal events suppressed; real Record UI recovered; pause/resume/stop; independent full decode; no staging or FFmpeg process',
        "BYTES=$($video.Length)","SHA256=$((Get-FileHash -Algorithm SHA256 -LiteralPath $video.FullName).Hash.ToLowerInvariant())") |
        Set-Content -LiteralPath $b7Status
}
'PASS: four recording and two live probe Quit phases, natural exit, resource cleanup, and independent media verification' |
    Set-Content -LiteralPath $status
