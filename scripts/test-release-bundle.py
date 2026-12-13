#!/usr/bin/env python3
"""No GitHub writes: exercise release-handoff and readback rejection paths."""
import importlib.util
import json
import shutil
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("bundle", Path(__file__).with_name("release-bundle.py"))
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


class BundleTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.dist = self.root / "dist"
        self.dist.mkdir()
        self.evidence = {
            "tag": "v0.2.2", "tag_sha": "a"*40, "sha": "b"*40, "tree": "c"*40,
            "ci_run_id": 42, "ci_url": "https://github.com/bruceblink/flash-shot/actions/runs/42",
        }
        self.names = bundle.asset_names(self.evidence["tag"])
        records = []
        for name in self.names:
            path = self.dist / name
            path.write_bytes(name.encode())
            digest = bundle.hash_file(path)
            (self.dist / (name + ".sha256")).write_text(f"{digest}  {name}\n", encoding="ascii")
            records.append({"name": name, "sha256": digest, "size_bytes": path.stat().st_size})
        (self.dist / bundle.MANIFEST).write_text(json.dumps({
            "schema_version": 1, "product": "Flash Shot", "version": "0.2.2",
            "platform": "windows", "assets": records
        }), encoding="utf-8")
        (self.dist / bundle.NOTES).write_text("Release notes", encoding="utf-8")

    def seal(self):
        bundle.seal(self.dist, self.evidence)
        return bundle.hash_file(self.dist / bundle.HANDOFF)

    def test_exact_handoff_and_uploaded_readback(self):
        digest = self.seal()
        self.assertEqual(bundle.verify(self.dist, self.evidence, digest)["identity"], self.evidence)
        dest = self.root / "download"
        shutil.copytree(self.dist, dest, ignore=shutil.ignore_patterns(bundle.HANDOFF, bundle.NOTES))
        bundle.verify_readback(dest, self.evidence, self.dist, digest)
        (dest / self.names[0]).write_bytes(b"tampered")
        with self.assertRaises(ValueError):
            bundle.verify_readback(dest, self.evidence, self.dist, digest)

    def test_tampered_binary(self):
        digest = self.seal()
        (self.dist / self.names[0]).write_bytes(b"bad")
        with self.assertRaises(ValueError):
            bundle.verify(self.dist, self.evidence, digest)

    def test_wrong_source_or_tag_identity(self):
        digest = self.seal()
        for field, value in [("sha","d"*40),("tree","d"*40),("tag_sha","d"*40),("ci_run_id",43),("tag","v0.2.3")]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                bundle.verify(self.dist, {**self.evidence,field:value}, digest)

    def test_tampered_notes_and_handoff(self):
        digest = self.seal()
        (self.dist / bundle.NOTES).write_text("Changed", encoding="utf-8")
        with self.assertRaises(ValueError):
            bundle.verify(self.dist, self.evidence, digest)
        with self.assertRaises(ValueError):
            bundle.verify(self.dist, self.evidence, "0"*64)

    def test_unexpected_or_missing_files(self):
        (self.dist / "unexpected.exe").write_bytes(b"x")
        with self.assertRaises(ValueError):
            self.seal()
        (self.dist / "unexpected.exe").unlink()
        (self.dist / (self.names[0]+".sha256")).unlink()
        with self.assertRaises(ValueError):
            self.seal()

    def test_mismatched_checksum(self):
        (self.dist / (self.names[0]+".sha256")).write_text("0"*64+"  "+self.names[0], encoding="ascii")
        with self.assertRaises(ValueError):
            self.seal()

    def test_cannot_reseal_existing_bundle(self):
        self.seal()
        with self.assertRaises(ValueError):
            self.seal()


if __name__ == "__main__":
    unittest.main(verbosity=2)
