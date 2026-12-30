#!/usr/bin/env python3
"""Build and verify a local Apple Silicon Flash Shot app and ZIP.

This helper does not launch the app or publish artifacts. Existing output
directories are preserved. A dirty source tree is identified in the bundle
and report and cannot be treated as a clean commit build.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / ".github/macos-host"))
import macho_metadata
import probe

TARGET = "aarch64-apple-darwin"
MINIMUM_OS = "14.0"
ICON_FILES = (
    ("icon_16x16.png", "icon-16.png"),
    ("icon_16x16@2x.png", "icon-32.png"),
    ("icon_32x32.png", "icon-32.png"),
    ("icon_32x32@2x.png", "icon-64.png"),
    ("icon_128x128.png", "icon-128.png"),
    ("icon_128x128@2x.png", "icon-256.png"),
    ("icon_256x256.png", "icon-256.png"),
    ("icon_256x256@2x.png", "icon-512.png"),
    ("icon_512x512.png", "icon-512.png"),
)


def command(*args, env=None):
    """Run a local command without a shell and return its standard output."""
    return subprocess.run(
        args, cwd=ROOT, env=env, check=True, text=True, stdout=subprocess.PIPE
    ).stdout.strip()


def bundle_info(version, commit, dirty=False):
    return {
        "CFBundleDisplayName": "Flash Shot",
        "CFBundleName": "Flash Shot",
        "CFBundleExecutable": "flash-shot",
        "CFBundleIconFile": "FlashShot.icns",
        "CFBundleIdentifier": "com.github.bruceblink.flash-shot",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSMinimumSystemVersion": MINIMUM_OS,
        "LSUIElement": True,
        "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication",
        "NSScreenCaptureUsageDescription": (
            "Flash Shot captures the screen or focused window only when you request a screenshot."
        ),
        "FlashShotSourceCommit": commit,
        "FlashShotSourceDirty": dirty,
    }


def cargo_build_options(root, sdk, environment):
    env = dict(environment, SDKROOT=sdk, MACOSX_DEPLOYMENT_TARGET=MINIMUM_OS)
    args = [
        "cargo", "build", "--locked", "--release", "-p", "flash-shot",
        "--bin", "flash-shot", "--target", TARGET, "--target-dir", str(root / "target"),
    ]
    return args, env


def allocate_output(dist, version, commit, dirty=False):
    """Reserve a new output directory without modifying an existing artifact."""
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", version):
        raise ValueError("invalid package version")
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("invalid source commit")
    dist.mkdir(parents=True, exist_ok=True)
    stem = f"FlashShot-{version}-macos-arm64-{commit[:7]}" + ("-dirty" if dirty else "")
    for suffix in range(10000):
        output = dist / (stem if suffix == 0 else f"{stem}-{suffix}")
        try:
            output.mkdir()
            return output
        except FileExistsError:
            continue
    raise RuntimeError("could not allocate a new output directory")


def validate_macho(metadata):
    if metadata["deployment"]["minimum_os"] != MINIMUM_OS + ".0":
        raise ValueError("unexpected macOS deployment target")
    if metadata["rpaths"]:
        raise ValueError("unexpected Mach-O rpath")
    for dependency in metadata["dynamic_dependencies"]:
        if not dependency["install_name"].startswith(("/usr/lib/", "/System/Library/")):
            raise ValueError("non-system Mach-O dependency")


def validate_sdk_path(sdk):
    if not sdk or not Path(sdk).is_absolute() or not Path(sdk).is_dir():
        raise ValueError("macOS SDK directory is unavailable")
    return sdk


def file_hash(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source_identity():
    return {
        "commit": command("git", "rev-parse", "HEAD"),
        "tree": command("git", "rev-parse", "HEAD^{tree}"),
        "dirty": bool(command("git", "status", "--porcelain")),
    }


def make_icon(destination, work):
    iconset = work / "FlashShot.iconset"
    iconset.mkdir()
    for name, source in ICON_FILES:
        shutil.copyfile(ROOT / "resources/icons" / source, iconset / name)
    command("iconutil", "-c", "icns", "-o", str(destination), str(iconset))


def make_bundle(output, work, binary, version, identity):
    app = output / "Flash Shot.app"
    contents = app / "Contents"
    executables, resources = contents / "MacOS", contents / "Resources"
    executables.mkdir(parents=True)
    resources.mkdir()
    shutil.copy2(binary, executables / "flash-shot")
    shutil.copy2(ROOT / "LICENSE", resources / "LICENSE")
    make_icon(resources / "FlashShot.icns", work)
    with (contents / "Info.plist").open("wb") as stream:
        plistlib.dump(bundle_info(version, identity["commit"], identity["dirty"]), stream)
    command("plutil", "-lint", str(contents / "Info.plist"))
    command("codesign", "--force", "--sign", "-", "--timestamp=none", str(app))
    return app


def verify_bundle(app):
    binary = app / "Contents/MacOS/flash-shot"
    command("codesign", "--verify", "--deep", "--strict", str(app))
    if command("lipo", "-archs", str(binary)) != "arm64":
        raise ValueError("bundle executable is not exclusively arm64")
    metadata = macho_metadata.inspect_macho(binary)
    validate_macho(metadata)
    return metadata


def bundle_hashes(app):
    return {
        str(path.relative_to(app)): file_hash(path)
        for path in sorted(app.rglob("*")) if path.is_file()
    }


def archive_bundle(app, output, work):
    archive = output / f"{output.name}.zip"
    command("ditto", "-c", "-k", "--norsrc", "--keepParent", str(app), str(archive))
    unpack = work / "unpacked"
    unpack.mkdir()
    command("ditto", "-x", "-k", str(archive), str(unpack))
    restored = unpack / app.name
    verify_bundle(restored)
    if bundle_hashes(app) != bundle_hashes(restored):
        raise ValueError("unpacked bundle differs from the signed bundle")
    return archive


def build_local():
    pinned = tomllib.loads((ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]
    host = probe.collect(probe.command, pinned)
    identity = source_identity()
    if (host["commit"], host["tree"]) != (identity["commit"], identity["tree"]):
        raise RuntimeError("source identity changed during host preflight")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
    sdk = validate_sdk_path(command("xcrun", "--sdk", "macosx", "--show-sdk-path"))
    args, env = cargo_build_options(ROOT, sdk, os.environ)
    subprocess.run(args, cwd=ROOT, env=env, check=True)
    if source_identity() != identity:
        raise RuntimeError("source identity changed during the build")
    binary = ROOT / "target" / TARGET / "release/flash-shot"
    validate_macho(macho_metadata.inspect_macho(binary))
    output = allocate_output(ROOT / "dist", version, identity["commit"], identity["dirty"])
    try:
        with tempfile.TemporaryDirectory(prefix=".flash-shot-", dir=ROOT / "dist") as temp:
            work = Path(temp)
            app = make_bundle(output, work, binary, version, identity)
            metadata = verify_bundle(app)
            archive = archive_bundle(app, output, work)
            checksums = {
                archive.name: file_hash(archive),
                f"{app.name}/Contents/MacOS/flash-shot": file_hash(app / "Contents/MacOS/flash-shot"),
            }
            (output / "SHA256SUMS").write_text(
                "".join(f"{digest}  {name}\n" for name, digest in checksums.items()), encoding="utf-8"
            )
            subprocess.run(
                ["shasum", "-a", "256", "-c", "SHA256SUMS"],
                cwd=output, check=True, stdout=subprocess.PIPE, text=True,
            )
            report = {
                "source": identity, "host": host, "version": version, "target": TARGET,
                "deployment_target": MINIMUM_OS, "sdk_path": sdk,
                "signing": "ad-hoc", "notarized": False, "app_launched": False,
                "macho": metadata, "sha256": checksums, "bundle_files": bundle_hashes(app),
            }
            (output / "local-build.json").write_text(
                json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8"
            )
    except BaseException:
        # Only the directory reserved by this invocation may be removed.
        shutil.rmtree(output)
        raise
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.parse_args()
    try:
        print(build_local())
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"Local macOS build failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
