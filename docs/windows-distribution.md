# Windows Distribution and Deployment

The authoritative [Release policy](release-policy.md) governs version preparation, exact-mainline CI before tagging, signing/image decisions and post-publication checks. This manual provides operational commands; it does not authorize a new version by itself.

## Portable package

Build a versioned, unsigned portable ZIP from a Windows MSVC Rust host:

```powershell
.\scripts\package-portable.ps1
```

The output is written to `dist\FlashShot-<version>-windows-<architecture>.zip` with a matching `.sha256` file. The archive contains `flash-shot.exe`, `LICENSE.txt`, `README.md`, `README_EN.md`, and `PORTABLE.txt`.
The packaging script verifies the SHA-256 sidecar and this exact archive layout before reporting success. Re-check an existing archive independently with:

```powershell
.\scripts\verify-portable-package.ps1 -ArchivePath "dist\FlashShot-0.2.0-windows-x86_64.zip"
```

Before distributing a portable ZIP, run its release executable from a fresh temporary extraction and require it to stay alive for five seconds:

```powershell
.\scripts\smoke-portable-startup.ps1 -ArchivePath "dist\FlashShot-0.2.0-windows-x86_64.zip"
```

The smoke script sets `FLASH_SHOT_PROFILE_DIR` to a disposable directory and verifies that config,
data, cache, and history are initialized there. This is an isolated profile preflight, not a
substitute for manually testing on a clean Windows user account.

The package intentionally does not include FFmpeg. Recording users must install a compatible FFmpeg build or set `FLASH_SHOT_FFMPEG` to its executable path. This keeps the application license boundary and FFmpeg distribution choice explicit.

Use `-SkipBuild` only after producing the matching release executable for the current Rust host target:

```powershell
.\scripts\package-portable.ps1 -SkipBuild
```

## Installer

The project includes an Inno Setup 6 installer definition for a standard per-machine Windows install, including a Start menu shortcut and uninstaller. Validate the definition without installing Inno Setup or building an executable:

```powershell
.\scripts\package-installer.ps1 -ValidateOnly
```

To produce an unsigned installer, install Inno Setup 6, fetch the pinned official Simplified
Chinese messages, and pass the verified absolute path to the packager:

```powershell
$chineseMessages = .\scripts\fetch-inno-language.ps1
.\scripts\package-installer.ps1 -ChineseMessagesFile $chineseMessages
```

Exercise the actual setup, installed executable, isolated profile, and uninstaller without changing
the default per-machine installation policy. The smoke script uses Inno Setup's explicit
current-user command-line override and installs only into a unique temporary directory:

```powershell
.\scripts\smoke-installer.ps1 -InstallerPath "dist\FlashShot-0.2.0-windows-setup.exe"
```

Pass `-RequireSignature` on a release machine so the setup and the executable read back from the
installation directory must both have valid Authenticode signatures.

