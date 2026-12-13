#!/usr/bin/env python3
"""Deterministic pre-tag gate tests; no remote writes or tag creation."""
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("gate", Path(__file__).with_name("verify-release-ready.py"))
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)
HEAD, TREE, TAG = "a" * 40, "b" * 40, "v0.2.2"


class ReadyTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        (self.root / "app").mkdir()
        (self.root / "Cargo.toml").write_text(
            '[workspace]\nmembers = ["app"]\n[workspace.package]\nversion = "0.2.2"\n', encoding="utf-8")
        (self.root / "app/Cargo.toml").write_text(
            '[package]\nname = "flash-shot"\nversion.workspace = true\n', encoding="utf-8")
        (self.root / "Cargo.lock").write_text(
            '[[package]]\nname = "flash-shot"\nversion = "0.2.2"\n', encoding="utf-8")
        (self.root / "CHANGELOG.md").write_text(
            "## Unreleased\n\n## [0.2.2] - 2026-12-13\n", encoding="utf-8")
        self.ci = {
            "databaseId": 42, "headSha": HEAD, "headBranch": "main", "event": "push",
            "status": "completed", "conclusion": "success",
            "url": "https://github.com/bruceblink/flash-shot/actions/runs/42",
        }
        self.steps = [
            {"name": name, "status": "completed", "conclusion": "success"}
            for name in [
                "Install pinned Rust toolchain",
                "Run python scripts/test-verify-release-ready.py",
                "Run python scripts/test-release-bundle.py",
                "Validate native Windows MSVC and export regressions",
                "Upload native validation evidence",
                "Run .\\scripts\\test-fetch-inno-language.ps1",
                "Run .\\scripts\\test-package-installer.ps1",
                "Run .\\scripts\\test-portable-package.ps1",
                "Run .\\scripts\\test-release-manifest.ps1",
                "Run .\\scripts\\test-release-tag.ps1",
                "Run .\\scripts\\test-verify-release-assets.ps1",
                "Run .\\scripts\\test-verify-github-release.ps1",
                "Run python .github/scripts/test_generate_release_notes.py",
            ]
        ]
        self.jobs = [{"name": "rust", "status": "completed", "conclusion": "success", "steps": self.steps}]
        self.branch = "main"
        self.dirty = ""
        self.remote_head = HEAD
        self.remote_tags = "c" * 40 + "\trefs/tags/v0.2.1"
        self.local_tags = ""
        self.remote_race = False
        self.origin = "https://github.com/bruceblink/flash-shot.git"
        self.head_checks = 0

    def fake_run(self, root, *args):
        self.assertEqual(root, self.root)
        if args == ("git", "branch", "--show-current"):
            return self.branch
        if args[:3] == ("git", "status", "--porcelain=v1"):
            return self.dirty
        if args[:3] == ("git", "remote", "get-url"):
            return self.origin
        if args == ("git", "rev-parse", "HEAD"):
            return HEAD
        if args == ("git", "rev-parse", "HEAD^{tree}"):
            return TREE
        if args[:3] == ("git", "ls-remote", "--heads"):
            self.head_checks += 1
            sha = "d" * 40 if self.remote_race and self.head_checks > 1 else self.remote_head
            return sha + "\trefs/heads/main"
        if args[:3] == ("git", "tag", "--list"):
            return self.local_tags
        if args[:4] == ("git", "ls-remote", "--tags", "--refs"):
            return self.remote_tags if len(args) == 5 else ""
        if args[:3] == ("gh", "run", "list"):
            self.assertIn("ci.yml", args)
            self.assertIn(HEAD, args)
            self.assertIn("push", args)
            return json.dumps([self.ci] if self.ci is not None else [])
        if args[:3] == ("gh", "run", "view"):
            self.assertEqual(args[3], str(self.ci["databaseId"]))
            return json.dumps({**self.ci, "jobs": self.jobs})
        self.fail(f"unexpected command {args}")

    def verify(self):
        with patch.object(gate, "run", side_effect=self.fake_run):
            return gate.verify(self.root, TAG)

    def test_success_exact_commit(self):
        self.assertEqual(self.verify()["sha"], HEAD)
        self.assertEqual(self.verify()["tree"], TREE)

    def test_git_blockers(self):
        for field, value in [
            ("branch", "feature"), ("dirty", "?? untracked"), ("remote_head", "d" * 40),
            ("local_tags", TAG), ("origin", "https://github.com/other/flash-shot"),
            ("remote_tags", HEAD + "\trefs/tags/" + TAG),
            ("remote_tags", HEAD + "\trefs/tags/v0.3.0"),
            ("remote_race", True),
        ]:
            with self.subTest(field=field, value=value):
                old = getattr(self, field)
                setattr(self, field, value)
                self.head_checks = 0
                with self.assertRaises(gate.GateError):
                    self.verify()
                setattr(self, field, old)

    def test_missing_ci(self):
        self.ci = None
        with self.assertRaises(gate.GateError):
            self.verify()

    def test_wrong_ci_identity_or_state(self):
        for field, value in [
            ("headSha", "d" * 40), ("headBranch", "feature"), ("event", "pull_request"),
            ("status", "in_progress"), ("conclusion", "failure"), ("conclusion", "cancelled"),
            ("conclusion", "skipped"), ("url", "https://example.org"),
        ]:
            with self.subTest(field=field, value=value):
                old = self.ci[field]
                self.ci[field] = value
                with self.assertRaises(gate.GateError):
                    self.verify()
                self.ci[field] = old

    def test_skipped_or_missing_required_ci_step(self):
        self.steps[0]["conclusion"] = "skipped"
        with self.assertRaises(gate.GateError):
            self.verify()
        self.steps.pop(0)
        with self.assertRaises(gate.GateError):
            self.verify()

    def test_installer_fixture_step_cannot_be_replaced_by_preflight(self):
        # The consolidated installer fixture includes unsigned ValidateOnly
        # and additional negative cases. A standalone preflight is not a substitute.
        for step in self.steps:
            if step["name"] == "Run .\\scripts\\test-package-installer.ps1":
                step["name"] = "Run .\\scripts\\package-installer.ps1 -ValidateOnly"
                break
        else:
            self.fail("Missing installer fixture in the required steps.")
        with self.assertRaisesRegex(gate.GateError, "Required CI step did not pass"):
            self.verify()

    def test_missing_or_failed_job(self):
        self.jobs[0]["conclusion"] = "failure"
        with self.assertRaises(gate.GateError):
            self.verify()
        self.jobs.clear()
        with self.assertRaises(gate.GateError):
            self.verify()

    def test_lock_mismatch(self):
        (self.root / "Cargo.lock").write_text(
            '[[package]]\nname="flash-shot"\nversion="0.2.1"\n', encoding="utf-8")
        with self.assertRaises(gate.GateError):
            self.verify()

    def test_changelog_missing_target(self):
        (self.root / "CHANGELOG.md").write_text("## Unreleased\n", encoding="utf-8")
        with self.assertRaises(gate.GateError):
            self.verify()

    def test_existing_tagged_source(self):
        tag_sha = "e" * 40
        with patch.object(gate, "tagged_identity", return_value=(tag_sha, HEAD)), \
             patch.object(gate, "api_object", return_value={
                 "ref": "refs/heads/main", "object": {"type": "commit", "sha": HEAD}
             }), patch.object(gate, "verify_main_ci", return_value=self.ci):
            def command(root, *args):
                if args == ("git", "merge-base", "--is-ancestor", HEAD, HEAD):
                    return ""
                return self.fake_run(root, *args)
            with patch.object(gate, "run", side_effect=command):
                self.assertEqual(gate.verify_tagged(self.root, TAG)["tag_sha"], tag_sha)
            with patch.object(gate, "run", side_effect=lambda root,*args:
                "d"*40 if args == ("git", "rev-parse", "HEAD") else command(root,*args)):
                with self.assertRaises(gate.GateError):
                    gate.verify_tagged(self.root, TAG)
            with patch.object(gate, "run", side_effect=lambda root,*args:
                (_ for _ in ()).throw(gate.GateError("not on main"))
                if args[:3] == ("git", "merge-base", "--is-ancestor") else command(root,*args)):
                with self.assertRaises(gate.GateError):
                    gate.verify_tagged(self.root, TAG)

    def test_tag_identity_rejects_lightweight_and_moved_tags(self):
        tag_sha = "e" * 40
        remote = {"ref": "refs/tags/" + TAG, "object": {"type": "tag", "sha": tag_sha}}
        annotation = {"sha": tag_sha, "tag": TAG, "object": {"type": "commit", "sha": HEAD}}
        with patch.object(gate, "api_object", side_effect=[remote, annotation]), \
             patch.object(gate, "run", side_effect=[tag_sha, HEAD]):
            self.assertEqual(gate.tagged_identity(self.root, TAG), (tag_sha, HEAD))
        with patch.object(gate, "api_object", side_effect=[remote, annotation]), \
             patch.object(gate, "run", return_value="f"*40):
            with self.assertRaises(gate.GateError):
                gate.tagged_identity(self.root, TAG)
        remote["object"]["type"] = "commit"
        with patch.object(gate, "api_object", return_value=remote):
            with self.assertRaises(gate.GateError):
                gate.tagged_identity(self.root, TAG)

    def test_tag_format(self):
        for tag in ["v0.02.2", "0.2.2", "v0.2.2-rc1", "v0.2.2;echo", "v0.2.2\n"]:
            with self.subTest(tag=tag), self.assertRaises(gate.GateError):
                gate.version_tuple(tag)


if __name__ == "__main__":
    unittest.main(verbosity=2)
