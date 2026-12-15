# S2b first slice: real native capture backend, explicitly no audio input.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$EvidenceRoot,
    [Parameter(Mandatory = $true)][string]$Executable,
    [Parameter(Mandatory = $true)][string]$Ffmpeg
)
$ErrorActionPreference = 'Stop'
$EvidenceRoot = [IO.Path]::GetFullPath($EvidenceRoot)
$null = New-Item -ItemType Directory -Path $EvidenceRoot
$status = Join-Path $EvidenceRoot 'matrix-status.txt'
'INCOMPLETE' | Set-Content -LiteralPath $status
$fixture = $null
$fixtureStarted = $false
$fixtureOut = $null
$fixtureErr = $null
$sessionId = (Get-Process -Id $PID).SessionId
if (-not $IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $sessionId -eq 0 -or -not [Environment]::UserInteractive) {
    throw 'S2b silent recording requires an isolated interactive GitHub-hosted Windows desktop.'
}
$exe = (Resolve-Path -LiteralPath $Executable).Path
$ffmpegExe = (Resolve-Path -LiteralPath $Ffmpeg).Path
$ffprobeExe = (Resolve-Path -LiteralPath (Join-Path (Split-Path -Parent $ffmpegExe) 'ffprobe.exe')).Path
$head = (& git rev-parse HEAD | Out-String).Trim()
if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve checkout commit.' }
$tree = (& git rev-parse 'HEAD^{tree}' | Out-String).Trim()
if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve checkout tree.' }
$exeHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash
$ffmpegHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpegExe).Hash
$ffprobeHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobeExe).Hash
@("SHA=$head","TREE=$tree","EXE_SHA256=$exeHash","FFMPEG_SHA256=$ffmpegHash",
    "FFPROBE_SHA256=$ffprobeHash","SESSION_ID=$sessionId","AUDIO_INPUT=none") |
    Set-Content -LiteralPath (Join-Path $EvidenceRoot 'identity.txt')

# The only window messages are addressed to unique fixture windows owned by
# the exact process started below. No user input or real audio device is used.
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class FlashShotS2bFixture {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindow(string className, string title);
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")]
    public static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll", EntryPoint = "PostMessageW")]
    public static extern bool PostMessage(IntPtr window, uint message, IntPtr wparam, IntPtr lparam);
}
'@

function New-ProcessStart {
    param([string]$Program, [string[]]$Arguments, [string]$DevTool)
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $Program
    $start.WorkingDirectory = (Get-Location).Path
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    if ($DevTool) {
        $start.Environment['FLASH_SHOT_DEV_TOOL'] = $DevTool
        $start.Environment['FLASH_SHOT_FFMPEG'] = $ffmpegExe
        $null = $start.Environment.Remove('FLASH_SHOT_RECORDING_MICROPHONE')
        $null = $start.Environment.Remove('FLASH_SHOT_RECORDING_SYSTEM_AUDIO')
        $null = $start.Environment.Remove('FLASH_SHOT_B7_DROP_LEGACY_TERMINAL')
        $null = $start.Environment.Remove('FLASH_SHOT_RECORDING_START_FAILURE_ONCE')
    }
    foreach ($arg in $Arguments) { $start.ArgumentList.Add($arg) }
    return $start
}

function Invoke-MatrixProcess {
    param([string]$Program, [string[]]$Arguments, [string]$OutputRoot,
        [string]$Name, [int]$TimeoutMs, [string]$DevTool)
    $proc = [Diagnostics.Process]::new()
    $proc.StartInfo = (New-ProcessStart -Program $Program -Arguments $Arguments -DevTool $DevTool)
    $started = $false
    $natural = $false
    try {
        if (-not $proc.Start()) { throw "Could not start $Name." }
        $started = $true
        $processId = $proc.Id
        $out = $proc.StandardOutput.ReadToEndAsync()
        $err = $proc.StandardError.ReadToEndAsync()
        if (-not $proc.WaitForExit($TimeoutMs)) { throw "$Name timed out." }
        $natural = $true
        if ($proc.ExitCode -ne 0) { throw "$Name exited $($proc.ExitCode)." }
        if (-not $out.Wait(10000) -or -not $err.Wait(10000)) { throw "$Name streams did not close." }
        return $out.GetAwaiter().GetResult()
    } finally {
        try {
            if ($started) {
                if (-not $proc.HasExited) {
                    $proc.Kill($true)
                    if (-not $proc.WaitForExit(10000)) { throw "$Name failure cleanup timed out." }
                }
                @("PID=$processId","EXIT=$($proc.ExitCode)","NATURAL_EXIT=$natural") |
                    Set-Content -LiteralPath (Join-Path $OutputRoot "$Name-exit.txt")
                if (-not $out.Wait(10000) -or -not $err.Wait(10000)) { throw "$Name streams did not close." }
                $out.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $OutputRoot "$Name-stdout.log")
                $err.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $OutputRoot "$Name-stderr.log")
                if ($proc.ExitCode -ne 0) {
                    Write-Host "${Name} diagnostic: $($err.GetAwaiter().GetResult())"
                }
            }
        } finally { $proc.Dispose() }
    }
}

