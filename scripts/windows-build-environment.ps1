# Source in the PowerShell process that invokes Cargo. Do not persist VS
# environment variables across GitHub Actions steps.
$script:FlashShotBuildRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

function Get-FlashShotRustVersion {
    $file = Join-Path $script:FlashShotBuildRoot "rust-toolchain.toml"
    $matches = [regex]::Matches((Get-Content -Raw -LiteralPath $file), '(?m)^channel\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"\s*$')
    if ($matches.Count -ne 1) { throw "Expected one exact Rust toolchain version." }
    return $matches[0].Groups[1].Value
}

function Assert-FlashShotRustToolchain {
    $version = Get-FlashShotRustVersion
    $compiler = & rustc -Vv
    if ($LASTEXITCODE -ne 0 -or
        -not ($compiler -contains "release: $version") -or
        -not ($compiler -contains "host: x86_64-pc-windows-msvc")) {
        throw "Expected Rust $version, native x86_64-pc-windows-msvc."
    }
}

function Install-FlashShotRustToolchain {
    $version = Get-FlashShotRustVersion
    & rustup toolchain install "$($version)-x86_64-pc-windows-msvc" --profile minimal --component rustfmt --component clippy
    if ($LASTEXITCODE -ne 0) { throw "Rust toolchain installation failed." }
    Assert-FlashShotRustToolchain
}

function Initialize-FlashShotWindowsBuild {
    if (-not $IsWindows) { throw "Native MSVC build requires Windows." }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -ne 0 -or -not $vs) { throw "No Visual Studio x64 C++ toolchain found." }
    Import-Module (Join-Path $vs 'Common7\Tools\Microsoft.VisualStudio.DevShell.dll')
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64'
    if ($env:VSCMD_ARG_TGT_ARCH -ne 'x64' -or -not $env:VCToolsInstallDir -or -not $env:WindowsSdkDir -or -not $env:WindowsSDKVersion) {
        throw "MSVC x64 or Windows SDK initialization failed."
    }
    $vc = [IO.Path]::GetFullPath($env:VCToolsInstallDir).TrimEnd('\') + '\'
    foreach ($name in @('cl.exe','link.exe')) {
        $tool = (Get-Command $name -ErrorAction Stop).Source
        if (-not $tool.StartsWith($vc, [StringComparison]::OrdinalIgnoreCase)) {
            throw "Unexpected $name location: $tool"
        }
    }
    $null = Get-Command cmake.exe -ErrorAction Stop
    Assert-FlashShotRustToolchain
}
