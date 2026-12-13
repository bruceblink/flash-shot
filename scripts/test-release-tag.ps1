$ErrorActionPreference = "Stop"

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$script = Join-Path $PSScriptRoot "verify-release-tag.ps1"
$metadata = & cargo metadata --locked --no-deps --format-version 1 --manifest-path (Join-Path $root "Cargo.toml") | ConvertFrom-Json
$package = $metadata.packages | Where-Object { $_.name -eq "flash-shot" } | Select-Object -First 1
if ($null -eq $package) {
    throw "Cargo metadata did not contain the flash-shot package."
}
$versionParts = $package.version.Split('.')
$mismatchedPatch = ([int]$versionParts[2]) + 1
$mismatchedVersion = "$($versionParts[0]).$($versionParts[1]).$mismatchedPatch"

& $script -Tag "v$($package.version)"
if ($LASTEXITCODE -ne 0) {
    throw "Matching release tag was rejected."
}

$failed = $false
try {
    & $script -Tag "v$mismatchedVersion"
    $failed = $LASTEXITCODE -ne 0
}
catch {
    $failed = $true
}
if (-not $failed) {
    throw "Version-mismatched release tag was accepted."
}

$failed = $false
try {
    & $script -Tag "release-$($package.version)"
    $failed = $LASTEXITCODE -ne 0
}
catch {
    $failed = $true
}
if (-not $failed) {
    throw "Malformed release tag was accepted."
}

# A tag is passed as data, never as script text. Reject ambiguous stable tags.
foreach ($invalidTag in @("v01.2.3", "V0.2.1", "v0.2.1-rc1", "v0.2.1; echo invalid", "v0.2.1" + [Environment]::NewLine)) {
    $rejected = $false
    try {
        & $script -Tag $invalidTag
        $rejected = $LASTEXITCODE -ne 0
    }
    catch {
        $rejected = $true
    }
    if (-not $rejected) { throw "Ambiguous or malformed tag accepted." }
}
