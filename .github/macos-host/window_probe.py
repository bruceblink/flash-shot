"""Build and optionally exercise the existing isolated GPUI Kit compatibility window."""

import argparse
import hashlib
import json
import os
import pathlib
import select
import signal
import subprocess
import sys
import tempfile
import tomllib

from build_probe import build
from macho_metadata import inspect_macho
from probe import ROOT, TARGET, collect, command, require

PACKAGE = "flash-shot-gpui-kit-spike"
OBSERVATION_TIMEOUT = 120
EXIT_TIMEOUT = 20


def build_window_probe(run, compile_binary, directory):
    target_dir = pathlib.Path(directory).resolve()
    binary = target_dir / TARGET / "debug" / PACKAGE
    require(not binary.exists(), "window probe executable already exists")
    compile_binary("cargo", "build", "--locked", "--package", PACKAGE, "--bin",
                   PACKAGE, "--target", TARGET, "--target-dir", str(target_dir))
    require(binary.is_file(), "window probe executable is missing")
    require(run("lipo", "-archs", str(binary)) == "arm64",
            "window probe must be exclusively arm64")
    with binary.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return binary, {"window_probe_build": "passed", "binary_architecture": "arm64",
                    "binary_sha256": digest, "binary_size_bytes": binary.stat().st_size,
                    "macho_metadata": inspect_macho(binary)}


def observe(prompt):
    print(f"{prompt}\nType yes only after observing every requested result: ", file=sys.stderr,
          end="", flush=True)
    ready, _, _ = select.select([sys.stdin], [], [], OBSERVATION_TIMEOUT)
    require(ready, "operator observation timed out")
    require(sys.stdin.readline().strip() == "yes", "operator did not confirm the observation")


def launch(binary, directory):
    return subprocess.Popen([str(binary)], cwd=directory, stdin=subprocess.DEVNULL,
                            stdout=sys.stderr, start_new_session=True)


def terminate(process):
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    process.wait()


def exercise_cycle(binary, directory, start, confirm, cleanup):
    process = start(binary, directory)
    try:
        require(process.poll() is None, "window probe exited before observation")
        confirm("Observe the actual GPUI Kit window, action counter 0, then click the "
                "primary action and verify counter 1; open its popover and verify the content.")
        require(process.poll() is None, "window probe exited before interaction confirmation")
        confirm("Click Close probe window and verify the window disappears. The probe "
                "process must remain running.")
        require(process.poll() is None, "window probe exited when its window closed")
        confirm("Use the GPUI Probe menu, Reopen probe. Verify the window returns with "
                "counter 0, then click the primary action and verify counter 1.")
        require(process.poll() is None, "window probe exited before reopen confirmation")
        confirm("Use GPUI Probe > Quit probe and verify the window disappears.")
        require(process.wait(timeout=EXIT_TIMEOUT) == 0, "window probe exited unsuccessfully")
        return {"visible_input_popover_operator_confirmed": True,
                "close_operator_confirmed": True, "same_process_reopen_operator_confirmed": True,
                "process_exit_code": 0}
    except BaseException:
        cleanup(process)
        raise


def exercise_relaunch(binary, directory, start, confirm, cleanup):
    return [exercise_cycle(binary, directory, start, confirm, cleanup) for _ in range(2)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--allow-desktop-access", action="store_true",
                        help="explicitly run two operator-observed window sessions")
    args = parser.parse_args()
    if args.allow_desktop_access:
        require(sys.stdin.isatty(), "interactive mode requires an attached operator terminal")
    pinned = tomllib.loads((ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))["toolchain"]["channel"]
    report = collect(command, pinned)
    if args.allow_desktop_access:
        require(not report["hardware_model"].lower().startswith("virtualmac"),
                "interactive acceptance requires a physical Apple Silicon Mac, not VirtualMac")
    require(not command("git", "status", "--porcelain", "--untracked-files=no"),
            "tracked working tree must be clean")
    with tempfile.TemporaryDirectory(prefix="flash-shot-macos-window-") as directory:
        binary, build_report = build_window_probe(command, build, directory)
        report.update(build_report)
        report.update(desktop_access=args.allow_desktop_access,
                      evidence_kind="build_only", operator_cycles=[],
                      same_process_reopen_verified=False,
                      production_app_launched=False, app_window_verified=False,
                      minimum_os_verified=False)
        if args.allow_desktop_access:
            report["operator_cycles"] = exercise_relaunch(binary, directory, launch, observe, terminate)
            report["same_process_reopen_verified"] = all(
                cycle["same_process_reopen_operator_confirmed"] for cycle in report["operator_cycles"])
            report["evidence_kind"] = "operator_observed_probe_reopen"
    require(not command("git", "status", "--porcelain", "--untracked-files=no"),
            "build or probe modified tracked files")
    require(command("git", "rev-parse", "HEAD") == report["commit"],
            "HEAD changed during the probe")
    print(json.dumps(report, sort_keys=True, indent=2))


if __name__ == "__main__":
    main()