The fetch script uses Git to read `ChineseSimplified.isl` from pinned Inno Setup source commit
`3cfb0e5632828e0dd9b49400a185834e8f1ab570`, verifies SHA-256
`e0b0b350e2245f3c5e65586dfe43d574f6e7f06f2261149aba284954b3fc9a8d`, and caches the file under
`target\inno-languages`. The translation is listed on the
[official Inno Setup translations page](https://jrsoftware.org/files/istrans/) for version 6.5.0 and
newer; the upstream [Inno Setup license](https://github.com/jrsoftware/issrc/blob/main/license.txt)
permits redistribution while retaining its notices. Pinning both commit and bytes prevents a changed
network response from silently entering a release. If the selected Inno Setup installation already
contains the same language file, `package-installer.ps1` can still use that local compiler resource
without `-ChineseMessagesFile`.

The packaging step validates the Chinese locale identity and checks every compiler-relative
`MessagesFile` before it signs the executable. A missing local translation now has an actionable path
through `fetch-inno-language.ps1`; it does not require modifying the Inno Setup installation.

To require an Authenticode signature for both the installed executable and setup program, make `signtool.exe` and a usable code-signing certificate available, then run:

```powershell
.\scripts\package-installer.ps1 -RequireSignature
```

Before building on a release machine, validate the signing prerequisites without producing or
signing an artifact:

```powershell
.\scripts\package-installer.ps1 -ValidateOnly -RequireSignature
```

The preflight requires `signtool.exe` and a currently valid code-signing certificate with a private
key in `Cert:\CurrentUser\My`. Use `-SignToolPath <absolute-path>` when SignTool is not on `PATH`,
`-CertificateThumbprint <sha1>` to select a specific certificate, and `-TimestampUrl <absolute-http-or-https-url>`
to use an approved RFC 3161 endpoint. The default is `http://timestamp.digicert.com`, which is the
endpoint used for both signature operations. The same validated certificate is then used for both
`flash-shot.exe` and the setup executable. This preflight validates the endpoint format but does not
contact the timestamp service or replace the final signature verification performed during actual packaging.
`-RequireSignature` fails instead of silently publishing an unsigned artifact. The installer does
not bundle FFmpeg.

## Release manifest

After building the ZIP and/or setup executable, generate a machine-readable manifest from the assets and their verified SHA-256 sidecars:

```powershell
.\scripts\release-manifest.ps1 -AssetDirectory dist
```

The generated `release-manifest.json` records the Cargo version, Windows platform, asset names, lengths, and SHA-256 values. Supported asset names are `FlashShot-<version>-windows-<architecture>.zip` for a portable package and `FlashShot-<version>-windows-setup.exe` for the installer. Manifest generation requires exactly one of each artifact, matching the download verifier's release contract. Before uploading assets, re-verify the unchanged directory:

```powershell
.\scripts\release-manifest.ps1 -AssetDirectory dist -VerifyOnly
```

The tool rejects missing sidecars, malformed checksums, version-mismatched filenames, changed assets, and changed manifests.

## Manual update check

Flash Shot never downloads or installs updates. To enable the optional `Check Updates` button, configure an HTTPS endpoint that serves the generated `release-manifest.json`:

```powershell
$env:FLASH_SHOT_UPDATE_ENDPOINT = "https://releases.example.com/flash-shot/release-manifest.json"
```

The application makes no update network request until the user clicks the button. It accepts only schema-version-1 Windows manifests with nonempty, version-matched ZIP or EXE assets and valid SHA-256 metadata. The result tells the user whether a newer release exists and directs them to their configured release channel; downloading and installation remain manual.

## GitHub release workflow

The repository packages a Windows release when a `v<major>.<minor>.<patch>` tag is pushed, or when the `Release` workflow is manually run for an existing tag. Never create the formal tag before the exact version-preparation commit on main has passed its mainline CI. Complete the [Release policy](release-policy.md) gates first. On a clean synchronized main checkout, use Python 3.11+, Git and authenticated GitHub CLI.

```powershell
$tag = Read-Host "Approved new vMAJOR.MINOR.PATCH tag"
$sha = (git rev-parse HEAD).Trim()
python scripts/verify-release-ready.py --tag $tag
if ($LASTEXITCODE -ne 0) { throw "Pre-tag release gate failed; do not create the tag." }
# Review CI, release approval, signature mode and the absence of another publisher.
# Repeat immediately before tagging; use the exact accepted SHA, not floating HEAD.
if ((git rev-parse HEAD).Trim() -ne $sha) { throw "Version preparation changed." }
python scripts/verify-release-ready.py --tag $tag
if ($LASTEXITCODE -ne 0) { throw "Pre-tag release gate failed." }
git tag -a $tag $sha -m "Flash Shot $tag"
if ($LASTEXITCODE -ne 0) { throw "Tag creation failed." }
git push origin "refs/tags/$tag"
if ($LASTEXITCODE -ne 0) { throw "Tag push failed; inspect the existing tag before retrying." }
git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}"
```

If signed tags are required, use `git tag -s` instead of `-a` and verify the expected signing identity with `git verify-tag $tag` before push. Compare the remote peeled commit to $sha. Do not force-push a release tag. The read-only check does not create tags, and the existing workflow still starts after tag creation; this is an operator gate, not a server-side push restriction.

No signing secrets are required for the current GitHub workflow. The existing approved default deliberately builds unsigned Windows assets and accepts the normal SmartScreen and publisher-trust warning as an explicit project risk. Record the signing mode for every release; a signing failure must not silently fall back to unsigned mode. Users can inspect the source, SHA-256 sidecars, and
release manifest before running an asset.

`package-github-release.ps1` packages unsigned assets by default. The optional `-RequireSignature` mode
still supports a future operator who has a production PFX: it imports the PFX only into the workflow
user's `CurrentUser\My` store, selects a valid private Code Signing certificate, and removes every new
certificate plus the temporary PFX in `finally`. That mode is not used by the GitHub workflow and does
not require repository secrets for ordinary releases.

The workflow runs the Rust gates and completes the Release build, creates the portable ZIP and installer,
then performs portable startup and real current-user install/start/uninstall smoke tests on the fresh
GitHub runner. It verifies exact asset inventory, SHA-256 sidecars, and `release-manifest.json` before
creating a **draft** GitHub Release. Publishing the draft remains a deliberate operator action after
downloading and verifying the uploaded assets.

## Release checks

Use the checked-out tagged source and its exact Cargo version. Verify the remote tag commit and the pre-tag CI evidence before publication. Retain downloaded files in a fresh empty directory when inspecting assets; never combine files from different builds.

Before publishing a draft, download and verify every uploaded asset, its SHA-256 sidecar, and `release-manifest.json`; the command also performs the portable startup preflight:

```powershell
$tag = Read-Host "Existing approved draft tag"
.\scripts\verify-github-release.ps1 -Tag $tag -RequireDraft
```

With `-RequireDraft`, it also rejects a release that has already been published, keeping this check as an explicit pre-publish gate. It deletes its temporary download directory after a successful or failed check. Pass `-OutputDirectory target\release-v0.2.0` to retain the downloaded assets for manual inspection. The GitHub runner proves the unsigned setup, install, startup, and uninstall path on its fresh account; the operator still manually checks screenshot capture, annotation, save/copy, and the FFmpeg recording path before publishing the draft.

### Signature and artifact inspection

Before publishing, record the actual Authenticode status of the setup EXE, the extracted portable EXE and the installed EXE, and the approved signature mode. First use the existing verifier to download the draft to a new directory and validate its exact asset set, manifest, checksums and portable startup.

```powershell
$evidence = Join-Path "target" ("release-verification-" + [guid]::NewGuid())
.\scripts\verify-github-release.ps1 -Tag $tag -RequireDraft -OutputDirectory $evidence
$setup = @(Get-ChildItem -LiteralPath $evidence -Filter "*-windows-setup.exe" -File)
$zip = @(Get-ChildItem -LiteralPath $evidence -Filter "*-windows-*.zip" -File)
if ($setup.Count -ne 1 -or $zip.Count -ne 1) { throw "Unexpected asset inventory." }
$extract = Join-Path $evidence "portable-inspection"
Expand-Archive -LiteralPath $zip[0].FullName -DestinationPath $extract
$exe = @(Get-ChildItem -LiteralPath $extract -Filter "flash-shot.exe" -File -Recurse)
if ($exe.Count -ne 1) { throw "Unexpected portable executable inventory." }
Get-AuthenticodeSignature -LiteralPath $setup[0].FullName, $exe[0].FullName |
    Select-Object Path, Status, SignerCertificate, TimeStamperCertificate
.\scripts\smoke-installer.ps1 -InstallerPath $setup[0].FullName
```

The installer smoke test runs and cleans an isolated installation. In addition, on a disposable Windows account or VM, install the verified installer into an isolated directory, read the installed flash-shot.exe signature before uninstalling, and record the result. In approved unsigned mode all three EXEs must be NotSigned; retain the publisher-trust warning. For signed mode, require Valid, expected certificate identity/thumbprint and timestamp for all three EXEs; pass -RequireSignature to verify-github-release.ps1 and smoke-installer.ps1. SHA-256 is not a signature. Unexpected or unverifiable status blocks publication. Do not use signing secrets in ordinary unsigned runs.

No container image is distributed by Flash Shot; record N/A. If the approved release scope later includes a container, follow the Release policy for digest-bound smoke tests, SBOM, provenance and Cosign verification.

### Publish and verify again

Only after all policy checks pass and the release is approved, publish the same verified draft, explicitly make it the latest stable release, and repeat the download verification:

```powershell
gh release edit $tag --repo bruceblink/flash-shot --draft=false --latest
if ($LASTEXITCODE -ne 0) { throw "Release publication failed." }
.\scripts\verify-github-release.ps1 -Tag $tag
gh release view $tag --repo bruceblink/flash-shot --json tagName,isDraft,isPrerelease,url,assets,publishedAt
git ls-remote origin "refs/tags/$tag" "refs/tags/$tag^{}"
```

For signed releases, repeat with -RequireSignature. Confirm the release is public and not prerelease, the peeled tag commit has not changed, and the actual downloaded asset SHA-256 values and signature results match the pre-publication record. Retain the evidence required by the Release policy.

Publishing changes only the GitHub Release state. It must not move the existing tag or regenerate assets
from a different commit.

Failed verification never authorizes moving a tag or replacing public assets.

## Q1b 工具链与发布交接（构建及脚本验收通过，未实际发布）

Rust 1.100.1 由 rust-toolchain.toml 固定。Windows CI 与 Release 均使用 windows-2025、x86_64-pc-windows-msvc、锁定依赖与同一质量脚本；本地 MSVC 初始化使用 scripts/windows-build-environment.ps1，并在同一 PowerShell 进程中执行 Cargo。Release 构建只读，独立 Draft 作业接收按源码、Tag、CI 与 SHA-256 密封的 handoff，重新核验后仅创建新 Draft 并读回实际资产，不自动公开、不覆盖已有 Release。正式 Tag 仍须先执行 Tag 前门禁。本轮没有实际创建 Tag 或 Release。
