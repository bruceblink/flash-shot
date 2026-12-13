# Re-run Cargo's ordinary test executables in a noninteractive Windows logon.
# Build only in the controller; the worker runs local, hashed test binaries.
param(
    [Parameter(Mandatory = $true)]
    [string]$EvidenceRoot,
    [string]$OrdinaryTestLog = "",
    [switch]$AllowNoninteractive,
    [switch]$Worker
)

$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $false
if (-not $IsWindows) { throw "Noninteractive workspace acceptance requires Windows." }
$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$evidence = [IO.Path]::GetFullPath($EvidenceRoot)
$manifestPath = Join-Path $evidence "manifest.json"
$statusPath = Join-Path $evidence "worker-status.json"
$permissionName = "FLASH_SHOT_ALLOW_NATIVE_DESKTOP_TESTS"

function Get-TestRecords([string]$Log) {
    @([regex]::Matches($Log, '(?m)^test (.+?) \.\.\. (ok|ignored)(?:, [^\r\n]*)?\r?$') |
        ForEach-Object { $_.Groups[1].Value + " = " + $_.Groups[2].Value } | Sort-Object)
}

function Assert-TestRecords([string[]]$Expected, [string[]]$Actual) {
    # Compare the sorted multiset, retaining duplicate names in different crates.
    if ($Expected.Count -eq 0 -or $Actual.Count -ne $Expected.Count -or
        ($Actual -join "\n") -cne ($Expected -join "\n")) {
        throw "Noninteractive test inventory or results differ from ordinary Cargo tests (expected $($Expected.Count), actual $($Actual.Count))."
    }
}

function Invoke-NoninteractiveWorker {
    $result = [ordered]@{ passed = $false; error = ""; count = 0 }
    try {
        $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
        $session = (Get-Process -Id $PID).SessionId
        $interactive = [Environment]::UserInteractive
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
        @("SESSION_ID=$session", "USER_INTERACTIVE=$interactive", "USER_SID=$identity", "EXPECTED_SID=$($manifest.user_sid)", "SHA=$($manifest.sha)", "TREE=$($manifest.tree)") |
            Set-Content -LiteralPath (Join-Path $evidence "worker-environment.txt")
        if ($session -ne 0 -or $interactive -or $identity -ne $manifest.user_sid) {
            throw "Worker is not in a session-0 noninteractive logon of the original runner user."
        }
        if ([Environment]::GetEnvironmentVariable($permissionName, "Process")) {
            throw "Unexpected native desktop authorization in noninteractive worker."
        }
        # Do not compile, install, or contact network services from this logon.
        $rootPrefix = $root.TrimEnd('\') + '\'
        $targetPrefix = ([IO.Path]::GetFullPath([string]$manifest.target_dir)).TrimEnd('\') + '\'
        $records = [Collections.Generic.List[string]]::new()
        $index = 0
        foreach ($test in @($manifest.tests)) {
            $index++
            $exe = (Resolve-Path -LiteralPath $test.executable).Path
            $cwd = (Resolve-Path -LiteralPath $test.working_directory).Path
            if (-not $exe.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase) -or
                -not ($cwd -eq $root -or $cwd.StartsWith($rootPrefix, [StringComparison]::OrdinalIgnoreCase)) -or
                -not $exe.EndsWith(".exe", [StringComparison]::OrdinalIgnoreCase)) {
                throw "Unexpected test executable or working directory."
            }
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash -ne $test.sha256) {
                throw "Test executable changed after Cargo enumeration: $exe"
            }
            $start = [Diagnostics.ProcessStartInfo]::new()
            $start.FileName = $exe
            $start.WorkingDirectory = $cwd
            $start.UseShellExecute = $false
            $start.CreateNoWindow = $true
            $start.RedirectStandardOutput = $true
            $start.RedirectStandardError = $true
            $start.ArgumentList.Add("--format")
            $start.ArgumentList.Add("pretty")
            $start.ArgumentList.Add("--color")
            $start.ArgumentList.Add("never")
            $start.Environment.Remove($permissionName) | Out-Null
            $start.Environment["CARGO_MANIFEST_DIR"] = $cwd
            $start.Environment["RUST_TEST_THREADS"] = "1"
            $proc = [Diagnostics.Process]::Start($start)
            try {
                $stdout = $proc.StandardOutput.ReadToEndAsync()
                $stderr = $proc.StandardError.ReadToEndAsync()
                if (-not $proc.WaitForExit(120000)) {
                    $proc.Kill($true)
                    if (-not $proc.WaitForExit(10000)) { throw "Timed-out test process could not be reaped." }
                    throw "Noninteractive test binary timed out: $($test.name)"
                }
                if (-not $stdout.Wait(10000) -or -not $stderr.Wait(10000)) {
                    throw "Noninteractive test output did not close: $($test.name)"
                }
                $out = $stdout.GetAwaiter().GetResult()
                $err = $stderr.GetAwaiter().GetResult()
                @("TEST=$($test.name)", "EXE_SHA256=$($test.sha256)", $out, $err, "EXIT=$($proc.ExitCode)") |
                    Set-Content -LiteralPath (Join-Path $evidence ("worker-{0:D2}.log" -f $index))
                if ($proc.ExitCode -ne 0) { throw "Noninteractive test binary failed: $($test.name)" }
                foreach ($record in @(Get-TestRecords $out)) { $records.Add($record) }
            }
            finally {
                if (-not $proc.HasExited) {
                    $proc.Kill($true)
                    $null = $proc.WaitForExit(10000)
                }
                $proc.Dispose()
            }
        }
        $actual = @($records | Sort-Object)
        Assert-TestRecords @($manifest.expected_records) $actual
        $actual | Set-Content -LiteralPath (Join-Path $evidence "noninteractive-records.txt")
        $result.count = $actual.Count
        $result.passed = $true
    }
    catch {
        $result.error = $_.Exception.Message
    }
    finally {
        $temp = "$statusPath.tmp"
        $result | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $temp
        Move-Item -LiteralPath $temp -Destination $statusPath
    }
    if (-not $result.passed) { throw $result.error }
}

