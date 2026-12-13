param(
    [Parameter(Mandatory = $true)]
    [string]$EvidenceRoot,
    [switch]$AllowDesktopAccess,
    [switch]$RequireHostedRunner,
    [string[]]$OrdinaryTestLog = @()
)

$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $false

# This check must precede all desktop inspection and test execution.
if (-not $AllowDesktopAccess) {
    throw "Native desktop tests require explicit -AllowDesktopAccess on an isolated Windows desktop."
}
if (-not $IsWindows) {
    throw "Native desktop tests require Windows."
}
$sessionId = (Get-Process -Id $PID).SessionId
if ($sessionId -eq 0 -or -not [Environment]::UserInteractive) {
    throw "Native desktop tests require a nonzero interactive Windows session."
}
if ($RequireHostedRunner -and $env:RUNNER_ENVIRONMENT -ne "github-hosted") {
    throw "CI desktop tests require an isolated GitHub-hosted runner."
}

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$evidence = [IO.Path]::GetFullPath($EvidenceRoot)
New-Item -ItemType Directory -Force -Path $evidence | Out-Null
$expected = @(
    "capture::tests::captures_an_immutable_virtual_desktop_frame",
    "capture::tests::captures_a_valid_frame_when_cursor_compositing_is_enabled",
    "capture::tests::captures_one_immutable_frame_for_each_display",
    "clipboard::platform::tests::clipboard_owner_is_a_hidden_thread_window_with_bounded_lifetime",
    "cursor::tests::system_cursor_has_a_physical_position",
    "display::tests::system_has_at_least_one_valid_physical_display",
    "shortcut::tests::capture_hotkey_registers_and_stops_cleanly",
    "shortcut::tests::multiple_hotkeys_register_and_stop_on_one_listener_thread",
    "shortcut::tests::native_conflict_releases_prior_registrations_for_retry",
    "tray::tests::tray_starts_and_stops_cleanly",
    "window_inspector::tests::system_inspector_finds_a_real_desktop_target"
)
$baseArgs = @("test", "--locked", "-p", "flash-shot-infra-windows", "--lib", "--target", "x86_64-pc-windows-msvc")
$permissionName = "FLASH_SHOT_ALLOW_NATIVE_DESKTOP_TESTS"
$priorPermission = [Environment]::GetEnvironmentVariable($permissionName, "Process")
$guardMessage = "native desktop tests require explicit permission: FLASH_SHOT_ALLOW_NATIVE_DESKTOP_TESTS=1"

function Invoke-DesktopCargo {
    param([string]$Name, [string[]]$CargoArgs)
    $log = Join-Path $evidence "$Name.log"
    & cargo @CargoArgs 2>&1 | Tee-Object -FilePath $log | Out-Host
    $code = $LASTEXITCODE
    "EXIT=$code" | Add-Content -LiteralPath $log
    return $code
}

function Assert-TestOutcome {
    param([string]$Log, [string]$TestName, [string]$Outcome)
    $pattern = '(?m)^test ' + [regex]::Escape($TestName) + ' \.\.\. ' + $Outcome + '\r?$'
    if ([regex]::Matches($Log, $pattern).Count -ne 1) {
        throw "Expected exactly one $Outcome record for $TestName."
    }
}

Push-Location $root
try {
    @("SESSION_ID=$sessionId", "USER_INTERACTIVE=$([Environment]::UserInteractive)", "RUNNER_ENVIRONMENT=$env:RUNNER_ENVIRONMENT", "EXPECTED_COUNT=$($expected.Count)") |
        Set-Content -LiteralPath (Join-Path $evidence "desktop-environment.txt")
    [Environment]::SetEnvironmentVariable($permissionName, $null, "Process")

    foreach ($logPath in $OrdinaryTestLog) {
        $ordinary = Get-Content -Raw -LiteralPath $logPath
        foreach ($name in $expected) {
            Assert-TestOutcome $ordinary $name 'ignored(?:, [^\r\n]*)?'
            if ($ordinary -match ('(?m)^test ' + [regex]::Escape($name) + ' \.\.\. ok\r?$')) {
                throw "Ordinary tests unexpectedly accessed the desktop: $name"
            }
        }
    }
    if ($OrdinaryTestLog.Count -gt 0) {
        "PASS: all $($expected.Count) desktop tests ignored in $($OrdinaryTestLog.Count) ordinary workspace logs" |
            Set-Content -LiteralPath (Join-Path $evidence "ordinary-isolation.txt")
    }

    $code = Invoke-DesktopCargo "ignored-inventory" ($baseArgs + @("--", "--ignored", "--list"))
    if ($code -ne 0) { throw "Cannot enumerate isolated desktop tests." }
    $listing = Get-Content -Raw -LiteralPath (Join-Path $evidence "ignored-inventory.log")
    $actual = @([regex]::Matches($listing, '(?m)^([A-Za-z0-9_:]+): test\r?$') | ForEach-Object { $_.Groups[1].Value })
    if ($actual.Count -ne $expected.Count -or (Compare-Object ($expected | Sort-Object) ($actual | Sort-Object))) {
        throw "Ignored desktop inventory differs from the reviewed native test list."
    }

    # Selecting ignored tests without permission must fail before touching the
    # desktop. Check every guard, not merely a single representative test.
    $code = Invoke-DesktopCargo "unauthorized" ($baseArgs + @("--", "--ignored", "--test-threads=1"))
    if ($code -eq 0) { throw "Unauthorized desktop tests unexpectedly succeeded." }
    $denied = Get-Content -Raw -LiteralPath (Join-Path $evidence "unauthorized.log")
    foreach ($name in $expected) {
        Assert-TestOutcome $denied $name "FAILED"
    }
    if ([regex]::Matches($denied, [regex]::Escape($guardMessage)).Count -ne $expected.Count) {
        throw "Not every unauthorized test failed at its desktop permission guard."
    }

    # The reviewed isolated desktop is now explicitly authorized.
    [Environment]::SetEnvironmentVariable($permissionName, "1", "Process")
    $code = Invoke-DesktopCargo "authorized" ($baseArgs + @("--", "--ignored", "--test-threads=1"))
    if ($code -ne 0) { throw "Authorized native desktop tests failed: $code" }
    $passed = Get-Content -Raw -LiteralPath (Join-Path $evidence "authorized.log")
    foreach ($name in $expected) {
        Assert-TestOutcome $passed $name "ok"
    }
    if ($passed -notmatch ("(?m)^test result: ok\. " + $expected.Count + " passed; 0 failed; 0 ignored;")) {
        throw "Native desktop test summary does not match the reviewed inventory."
    }
    "PASS: $($expected.Count) unauthorized guards and $($expected.Count) authorized native tests" |
        Set-Content -LiteralPath (Join-Path $evidence "native-desktop-gate.txt")
}
finally {
    [Environment]::SetEnvironmentVariable($permissionName, $priorPermission, "Process")
    Pop-Location
}
