#!/usr/bin/env python3
"""Read-only pre-tag and tagged-source release gates (Python 3.11+, Git, gh)."""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

REPOSITORY = "bruceblink/flash-shot"
ROOT = Path(__file__).resolve().parents[1]
TAG = re.compile(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
SHA = re.compile(r"[0-9a-f]{40}")
FIELDS = "databaseId,headSha,headBranch,event,status,conclusion,url"
ORIGINS = {
    f"https://github.com/{REPOSITORY}",
    f"git@github.com:{REPOSITORY}",
    f"ssh://git@github.com/{REPOSITORY}",
}


class GateError(RuntimeError):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise GateError(message)


def run(root: Path, *args: str) -> str:
    result = subprocess.run(
        args, cwd=root, capture_output=True, text=True,
        encoding="utf-8", errors="replace", timeout=60, check=False,
    )
    require(result.returncode == 0, f"{args[0]} {args[1]} failed (exit {result.returncode})")
    return result.stdout.strip()


def version_tuple(tag: str) -> tuple[int, int, int]:
    match = TAG.fullmatch(tag)
    if match is None:
        raise GateError("Use a stable tag vMAJOR.MINOR.PATCH without leading zeroes.")
    return tuple(map(int, match.groups()))


def verify_origin(url: str) -> None:
    require(url.removesuffix(".git") in ORIGINS, "origin must identify bruceblink/flash-shot.")


def refs(output: str) -> dict[str, str]:
    result = {}
    for line in output.splitlines():
        parts = line.split()
        require(len(parts) == 2 and SHA.fullmatch(parts[0]) is not None,
                "Malformed git remote reference response.")
        sha, ref = parts
        require(ref not in result, "Duplicate remote reference.")
        result[ref] = sha
    return result


def verify_versions(root: Path, tag: str) -> None:
    version_tuple(tag)
    version = tag[1:]
    workspace = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]
    require(workspace["package"]["version"] == version, "Tag differs from workspace version.")
    lock = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
    packages = [p for p in lock["package"] if "source" not in p]
    for member in workspace["members"]:
        manifest = tomllib.loads((root / member / "Cargo.toml").read_text(encoding="utf-8"))
        package = manifest["package"]
        declared = package["version"]
        actual = workspace["package"]["version"] if declared == {"workspace": True} else declared
        require(actual == version, f"{package['name']} version differs from {version}.")
        matches = [p["version"] for p in packages if p["name"] == package["name"]]
        require(matches == [version], f"Cargo.lock does not uniquely match {package['name']} {version}.")
    changelog = (root / "CHANGELOG.md").read_text(encoding="utf-8")
    headings = re.findall(r"(?m)^## \[" + re.escape(version) + r"\] - \d{4}-\d{2}-\d{2}$", changelog)
    require(len(headings) == 1, "CHANGELOG must contain exactly one dated target-version heading.")


def verify_ci(runs: object, sha: str) -> dict:
    require(isinstance(runs, list) and len(runs) == 1,
            "No unique latest main push CI for the exact preparation commit.")
    info = runs[0]
    require(isinstance(info, dict), "Invalid CI response.")
    require(info.get("headSha") == sha and info.get("headBranch") == "main"
            and info.get("event") == "push", "CI does not identify the exact main push commit.")
    require(info.get("status") == "completed" and info.get("conclusion") == "success",
            "Latest matching main push CI has not completed successfully.")
    run_id = info.get("databaseId")
    require(type(run_id) is int and run_id > 0, "Missing CI run identity.")
    require(info.get("url") == f"https://github.com/{REPOSITORY}/actions/runs/{run_id}",
            "Unexpected CI URL.")
    return info