function Assert-SilentMedia {
    param($Media, [int]$Width, [int]$Height)
    $streams = @($Media.streams)
    if ($streams.Count -ne 1 -or $streams[0].codec_type -cne 'video' -or
        $streams[0].codec_name -cne 'h264') {
        throw 'Silent MP4 must have exactly one H.264 video stream and no audio or other streams.'
    }
    $duration = [double]::Parse($Media.format.duration,[Globalization.CultureInfo]::InvariantCulture)
    if (-not [double]::IsFinite($duration) -or $duration -le 0 -or
        $streams[0].width -ne $Width -or $streams[0].height -ne $Height -or
        'mp4' -notin ($Media.format.format_name -split ',')) {
        throw 'Silent MP4 dimensions, duration or container do not match.'
    }
    return $duration
}

function Get-OwnedFixtureWindow {
    param([string]$Title, [int]$ExpectedPid)
    $window = [FlashShotS2bFixture]::FindWindow('FlashShotRecordingWindowFixture', $Title)
    if ($window -eq [IntPtr]::Zero) { return [IntPtr]::Zero }
    [uint32]$owner = 0
    $null = [FlashShotS2bFixture]::GetWindowThreadProcessId($window, [ref]$owner)
    if ($owner -ne $ExpectedPid) { throw 'Fixture title belongs to an unrelated process.' }
    return $window
}