if ($Worker) {
    Invoke-NoninteractiveWorker
    return
}

# Do not register tasks on a developer's desktop. The isolated GitHub-hosted
# controller must opt in; the worker independently checks its actual session.
if (-not $AllowNoninteractive -or $env:RUNNER_ENVIRONMENT -ne "github-hosted") {
    throw "Noninteractive workspace tests require explicit authorization on an isolated GitHub-hosted Windows runner."
}
if ((Get-Process -Id $PID).SessionId -eq 0 -or -not [Environment]::UserInteractive) {
    throw "Controller must be in the isolated runner's interactive session."
}
if ([string]::IsNullOrWhiteSpace($OrdinaryTestLog)) { throw "Ordinary Cargo test log is required." }
if (Test-Path -LiteralPath $evidence) { throw "Use a fresh noninteractive evidence directory." }
New-Item -ItemType Directory -Path $evidence | Out-Null
$expected = @(Get-TestRecords (Get-Content -Raw -LiteralPath $OrdinaryTestLog))
if ($expected.Count -eq 0) { throw "No ordinary test records to compare." }
if (@($expected | Where-Object { $_.EndsWith(" = ignored") }).Count -ne 11) {
    throw "Ordinary desktop isolation inventory differs from the 11 reviewed native tests."
}