def verify_jobs(info: dict, sha: str, run_id: int) -> None:
    checked = verify_ci([info], sha)
    require(checked["databaseId"] == run_id, "CI run identity changed.")
    jobs = checked.get("jobs")
    require(isinstance(jobs, list), "Missing CI job evidence.")
    rust = [job for job in jobs if isinstance(job, dict) and job.get("name") == "rust"]
    require(len(rust) == 1 and rust[0].get("status") == "completed"
            and rust[0].get("conclusion") == "success", "Required Windows CI job did not pass.")
    steps = rust[0].get("steps")
    require(isinstance(steps, list), "Missing required CI step evidence.")
    required = {
        "Install pinned Rust toolchain",
        "Run python scripts/test-verify-release-ready.py",
        "Run python scripts/test-release-bundle.py",
        "Validate native Windows MSVC and export regressions",
        "Upload native validation evidence",
        "Run .\\scripts\\package-installer.ps1 -ValidateOnly",
        "Run .\\scripts\\test-fetch-inno-language.ps1",
        "Run .\\scripts\\test-package-installer.ps1",
        "Run .\\scripts\\test-portable-package.ps1",
        "Run .\\scripts\\test-release-manifest.ps1",
        "Run .\\scripts\\test-release-tag.ps1",
        "Run .\\scripts\\test-verify-release-assets.ps1",
        "Run .\\scripts\\test-verify-github-release.ps1",
        "Run python .github/scripts/test_generate_release_notes.py",
    }
    for name in sorted(required):
        matching = [step for step in steps if isinstance(step, dict) and step.get("name") == name]
        require(len(matching) == 1 and matching[0].get("status") == "completed"
                and matching[0].get("conclusion") == "success",
                f"Required CI step did not pass: {name}")


def verify_main_ci(root: Path, sha: str) -> dict:
    latest = json.loads(run(
        root, "gh", "run", "list", "--repo", REPOSITORY, "--workflow", "ci.yml",
        "--branch", "main", "--commit", sha, "--event", "push", "--limit", "1", "--json", FIELDS,
    ))
    ci = verify_ci(latest, sha)
    detail = json.loads(run(
        root, "gh", "run", "view", str(ci["databaseId"]), "--repo", REPOSITORY,
        "--json", FIELDS + ",jobs",
    ))
    verify_jobs(detail, sha, ci["databaseId"])
    return ci


def api_object(root: Path, endpoint: str) -> dict:
    value = json.loads(run(root, "gh", "api", "--hostname", "github.com", endpoint))
    require(isinstance(value, dict), "Invalid GitHub reference response.")
    return value


def tagged_identity(root: Path, tag: str) -> tuple[str, str]:
    """Resolve an annotated tag using authenticated read-only API calls."""
    version_tuple(tag)
    ref = f"refs/tags/{tag}"
    remote = api_object(root, f"repos/{REPOSITORY}/git/ref/tags/{tag}")
    obj = remote.get("object", {})
    require(remote.get("ref") == ref and obj.get("type") == "tag",
            "Remote release tag must be an annotated tag.")
    tag_sha = obj.get("sha", "")
    require(isinstance(tag_sha, str) and SHA.fullmatch(tag_sha) is not None, "Invalid tag object SHA.")
    annotation = api_object(root, f"repos/{REPOSITORY}/git/tags/{tag_sha}")
    target = annotation.get("object", {})
    sha = target.get("sha", "")
    require(annotation.get("sha") == tag_sha and annotation.get("tag") == tag
            and target.get("type") == "commit" and isinstance(sha, str)
            and SHA.fullmatch(sha) is not None, "Tag does not directly identify a commit.")
    require(run(root, "git", "rev-parse", ref) == tag_sha
            and run(root, "git", "rev-parse", ref + "^{commit}") == sha,
            "Local and remote release tags differ.")
    return tag_sha, sha


