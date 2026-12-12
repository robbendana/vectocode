"""Offline pack installer tests. No local devices, installed packs or network."""
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import tarfile
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1] / "crates/vectocode-core/src/voice"
WORKER = runpy.run_path(str(ROOT / "pack_runner.py"))


def descriptor(name, content):
    return {"size": len(content), "sha256": hashlib.sha256(content).hexdigest(),
            "url": "https://github.com/k2-fsa/sherpa-onnx/releases/download/test/" + name}


class LocalSpeechPack(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(tmp.name)
        self.dest = Path("staging")
        self.dest.mkdir()
        content = io.BytesIO()
        model = {"tiny-encoder.int8.onnx": b"test encoder",
                 "tiny-decoder.int8.onnx": b"test decoder", "tiny-tokens.txt": b"test tokens"}
        model_tree = hashlib.sha256()
        with tarfile.open(fileobj=content, mode="w:bz2") as bundle:
            for filename, data in sorted(model.items()):
                entry = tarfile.TarInfo("example/" + filename)
                entry.size = len(data)
                model_tree.update(filename.encode() + b"\0" + hashlib.sha256(data).digest())
                bundle.addfile(entry, io.BytesIO(data))
            bundle.addfile(tarfile.TarInfo("example/../never-extracted"))
            bundle.addfile(tarfile.TarInfo("example/unused.py"))
        self.spec = descriptor("example.tar.bz2", content.getvalue())
        self.spec["modelDigest"] = model_tree.hexdigest()
        self.runtime = {"core.whl": descriptor("core.whl", b"fixture")}
        self.responses = {self.spec["url"]: content.getvalue(),
                          self.runtime["core.whl"]["url"]: b"fixture"}

    def install(self):
        with mock.patch("urllib.request.build_opener") as opener, \
                mock.patch("shutil.disk_usage") as usage:
            usage.return_value.free = 1024 ** 3
            opener.return_value.open.side_effect = lambda url, **kw: io.BytesIO(self.responses[url])
            WORKER["install"]("whisper", self.dest, self.runtime, self.spec)

    def test_installs_only_expected_files_and_offline_verify_detects_tampering(self):
        self.install()
        model = self.dest / "model"
        self.assertEqual(len(list(model.iterdir())), 3)
        self.assertFalse((self.dest / "never-extracted").exists())
        self.assertFalse(Path("model.bz2").exists())
        with mock.patch("urllib.request.build_opener", side_effect=AssertionError):
            WORKER["verify_model"](model, self.spec)
            WORKER["verify_file"](self.dest / "core.whl", self.runtime["core.whl"])
            (model / "tiny-tokens.txt").write_bytes(b"changed")
            with self.assertRaises(SystemExit) as err:
                WORKER["verify_model"](model, self.spec)
            self.assertEqual(err.exception.code, WORKER["CORRUPT"])

    def test_rejects_unverified_bytes_before_decompression(self):
        self.responses[self.spec["url"]] = b"X" * self.spec["size"]
        with self.assertRaises(SystemExit) as err:
            self.install()
        self.assertEqual(err.exception.code, WORKER["CORRUPT"])
        self.assertFalse((self.dest / "model").exists())

    def test_rejects_runtime_mismatch(self):
        self.responses[self.runtime["core.whl"]["url"]] = b"too many bytes"
        with self.assertRaises(SystemExit) as err:
            self.install()
        self.assertEqual(err.exception.code, WORKER["CORRUPT"])
        self.assertFalse((self.dest / "model").exists())

    def test_no_download_when_space_is_insufficient(self):
        with mock.patch("urllib.request.build_opener") as opener, \
                mock.patch("shutil.disk_usage") as usage, self.assertRaises(SystemExit) as err:
            usage.return_value.free = 1
            WORKER["install"]("whisper", self.dest, self.runtime, self.spec)
        self.assertEqual(err.exception.code, WORKER["DISK"])
        opener.return_value.open.assert_not_called()

    def test_only_pinned_official_sources_and_safe_archive_children(self):
        spec = json.loads((ROOT / "speech.lock.json").read_text())
        for target in spec["platforms"].values():
            for binary in target.values():
                self.assertTrue(binary["url"].startswith("https://files.pythonhosted.org/packages/"))
                self.assertRegex(binary["sha256"], "^[0-9a-f]{64}$")
                self.assertGreater(binary["size"], 0)
        for name in ("../outside", "/outside", "D:/outside", r"..\outside"):
            with self.assertRaises(SystemExit):
                WORKER["child"](self.dest, name)


if __name__ == "__main__":
    unittest.main()
