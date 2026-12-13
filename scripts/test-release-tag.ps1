$ErrorActionPreference = "Stop"

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$script = Join-Path $PSScriptRoot "verify-release-tag.ps1"
$metadata = & cargo metadata --locked --no-deps --format-version 1 --manifest-path (Join-Path $root "Cargo.toml") | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw "Cannot obtain Cargo metadata for tag tests." }
$package = $metadata.packages | Where-Object { $_.name -eq "flash-shot" } | Select-Object -First 1
if ($null -eq $package) {
    throw "Cargo metadata did not contain the flash-shot package."
}
$versionParts = $package.version.Split('.')
$mismatchedPatch = ([int]$versionParts[2]) + 1
$mismatchedVersion = "$($versionParts[0]).$($versionParts[1]).$mismatchedPatch"
$validTag = "v$($package.version)"

function Assert-RejectedTag {
    param(
        [string]$Name,
        [string]$Tag,
        [string]$ExpectedError
    )

    # Require the specific validation error, not an unrelated command failure.
    try {
        & $script -Tag $Tag
    }
    catch {
        if (-not $_.Exception.Message.StartsWith($ExpectedError, [StringComparison]::Ordinal)) {
            throw "Tag case '$Name' failed for the wrong reason: $($_.Exception.Message)"
        }
        Write-Host "PASS: rejected $Name"
        return
    }
    throw "Tag case '$Name' unexpectedly accepted: $(ConvertTo-Json -InputObject $Tag -Compress)"
}

& $script -Tag $validTag
if ($LASTEXITCODE -ne 0) {
    throw "Matching release tag was rejected."
}
Assert-RejectedTag -Name "version mismatch" -Tag "v$mismatchedVersion" -ExpectedError "Release tag v$mismatchedVersion does not match Cargo version "

# Each record carries exactly one input, including any whitespace. Do not
# concatenate a string onto an array: PowerShell's comma operator binds more
# tightly than +, which can turn a valid tag into a separate negative case.
$invalidCases = @(
    @{ Name = "wrong prefix"; Tag = "release-$($package.version)" }
    @{ Name = "leading zero in major"; Tag = "v0$($versionParts[0]).$($versionParts[1]).$($versionParts[2])" }
    @{ Name = "leading zero in minor"; Tag = "v$($versionParts[0]).0$($versionParts[1]).$($versionParts[2])" }
    @{ Name = "leading zero in patch"; Tag = "v$($versionParts[0]).$($versionParts[1]).0$($versionParts[2])" }
    @{ Name = "uppercase prefix"; Tag = "V$($package.version)" }
    @{ Name = "prerelease suffix"; Tag = "$validTag-rc1" }
    @{ Name = "build metadata"; Tag = "$validTag+build" }
    @{ Name = "shell metacharacters"; Tag = "$validTag; echo invalid" }
    @{ Name = "leading space"; Tag = (" " + $validTag) }
    @{ Name = "trailing space"; Tag = ($validTag + " ") }
    @{ Name = "trailing LF"; Tag = ($validTag + [char]10) }
    @{ Name = "trailing CRLF"; Tag = ($validTag + [char]13 + [char]10) }
    @{ Name = "embedded LF"; Tag = ("v" + [char]10 + $package.version) }
)

foreach ($case in $invalidCases) {
    # Catch broken fixture construction before calling the production verifier.
    if ($case.Tag -isnot [string] -or $case.Tag -ceq $validTag) {
        throw "Invalid negative fixture: $($case.Name)"
    }
    Assert-RejectedTag -Name $case.Name -Tag $case.Tag -ExpectedError "Release tag must use "
}
Write-Host "PASS: valid tag, version mismatch, and $($invalidCases.Count) malformed tags."