def verify_tagged(root: Path, tag: str) -> dict:
    """Before packaging or draft creation, recheck the existing exact tag/CI.

    This gate cannot prove when a tag was pushed. The operator must still run
    the pre-tag gate before creating it; no tag or release is created here.
    """
    version_tuple(tag)
    verify_origin(run(root, "git", "remote", "get-url", "origin"))
    require(not run(root, "git", "status", "--porcelain=v1", "--untracked-files=all"),
            "Worktree is not clean.")
    tag_sha, sha = tagged_identity(root, tag)
    require(run(root, "git", "rev-parse", "HEAD") == sha, "Checkout does not equal the tagged commit.")
    tree = run(root, "git", "rev-parse", "HEAD^{tree}")
    require(SHA.fullmatch(tree) is not None, "Invalid Git tree identity.")
    main = api_object(root, f"repos/{REPOSITORY}/git/ref/heads/main")
    obj = main.get("object", {})
    main_sha = obj.get("sha", "")
    require(main.get("ref") == "refs/heads/main" and obj.get("type") == "commit"
            and isinstance(main_sha, str) and SHA.fullmatch(main_sha) is not None,
            "Invalid remote main identity.")
    # Full checkout is required. An unavailable main object or non-ancestor
    # candidate fails; never fetch/execute a different source automatically.
    run(root, "git", "merge-base", "--is-ancestor", sha, main_sha)
    verify_versions(root, tag)
    ci = verify_main_ci(root, sha)
    require(tagged_identity(root, tag) == (tag_sha, sha)
            and run(root, "git", "rev-parse", "HEAD") == sha
            and not run(root, "git", "status", "--porcelain=v1", "--untracked-files=all"),
            "Release tag or checkout changed during verification.")
    return {"tag": tag, "tag_sha": tag_sha, "sha": sha, "tree": tree,
            "ci_run_id": ci["databaseId"], "ci_url": ci["url"]}


def verify(root: Path, tag: str) -> dict:
    requested = version_tuple(tag)
    require(run(root, "git", "branch", "--show-current") == "main", "Check out local main.")
    require(not run(root, "git", "status", "--porcelain=v1", "--untracked-files=all"),
            "Worktree is not clean.")
    verify_origin(run(root, "git", "remote", "get-url", "origin"))
    verify_origin(run(root, "git", "remote", "get-url", "--push", "origin"))
    sha = run(root, "git", "rev-parse", "HEAD")
    tree = run(root, "git", "rev-parse", "HEAD^{tree}")
    require(SHA.fullmatch(sha) is not None and SHA.fullmatch(tree) is not None, "Invalid Git identity.")
    remote = refs(run(root, "git", "ls-remote", "--heads", "origin", "refs/heads/main"))
    require(remote == {"refs/heads/main": sha}, "HEAD is not the exact remote main tip.")
    verify_versions(root, tag)
    require(not run(root, "git", "tag", "--list", tag), "Target tag already exists locally.")
    remote_tags = refs(run(root, "git", "ls-remote", "--tags", "--refs", "origin"))
    require(f"refs/tags/{tag}" not in remote_tags, "Target tag already exists remotely.")
    stable = [
        version_tuple(ref.removeprefix("refs/tags/")) for ref in remote_tags
        if ref.startswith("refs/tags/") and TAG.fullmatch(ref.removeprefix("refs/tags/"))
    ]
    require(all(requested > old for old in stable), "Version must exceed every existing stable tag.")
    ci = verify_main_ci(root, sha)
    # Recheck after the API query. This is not a distributed release lock;
    # repeat the gate immediately before creating the approved tag.
    require(run(root, "git", "rev-parse", "HEAD") == sha
            and not run(root, "git", "status", "--porcelain=v1", "--untracked-files=all"),
            "Worktree or HEAD changed during verification.")
    require(refs(run(root, "git", "ls-remote", "--heads", "origin", "refs/heads/main"))
            == {"refs/heads/main": sha}, "Remote main changed during verification.")
    require(not run(root, "git", "tag", "--list", tag)
            and not run(root, "git", "ls-remote", "--tags", "--refs", "origin", f"refs/tags/{tag}"),
            "Target tag appeared during verification.")
    return {"tag": tag, "sha": sha, "tree": tree, "ci_run_id": ci["databaseId"], "ci_url": ci["url"]}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--tagged", action="store_true", help="verify an existing annotated release tag")
    parser.add_argument("--output", type=Path, help="write the evidence JSON to a new file")
    args = parser.parse_args()
    try:
        evidence = (verify_tagged if args.tagged else verify)(ROOT, args.tag)
        if args.output is not None:
            with args.output.open("x", encoding="utf-8", newline="\n") as f:
                json.dump(evidence, f, indent=2)
                f.write("\n")
    except (GateError, OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        print(f"BLOCKED: {error}", file=sys.stderr)
        return 1
    print(json.dumps(evidence, indent=2))
    print("Tagged source gate passed." if args.tagged else
          "Pre-tag technical gate passed. Verify release scope and signing approval before tagging.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