try {
    # Preflight: test the independent all-stream gate using an actual file with
    # a synthetic AAC tone, not a microphone/device and never a product artifact.
    $negativeRoot = Join-Path $EvidenceRoot 'negative-control'
    $null = New-Item -ItemType Directory -Path $negativeRoot
    $negative = Join-Path $negativeRoot 'unexpected-audio.mp4'
    $null = Invoke-MatrixProcess -Program $ffmpegExe -Arguments @(
        '-hide_banner','-v','error','-nostdin','-n','-f','lavfi','-i','color=c=black:s=64x64:r=10',
        '-f','lavfi','-i','sine=frequency=1000:sample_rate=48000','-t','1',
        '-c:v','libx264','-pix_fmt','yuv420p','-c:a','aac',$negative
    ) -OutputRoot $negativeRoot -Name 'generate' -TimeoutMs 30000
    $negativeJson = Invoke-MatrixProcess -Program $ffprobeExe -Arguments @(
        '-v','error','-show_streams','-show_format','-of','json',$negative
    ) -OutputRoot $negativeRoot -Name 'ffprobe' -TimeoutMs 15000
    $negativeMedia = $negativeJson | ConvertFrom-Json
    if (@($negativeMedia.streams | Where-Object { $_.codec_type -eq 'audio' -and $_.codec_name -eq 'aac' }).Count -ne 1) {
        throw 'Negative control did not actually contain an audio stream.'
    }
    $rejected = $false
    try { $null = Assert-SilentMedia $negativeMedia 64 64 }
    catch {
        if ($_.Exception.Message -notlike 'Silent MP4 must have exactly one*') { throw }
        $rejected = $true
    }
    if (-not $rejected) { throw 'Silent verifier accepted an unexpected audio stream.' }
    'PASS: synthetic AAC negative control rejected' | Set-Content -LiteralPath (Join-Path $negativeRoot 'verified.txt')

    $screenWidth = [FlashShotS2bFixture]::GetSystemMetrics(0)
    $screenHeight = [FlashShotS2bFixture]::GetSystemMetrics(1)
    if ($screenWidth -lt 640 -or $screenHeight -lt 480) { throw 'Primary desktop is too small for the silent matrix.' }
    $token = [Guid]::NewGuid().ToString('N')
    $titles = @('Backdrop','Target','Occluder') | ForEach-Object { "Flash Shot Recording Fixture $token $_" }
    $fixture = [Diagnostics.Process]::new()
    $fixture.StartInfo = (New-ProcessStart -Program $exe -Arguments @(
        '--window-target-child',$token,'100','100','500','400'
    ) -DevTool 'overlay-interaction-acceptance')
    if (-not $fixture.Start()) { throw 'Cannot start isolated window fixture.' }
    $fixtureStarted = $true
    $fixtureId = $fixture.Id
    $fixtureOut = $fixture.StandardOutput.ReadToEndAsync()
    $fixtureErr = $fixture.StandardError.ReadToEndAsync()
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $windows = @()
    do {
        if ($fixture.HasExited) { throw 'Window fixture exited before readiness.' }
        $windows = @($titles | ForEach-Object { Get-OwnedFixtureWindow $_ $fixtureId })
        if ($windows.Count -eq 3 -and [IntPtr]::Zero -notin $windows -and
            [FlashShotS2bFixture]::IsWindowVisible($windows[1])) { break }
        Start-Sleep -Milliseconds 50
    } while ($watch.ElapsedMilliseconds -lt 10000)
    if ($windows.Count -ne 3 -or [IntPtr]::Zero -in $windows -or
        -not [FlashShotS2bFixture]::IsWindowVisible($windows[1])) { throw 'Fixture readiness timed out.' }
    $rect = [FlashShotS2bFixture+Rect]::new()
    if (-not [FlashShotS2bFixture]::GetWindowRect($windows[1], [ref]$rect) -or
        [FlashShotS2bFixture]::GetDpiForWindow($windows[1]) -ne 96 -or
        $rect.Left -ne 100 -or $rect.Top -ne 100 -or $rect.Right -ne 500 -or $rect.Bottom -ne 400) {
        throw 'Fixture geometry or desktop DPI does not meet the fixed acceptance contract.'
    }
    @("PID=$fixtureId","TITLE=$($titles[1])","BOUNDS=100,100,500,400","DPI=96",
        "DISPLAY_WIDTH=$screenWidth","DISPLAY_HEIGHT=$screenHeight") |
        Set-Content -LiteralPath (Join-Path $EvidenceRoot 'fixture-identity.txt')
    $regionLeft = [int][Math]::Floor(($screenWidth - 640) / 2)
    $regionTop = [int][Math]::Floor(($screenHeight - 360) / 2)
    $cases = @(
        @{ Target='display'; Bounds=@(0,0,$screenWidth,$screenHeight) },
        @{ Target='region'; Bounds=@($regionLeft,$regionTop,($regionLeft+640),($regionTop+360)) },
        @{ Target='window'; Bounds=@(100,100,500,400) }
    )
    $before = @(Get-Process -Name ffmpeg,ffprobe -ErrorAction SilentlyContinue | Where-Object SessionId -eq $sessionId | ForEach-Object Id)
    foreach ($case in $cases) {
        if ($fixture.HasExited) { throw 'Recording fixture exited before case completion.' }
        $caseRoot = Join-Path $EvidenceRoot $case.Target
        $null = New-Item -ItemType Directory -Path $caseRoot
        $mediaRoot = Join-Path $caseRoot 'media'
        $null = New-Item -ItemType Directory -Path $mediaRoot
        $video = Join-Path $mediaRoot 'recording.mp4'
        $reportPath = Join-Path $caseRoot 'report.json'
        $appArgs = @($case.Target,$video,$reportPath)
        if ($case.Target -eq 'window') { $appArgs += $titles[1] }
        $null = Invoke-MatrixProcess -Program $exe -Arguments $appArgs -OutputRoot $caseRoot -Name 'app' -TimeoutMs 150000 -DevTool 'recording-acceptance'
        $report = Get-Content -Raw -LiteralPath $reportPath | ConvertFrom-Json
        $bounds = $report.source_bounds
        if ($report.schema_version -ne 3 -or $report.target -cne $case.Target -or
            $report.audio_stream_count -ne 0 -or -not $report.worker_joined -or
            -not $report.pause_observed -or -not $report.resume_observed -or
            $report.maximum_progress_frame -le 0 -or [string]::IsNullOrWhiteSpace($report.ffmpeg_version) -or
            ($report.output -cne $video) -or
            ($bounds.left -ne $case.Bounds[0]) -or ($bounds.top -ne $case.Bounds[1]) -or
            ($bounds.right -ne $case.Bounds[2]) -or ($bounds.bottom -ne $case.Bounds[3])) {
            throw "Invalid production worker or source bounds evidence for $($case.Target)."
        }
        $files = @(Get-ChildItem -LiteralPath $mediaRoot -Recurse -Force -File)
        if ($files.Count -ne 1 -or $files[0].FullName -cne $video -or
            $files[0].Length -le 0 -or $files[0].Length -ne $report.output_bytes) {
            throw 'Recording did not publish exactly one MP4 without staging.'
        }
        $width = (($case.Bounds[2] - $case.Bounds[0] + 1) -band -2)
        $height = (($case.Bounds[3] - $case.Bounds[1] + 1) -band -2)
        $probe = Invoke-MatrixProcess -Program $ffprobeExe -Arguments @(
            '-v','error','-show_streams','-show_format','-of','json',$video
        ) -OutputRoot $caseRoot -Name 'ffprobe' -TimeoutMs 15000
        $duration = Assert-SilentMedia ($probe | ConvertFrom-Json) $width $height
        if ($report.codec_name -cne 'h264' -or $report.width -ne $width -or $report.height -ne $height -or
            [Math]::Abs($duration - $report.duration_seconds) -gt 0.001) {
            throw 'Independent FFprobe metadata does not match production probe report.'
        }
        $null = Invoke-MatrixProcess -Program $ffmpegExe -Arguments @(
            '-hide_banner','-v','error','-xerror','-nostdin','-i',$video,'-map','0:v:0','-f','null','-'
        ) -OutputRoot $caseRoot -Name 'full-decode' -TimeoutMs 30000
        $live = @(Get-Process -Name ffmpeg,ffprobe -ErrorAction SilentlyContinue |
            Where-Object { $_.SessionId -eq $sessionId -and $_.Id -notin $before })
        if ($live.Count -ne 0) { throw 'New FFmpeg/FFprobe processes remain after the recording.' }
        @("PASS: $($case.Target); H.264; no audio; full decode; no staging; joined worker",
            "BYTES=$($files[0].Length)", "SHA256=$((Get-FileHash -Algorithm SHA256 -LiteralPath $video).Hash)",
            "WIDTH=$width","HEIGHT=$height","DURATION=$duration") |
            Set-Content -LiteralPath (Join-Path $caseRoot 'verified.txt')
        Write-Host "S2B_SILENT_PASS $($case.Target) dimensions=$($width)x$height streams=1 audio=0 worker_joined=true"
    }
    foreach ($title in $titles) {
        $window = Get-OwnedFixtureWindow $title $fixtureId
        if ($window -eq [IntPtr]::Zero -or
            -not [FlashShotS2bFixture]::PostMessage($window,0x0010,[IntPtr]::Zero,[IntPtr]::Zero)) {
            throw 'Could not close the exact owned fixture window.'
        }
    }
    if (-not $fixture.WaitForExit(10000) -or $fixture.ExitCode -ne 0) { throw 'Fixture did not exit normally.' }
    if (-not $fixtureOut.Wait(10000) -or -not $fixtureErr.Wait(10000)) { throw 'Fixture output streams did not close.' }
    $fixtureOut.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $EvidenceRoot 'fixture-stdout.log')
    $fixtureErr.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $EvidenceRoot 'fixture-stderr.log')
    @("PID=$fixtureId","EXIT=0","NATURAL_EXIT=True") |
        Set-Content -LiteralPath (Join-Path $EvidenceRoot 'fixture-exit.txt')
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash -cne $exeHash -or
        (Get-FileHash -Algorithm SHA256 -LiteralPath $ffmpegExe).Hash -cne $ffmpegHash -or
        (Get-FileHash -Algorithm SHA256 -LiteralPath $ffprobeExe).Hash -cne $ffprobeHash) {
        throw 'An executable changed during the matrix.'
    }
    'PASS' | Set-Content -LiteralPath $status
} catch {
    "FAILED: $_" | Set-Content -LiteralPath $status
    throw
} finally {
    if ($fixture) {
        try {
            if ($fixtureStarted) {
                $forced = -not $fixture.HasExited
                if ($forced) {
                    $fixture.Kill($true)
                    if (-not $fixture.WaitForExit(10000)) { throw 'Fixture failure cleanup timed out.' }
                }
                $fixtureExitPath = Join-Path $EvidenceRoot 'fixture-exit.txt'
                if (-not (Test-Path -LiteralPath $fixtureExitPath)) {
                    @("PID=$fixtureId","EXIT=$($fixture.ExitCode)","FORCED_CLEANUP=$forced") |
                        Set-Content -LiteralPath $fixtureExitPath
                    if ($fixtureOut -and $fixtureOut.Wait(10000)) {
                        $fixtureOut.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $EvidenceRoot 'fixture-stdout.log')
                    }
                    if ($fixtureErr -and $fixtureErr.Wait(10000)) {
                        $fixtureErr.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $EvidenceRoot 'fixture-stderr.log')
                    }
                }
            }
        } finally { $fixture.Dispose() }
    }
}
