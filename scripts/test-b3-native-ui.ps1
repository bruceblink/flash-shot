# Executes the B3 native editor workflow only on an isolated GitHub-hosted Windows desktop.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$EvidenceRoot,
    [Parameter(Mandatory = $true)][string]$Executable
)

$ErrorActionPreference = 'Stop'
$EvidenceRoot = [IO.Path]::GetFullPath($EvidenceRoot)
$null = New-Item -ItemType Directory -Path $EvidenceRoot -Force
$statusPath = Join-Path $EvidenceRoot 'ui-status.txt'
'INCOMPLETE' | Set-Content -LiteralPath $statusPath
try {
    $sessionId = (Get-Process -Id $PID).SessionId
    @(
        "RUNNER_ENVIRONMENT=$env:RUNNER_ENVIRONMENT"
        "SESSION_ID=$sessionId"
        "USER_INTERACTIVE=$([Environment]::UserInteractive)"
        "OS=$([Environment]::OSVersion.VersionString)"
    ) | Set-Content -LiteralPath (Join-Path $EvidenceRoot 'desktop-preflight.txt')
    if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
        [Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
        $sessionId -eq 0 -or -not [Environment]::UserInteractive) {
        throw 'B3 requires an isolated interactive GitHub-hosted Windows desktop; no input injected.'
    }
    $exe = (Resolve-Path -LiteralPath $Executable).Path
    $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant()
    $head = (& git rev-parse HEAD | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve the source commit.' }
    $tree = (& git rev-parse 'HEAD^{tree}' | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Cannot resolve the source tree.' }
    @("SHA=$head", "TREE=$tree", "EXE_SHA256=$sha", "EXE_BYTES=$((Get-Item -LiteralPath $exe).Length)") |
        Set-Content -LiteralPath (Join-Path $EvidenceRoot 'binary-identity.txt')
    $output = Join-Path $EvidenceRoot 'sessions'
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $exe
    $start.WorkingDirectory = (Get-Location).Path
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment['FLASH_SHOT_DEV_TOOL'] = 'overlay-interaction-acceptance'
    foreach ($arg in @('--allow-input', '--capture-scenario', 'editable-project-save',
            '--locale', 'en', '--theme', 'dark', '--timeout-ms', '20000',
            '--output-dir', $output)) {
        $start.ArgumentList.Add($arg)
    }
    $proc = [Diagnostics.Process]::new()
    $proc.StartInfo = $start
    $started = $false
    $stdout = $null
    $stderr = $null
    try {
        if (-not $proc.Start()) { throw 'Native editor process could not start.' }
        $started = $true
        $nativeProcessId = $proc.Id
        $stdout = $proc.StandardOutput.ReadToEndAsync()
        $stderr = $proc.StandardError.ReadToEndAsync()
        if (-not $proc.WaitForExit(240000)) {
            throw 'B3 native editor exceeded its 240-second execution bound.'
        }
        if ($proc.ExitCode -ne 0) { throw "Native editor failed with exit code $($proc.ExitCode)." }
    } finally {
        try {
            if ($started) {
                if (-not $proc.HasExited) {
                    $proc.Kill($true)
                    if (-not $proc.WaitForExit(10000)) { throw 'Native editor did not terminate after cleanup.' }
                }
                "PID=$nativeProcessId" | Set-Content -LiteralPath (Join-Path $EvidenceRoot 'process-exit.txt')
                "EXIT=$($proc.ExitCode)" | Add-Content -LiteralPath (Join-Path $EvidenceRoot 'process-exit.txt')
                if ($null -ne $stdout -and $null -ne $stderr) {
                    if (-not $stdout.Wait(10000) -or -not $stderr.Wait(10000)) {
                        throw 'Native editor output stream did not close within its cleanup bound.'
                    }
                    $stdout.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $EvidenceRoot 'stdout.log')
                    $stderr.GetAwaiter().GetResult() | Set-Content -LiteralPath (Join-Path $EvidenceRoot 'stderr.log')
                }
            }
        } finally {
            $proc.Dispose()
        }
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant() -ne $sha) {
        throw 'Release executable changed during validation.'
    }
    $reports = @(Get-ChildItem -LiteralPath $output -Filter report.json -Recurse -File)
    if ($reports.Count -ne 1) { throw "Expected exactly one native UI report; found $($reports.Count)." }
    $report = Get-Content -Raw -LiteralPath $reports[0].FullName | ConvertFrom-Json
    $project = $report.project_save
    if ($report.status -ne 'passed' -or $report.workflow -ne 'capture_editable_project_save' -or
        $report.schema_version -lt 35 -or $report.process_id -ne $nativeProcessId -or $null -eq $project) {
        throw 'Native project-save report is incomplete or failed.'
    }
    foreach ($field in @('cancelled_unchanged','overwrite_refused_unchanged','locked_sidecar_unchanged',
            'same_editor_retry','normalized_project_refusals_unchanged','orphan_sidecar_refusal_unchanged',
            'normalized_image_refusal_unchanged','normalized_annotations_refusal_unchanged','saved_annotations_match','reopened_annotations_match','no_staging_residue','input_released')) {
        if ($project.$field -ne $true) { throw "Required project result failed: $field" }
    }
    if ($project.saved_pixels.exact_match -ne $true -or $project.reopened_pixels.exact_match -ne $true -or
        $project.cleanup.session_state -ne 'idle' -or $project.cleanup.overlay_count -ne 0 -or
        $project.cleanup.pinned_count -ne 0 -or $project.cleanup.visible_process_windows -ne 0 -or
        $project.cleanup.capture_teardown_pending -ne $false -or $project.cleanup.capture_preflight_ready -ne $true) {
        throw 'Project readback or desktop cleanup evidence failed.'
    }
    $screenshots = Join-Path $reports[0].DirectoryName 'screenshots'
    foreach ($name in @('01-project-editor.png','02-project-cancel-dialog.png','03-project-cancelled.png',
            '04-project-refuse-dialog.png','05-project-refuse-confirm.png','06-project-refused.png',
            '07-project-locked-dialog.png','08-project-locked-confirm.png','09-project-rollback.png',
            '10-project-retry-dialog.png','11-project-retry-confirm.png','12-project-saved.png','13-project-reopened.png',
            'b8-project-missing-suffix-refused.png','b8-project-changed-suffix-refused.png',
            'b8-orphan-refused.png','b8-image-refused.png','b8-image-refusal-unchanged.png','b8-annotations-refused.png',
            '08-project-locked-confirm-final.png','11-project-retry-confirm-final.png')) {
        $path = Join-Path $screenshots $name
        if (-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Item -LiteralPath $path).Length -le 8) {
            throw "Missing native screenshot: $name"
        }
    }
    'PASS: actual Save dialog cancel/refusal/confirmation, final-path and orphan-sidecar refusals, locked-sidecar recovery, same-editor retry, reopened pixels/annotations, process exit and cleanup' |
        Set-Content -LiteralPath $statusPath
    Write-Host (Get-Content -Raw -LiteralPath $statusPath)
} catch {
    $failure = $_
    ("FAILED: " + $failure.Exception.Message) | Set-Content -LiteralPath $statusPath
    # Surface the actual runner error instead of only the process exit code. Keep the
    # full screenshots, report and control inventories in the evidence artifact.
    try {
        $stderrPath = Join-Path $EvidenceRoot 'stderr.log'
        if (Test-Path -LiteralPath $stderrPath -PathType Leaf) {
            Get-Content -LiteralPath $stderrPath -Tail 20 | ForEach-Object { Write-Host "Native stderr: $_" }
        }
        $sessions = Join-Path $EvidenceRoot 'sessions'
        if (Test-Path -LiteralPath $sessions -PathType Container) {
            Get-ChildItem -LiteralPath $sessions -Filter report.json -Recurse -File |
                ForEach-Object {
                    $failedReport = Get-Content -Raw -LiteralPath $_.FullName | ConvertFrom-Json
                    Write-Host "Native report status=$($failedReport.status); error=$($failedReport.error)"
                    $lastStep = @($failedReport.steps) | Select-Object -Last 1
                    if ($null -ne $lastStep) { Write-Host "Last native step: $($lastStep.action)" }
                }
        }
    } catch {
        Write-Warning "Could not print native failure details: $($_.Exception.Message)"
    }
    throw $failure
}
