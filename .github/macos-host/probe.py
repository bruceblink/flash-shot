"""CP1b host preflight. No application launch, desktop access or permission prompt."""

import json
import pathlib
import re
import subprocess
import tempfile
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
TARGET = "aarch64-apple-darwin"


def command(*args):
    return subprocess.run(args, cwd=ROOT, check=True, text=True,
                          capture_output=True, timeout=60).stdout.strip()


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def collect(run, expected_rust):
    require(run("uname", "-s") == "Darwin", "a native macOS host is required")
    require(run("uname", "-m") == "arm64", "native arm64 process required (no Intel/Rosetta)")
    require(run("sysctl", "-n", "hw.optional.arm64") == "1", "Apple Silicon capability required")
    rust = run("rustc", "-vV")
    fields = dict(line.split(": ", 1) for line in rust.splitlines() if ": " in line)
    require(fields.get("host") == TARGET, "Rust compiler must run natively on Apple Silicon")
    require(fields.get("release") == expected_rust, "Rust toolchain does not match rust-toolchain.toml")
    os_version = run("sw_vers", "-productVersion")
    sdk = run("xcrun", "--sdk", "macosx", "--show-sdk-version")
    require(re.fullmatch(r"\d+(?:\.\d+){1,2}", os_version), "invalid macOS version")
    require(re.fullmatch(r"\d+(?:\.\d+){1,2}", sdk), "invalid macOS SDK version")
    model = run("sysctl", "-n", "hw.model")
    xcode = run("xcodebuild", "-version")
    cargo = run("cargo", "--version")
    require(model and xcode.startswith("Xcode ") and cargo.startswith("cargo "),
            "host model, Xcode and Cargo must be available")
    return {
        "architecture": "arm64", "rust_host": TARGET,
        "os_version": os_version, "sdk_version": sdk,
        "hardware_model": model, "xcode": xcode,
        "rust_release": expected_rust, "cargo": cargo,
        "commit": run("git", "rev-parse", "HEAD"),
        "tree": run("git", "rev-parse", "HEAD^{tree}"),
    }


def native_smoke(run, directory):
    source = pathlib.Path(directory) / "host_probe.rs"
    binary = pathlib.Path(directory) / "host_probe"
    source.write_text('fn main() { println!("{}-{}", std::env::consts::ARCH, std::env::consts::OS); }\n',
                      encoding="utf-8")
    run("rustc", "--target", TARGET, str(source), "-o", str(binary))
    require(run(str(binary)) == "aarch64-macos", "native Rust executable did not run on arm64 macOS")


def main():
    pinned = tomllib.loads((ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]
    report = collect(command, pinned)
    with tempfile.TemporaryDirectory(prefix="flash-shot-macos-host-") as directory:
        native_smoke(command, directory)
    report.update(native_rust_smoke="passed", desktop_access=False,
                  app_window_verified=False, minimum_os_verified=False)
    print(json.dumps(report, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