Push-Location $root
$taskName = "FlashShot-Q1a-" + [Guid]::NewGuid().ToString("N")
$registered = $false
$priorPermission = [Environment]::GetEnvironmentVariable($permissionName, "Process")
try {
    [Environment]::SetEnvironmentVariable($permissionName, $null, "Process")
    $sha = (& git rev-parse HEAD | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw "Cannot resolve candidate SHA." }
    $tree = (& git rev-parse 'HEAD^{tree}' | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) { throw "Cannot resolve candidate tree." }
    $metadata = (& cargo metadata --locked --no-deps --format-version 1 | Out-String) | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "Cannot resolve target directory." }
    $buildLog = Join-Path $evidence "cargo-test-no-run.jsonl"
    & cargo test --workspace --locked --target x86_64-pc-windows-msvc --no-run --message-format=json 2>&1 |
        Tee-Object -FilePath $buildLog | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Cannot enumerate the ordinary test executables." }
    $tests = @(
        foreach ($line in Get-Content -LiteralPath $buildLog) {
            if (-not $line.StartsWith("{")) { continue }
            $entry = $line | ConvertFrom-Json
            if ($entry.reason -eq "compiler-artifact" -and $entry.profile.test -and $entry.executable) {
                $exe = (Resolve-Path -LiteralPath $entry.executable).Path
                [ordered]@{
                    name = [string]$entry.target.name
                    executable = $exe
                    working_directory = (Split-Path -Parent $entry.manifest_path)
                    sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash
                }
            }
        }
    )
    if ($tests.Count -eq 0 -or @($tests.executable | Sort-Object -Unique).Count -ne $tests.Count) {
        throw "Missing or duplicate ordinary test executables."
    }
    # Same local user, limited privileges, S4U: no password is stored.
    $user = [Security.Principal.WindowsIdentity]::GetCurrent()
    [ordered]@{
        sha = $sha; tree = $tree; user_sid = $user.User.Value
        target_dir = $metadata.target_directory
        tests = $tests; expected_records = $expected
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $manifestPath
    $expected | Set-Content -LiteralPath (Join-Path $evidence "ordinary-records.txt")
    $pwsh = (Get-Process -Id $PID).Path
    if (@($PSCommandPath, $evidence, $pwsh) | Where-Object { $_ -match '["\r\n]' }) {
        throw "Unexpected quote or newline in scheduled task path."
    }
    $arguments = '-NoProfile -NonInteractive -File "{0}" -EvidenceRoot "{1}" -Worker' -f $PSCommandPath, $evidence
    $action = New-ScheduledTaskAction -Execute $pwsh -Argument $arguments -WorkingDirectory $root
    $principal = New-ScheduledTaskPrincipal -UserId $user.Name -LogonType S4U -RunLevel Limited
    $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Minutes 8)
    Register-ScheduledTask -TaskName $taskName -Action $action -Principal $principal -Settings $settings |
        Out-Null
    $registered = $true
    $started = Get-Date
    Start-ScheduledTask -TaskName $taskName
    $deadline = [DateTime]::UtcNow.AddMinutes(9)
    do {
        Start-Sleep -Milliseconds 500
        $task = Get-ScheduledTask -TaskName $taskName
        $info = Get-ScheduledTaskInfo -TaskName $taskName
        if ($task.State -eq "Ready" -and $info.LastRunTime -ge $started.AddSeconds(-2) -and
            $info.LastTaskResult -ne 0 -and -not (Test-Path -LiteralPath $statusPath)) {
            throw "Noninteractive task exited before recording worker evidence (result $($info.LastTaskResult))."
        }
        if ([DateTime]::UtcNow -gt $deadline) { throw "Noninteractive workspace acceptance timed out." }
    } while ($task.State -eq "Running" -or $task.State -eq "Queued" -or -not (Test-Path -LiteralPath $statusPath))
    "TASK_LAST_RESULT=$($info.LastTaskResult)" | Set-Content -LiteralPath (Join-Path $evidence "task-result.txt")
    $result = Get-Content -Raw -LiteralPath $statusPath | ConvertFrom-Json
    if ($info.LastTaskResult -ne 0 -or -not $result.passed -or $result.count -ne $expected.Count) {
        throw "Noninteractive workspace acceptance failed: $($result.error) (task result $($info.LastTaskResult))."
    }
    $actual = @(Get-Content -LiteralPath (Join-Path $evidence "noninteractive-records.txt"))
    Assert-TestRecords $expected $actual
}
finally {
    try {
        if ($registered) {
            $task = Get-ScheduledTask -TaskName $taskName
            if ($task.State -eq "Running" -or $task.State -eq "Queued") {
                Stop-ScheduledTask -TaskName $taskName
            }
            Unregister-ScheduledTask -TaskName $taskName -Confirm:$false
            if (Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue) {
                throw "Temporary noninteractive task was not removed."
            }
            "PASS: temporary task removed" | Set-Content -LiteralPath (Join-Path $evidence "cleanup.txt")
        }
    }
    finally {
        [Environment]::SetEnvironmentVariable($permissionName, $priorPermission, "Process")
        Pop-Location
    }
}
"PASS: $($tests.Count) test executables and $($expected.Count) matching records in session 0" |
    Set-Content -LiteralPath (Join-Path $evidence "noninteractive-gate.txt")
