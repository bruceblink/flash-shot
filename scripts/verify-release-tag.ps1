param(
    [Parameter(Mandatory = $true)]
    [string]$Tag
)

$ErrorActionPreference = "Stop"

if ($Tag -cnotmatch '\Av(?<version>(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*))\z') {
    throw "Release tag must use v<major>.<minor>.<patch>; received '$Tag'."
}

$version = $Matches.version
$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$metadata = & cargo metadata --locked --no-deps --format-version 1 --manifest-path (Join-Path $root "Cargo.toml") | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw "Cargo metadata failed." }
$package = $metadata.packages | Where-Object { $_.name -eq "flash-shot" } | Select-Object -First 1
if ($null -eq $package) {
    throw "Cargo metadata did not contain the flash-shot package."
}

if ($version -cne $package.version) {
    throw "Release tag $Tag does not match Cargo version $($package.version)."
}

Write-Host "Verified release tag $Tag for Flash Shot $($package.version)."
