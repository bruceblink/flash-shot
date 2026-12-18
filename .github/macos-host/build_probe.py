"""Build the production binary on Apple Silicon without launching the desktop app."""

import hashlib
import json
import os
import pathlib
import signal
import subprocess
import sys
import tempfile
import tomllib

from macho_metadata import inspect_macho
from probe import ROOT, TARGET, collect, command, require


def build(*args):
    with subprocess.Popen(args, cwd=ROOT, stdout=sys.stderr, start_new_session=True) as process:
        try:
            status = process.wait(timeout=1800)
        except (subprocess.TimeoutExpired, KeyboardInterrupt):
            # Cargo can start compiler and build-script children. Terminate the
            # owned process group before removing the temporary target directory.
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            process.wait()
            raise
        if status:
            raise subprocess.CalledProcessError(status, args)


def production_build(run, compile_binary, directory):
    target_dir = pathlib.Path(directory).resolve()
    binary = target_dir / TARGET / "debug" / "flash-shot"
    require(not binary.exists(), "build target must not contain a previous executable")
    compile_binary(
        "cargo", "build", "--locked", "--package", "flash-shot", "--bin",
        "flash-shot", "--target", TARGET, "--target-dir", str(target_dir),
    )
    require(binary.is_file(), "production build did not produce the expected binary")
    require(run("lipo", "-archs", str(binary)) == "arm64",
            "production executable must be exclusively arm64")
    with binary.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return {
        "production_build": "passed",
        "cargo_profile": "debug",
        "binary_architecture": "arm64",
        "binary_sha256": digest,
        "binary_size_bytes": binary.stat().st_size,
        "macho_metadata": inspect_macho(binary),
        "app_launched": False,
        "desktop_access": False,
        "app_window_verified": False,
        "minimum_os_verified": False,
    }


def main():
    pinned = tomllib.loads((ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]
    report = collect(command, pinned)
    require(not command("git", "status", "--porcelain", "--untracked-files=no"),
            "tracked working tree must be clean")
    with tempfile.TemporaryDirectory(prefix="flash-shot-macos-build-") as directory:
        report.update(production_build(command, build, directory))
    require(not command("git", "status", "--porcelain", "--untracked-files=no"),
            "build modified tracked files")
    require(command("git", "rev-parse", "HEAD") == report["commit"],
            "HEAD changed during the build")
    print(json.dumps(report, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
