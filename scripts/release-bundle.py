#!/usr/bin/env python3
"""Seal and verify the exact release handoff; never create a tag or Release."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

TAG = re.compile(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
SHA = re.compile(r"[0-9a-f]{40}")
DIGEST = re.compile(r"[0-9a-f]{64}")
HANDOFF = "release-handoff.json"
NOTES = "RELEASE_NOTES.md"
MANIFEST = "release-manifest.json"


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def hash_file(path: Path) -> str:
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def identity(value: dict) -> dict:
    require(isinstance(value, dict), "Invalid release identity.")
    tag = value.get("tag", "")
    require(isinstance(tag, str) and TAG.fullmatch(tag) is not None, "Invalid release tag.")
    for field in ("tag_sha", "sha", "tree"):
        require(isinstance(value.get(field), str) and SHA.fullmatch(value[field]) is not None,
                f"Invalid {field}.")
    run_id = value.get("ci_run_id")
    require(type(run_id) is int and run_id > 0, "Invalid CI run identity.")
    require(value.get("ci_url") == f"https://github.com/bruceblink/flash-shot/actions/runs/{run_id}",
            "Invalid CI URL.")
    return {key: value[key] for key in ("tag", "tag_sha", "sha", "tree", "ci_run_id", "ci_url")}


def asset_names(tag: str) -> list[str]:
    require(TAG.fullmatch(tag) is not None, "Invalid release tag.")
    return [f"FlashShot-{tag[1:]}-windows-x86_64.zip",
            f"FlashShot-{tag[1:]}-windows-setup.exe"]


def inventory(directory: Path, names: set[str]) -> None:
    entries = list(directory.iterdir())
    require({p.name for p in entries} == names, "Unexpected or missing bundle file.")
    require(all(p.is_file() and not p.is_symlink() for p in entries),
            "Bundle must contain regular files only.")


def verified_assets(directory: Path, tag: str, extras: set[str]) -> dict:
    binaries = asset_names(tag)
    expected = {MANIFEST, *binaries, *(name + ".sha256" for name in binaries)}
    inventory(directory, expected | extras)
    manifest = json.loads((directory / MANIFEST).read_text(encoding="utf-8-sig"))
    require(manifest.get("schema_version") == 1 and manifest.get("product") == "Flash Shot"
            and manifest.get("version") == tag[1:] and manifest.get("platform") == "windows",
            "Manifest identity differs from the release.")
    records = manifest.get("assets")
    require(isinstance(records, list) and len(records) == 2, "Expected two manifest assets.")
    require({r.get("name") for r in records} == set(binaries), "Unexpected manifest asset names.")
    for record in records:
        name = record["name"]
        path = directory / name
        digest = record.get("sha256", "")
        require(isinstance(digest, str) and DIGEST.fullmatch(digest) is not None, "Invalid asset digest.")
        require(type(record.get("size_bytes")) is int and record["size_bytes"] > 0
                and path.stat().st_size == record["size_bytes"], f"Size mismatch: {name}.")
        require(hash_file(path) == digest, f"Manifest hash mismatch: {name}.")
        checksum = (directory / (name + ".sha256")).read_text(encoding="ascii").strip()
        require(checksum == f"{digest}  {name}", f"Checksum mismatch: {name}.")
    return {name: {"sha256": hash_file(directory / name), "size_bytes": (directory / name).stat().st_size}
            for name in sorted(expected)}


def seal(directory: Path, evidence: dict) -> dict:
    evidence = identity(evidence)
    records = verified_assets(directory, evidence["tag"], {NOTES})
    notes = directory / NOTES
    require(bool(notes.read_text(encoding="utf-8-sig").strip()), "Release notes are empty.")
    records[NOTES] = {"sha256": hash_file(notes), "size_bytes": notes.stat().st_size}
    document = {"schema_version": 1, "identity": evidence, "files": records}
    with (directory / HANDOFF).open("x", encoding="utf-8", newline="\n") as f:
        json.dump(document, f, sort_keys=True, indent=2)
        f.write("\n")
    return document


def verify(directory: Path, evidence: dict, digest: str) -> dict:
    evidence = identity(evidence)
    require(isinstance(digest, str) and DIGEST.fullmatch(digest) is not None, "Invalid handoff digest.")
    assets = verified_assets(directory, evidence["tag"], {NOTES, HANDOFF})
    require(hash_file(directory / HANDOFF) == digest, "Handoff digest mismatch.")
    document = json.loads((directory / HANDOFF).read_text(encoding="utf-8"))
    require(document.get("schema_version") == 1 and document.get("identity") == evidence,
            "Handoff identity mismatch.")
    notes = directory / NOTES
    require(bool(notes.read_text(encoding="utf-8-sig").strip()), "Release notes are empty.")
    assets[NOTES] = {"sha256": hash_file(notes), "size_bytes": notes.stat().st_size}
    require(document.get("files") == assets, "Handoff file hashes or sizes differ.")
    return document


def verify_readback(directory: Path, evidence: dict, bundle: Path, digest: str) -> None:
    document = verify(bundle, evidence, digest)
    files = verified_assets(directory, document["identity"]["tag"], set())
    require(files == {k: v for k, v in document["files"].items() if k != NOTES},
            "Uploaded draft bytes differ from the verified bundle.")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("seal", "verify", "readback"))
    parser.add_argument("--directory", type=Path, required=True)
    parser.add_argument("--identity", type=Path, required=True)
    parser.add_argument("--digest")
    parser.add_argument("--bundle", type=Path)
    args = parser.parse_args()
    try:
        evidence = json.loads(args.identity.read_text(encoding="utf-8-sig"))
        if args.mode == "seal":
            seal(args.directory, evidence)
            print(hash_file(args.directory / HANDOFF))
        elif args.mode == "verify":
            verify(args.directory, evidence, args.digest)
            print("Release handoff verified.")
        else:
            require(args.bundle is not None, "Readback requires the sealed bundle.")
            verify_readback(args.directory, evidence, args.bundle, args.digest)
            print("Draft asset readback matches the verified bundle.")
    except (ValueError, OSError, TypeError, KeyError, AttributeError) as error:
        print(f"BLOCKED: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
