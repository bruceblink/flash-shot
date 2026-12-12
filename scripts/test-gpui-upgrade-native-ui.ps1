# Same executable as B3 gate, separate processes for capture/Pin/scroll window lifecycle.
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

    # Each scenario owns a fresh isolated profile and uses existing real-input checks.
    # No global clipboard opt-in. Require the production runner's final report and cleanup.
    $cases = @(
        @{ Name='copy-only'; Workflow='capture_copy_only'; Result='capture_actions'; Extra=@() },
        @{ Name='pins-coexist'; Workflow='capture_pins_coexist'; Result='pins_coexist'; Extra=@() },
        @{ Name='scroll-roundtrip'; Workflow='capture_scroll_roundtrip'; Result='scroll_roundtrip'; Extra=@('--scroll-export','cancel') }
    )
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
        foreach ($arg in (@('--allow-input','--capture-scenario',$case.Name,'--locale','en','--theme','dark',
                    '--timeout-ms','30000','--output-dir',$output) + $case.Extra)) {
            $start.ArgumentList.Add($arg)
        }
        $proc = [Diagnostics.Process]::new()
        $proc.StartInfo = $start
        $started = $false
        $stdout = $null
        $stderr = $null
        try {
            if (-not $proc.Start()) { throw "Could not start $($case.Name)." }
            $started = $true
            $nativePid = $proc.Id
            $stdout = $proc.StandardOutput.ReadToEndAsync()
            $stderr = $proc.StandardError.ReadToEndAsync()
            if (-not $proc.WaitForExit(300000)) { throw "$($case.Name) exceeded 300-second bound." }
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
        if ($case.Name -eq 'scroll-roundtrip') {
            if ($report.schema_version -lt 36 -or
                $result.wheel_target_window -ne $result.fixture_window.handle -or
                $result.wheel_target_window -eq 0 -or $result.wheel_count -ne 1 -or
                $result.last_wheel_delta -ne -360 -or $result.fixture_offset_before -ne 0 -or
                $result.fixture_offset_after -ne 288 -or $result.cursor_restored -ne $true -or
                $result.stitched_height_increased -ne $true -or
                $result.stitched_frame.width -ne $result.initial_frame.width -or
                $result.stitched_frame.height -le $result.initial_frame.height -or
                $result.stitched_frame.screenshot -ne 'screenshots/04-scroll-stitched-source.png' -or
                $result.export.action -ne 'cancel') {
                throw 'Scroll roundtrip input, stitched-source or Cancel evidence is incomplete.'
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
        if ($case.Name -eq 'scroll-roundtrip') { $allowedStates += @('completed','cancelled') }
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
    'PASS: capture Copy, Pin coexistence, scroll roundtrip and window cleanup' | Set-Content -LiteralPath $status
} catch {
    ("FAILED: " + $_.Exception.Message) | Set-Content -LiteralPath $status
    throw
}
