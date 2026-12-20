"""Exercise the release builder with generated inputs and a disposable key."""

import base64
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import build
from sign import describe


class SummaryRelease(unittest.TestCase):
    def test_pins_envelope_and_parts(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp)
            key = Ed25519PrivateKey.generate()
            (src / build.GGUF).write_bytes(b"GGUF" + bytes(range(256)) * 9)
            (src / "Gemma-LICENSE").write_bytes(b"Apache License 2.0\n")
            with self.assertRaisesRegex(ValueError, build.GGUF):
                build.build(src, src / "out", key, part_size=1000)
            pins = {name: describe(src / name)["sha256"] for name in build.PINS}
            with patch.object(build, "PINS", pins):
                manifest = build.build(src, src / "out", key, part_size=1000)
            folder = src / "out" / "summary-1"
            signed = json.loads((folder / "summary.json").read_bytes())
            key.public_key().verify(base64.b64decode(signed["signature"]),
                                    signed["payload"].encode())
            self.assertEqual(json.loads(signed["payload"]), manifest)
            self.assertEqual(manifest["model"], build.MODEL)
            self.assertEqual([f["name"] for f in manifest["files"]],
                             ["model.gguf", "LICENSE", "NOTICE.txt"])
            names = [f"summary-1.gguf.part-{n}" for n in range(1, 4)]
            self.assertEqual([p["name"] for p in manifest["parts"]], names)
            self.assertEqual(sorted(p.name for p in folder.iterdir()), [*names, "summary.json"])
            for part in manifest["parts"]:
                self.assertEqual(describe(folder / part["name"]), dict(
                    size=part["size"], sha256=part["sha256"]))
            self.assertEqual([p["size"] for p in manifest["parts"]][:2], [1000, 1000])
            joined = b"".join((folder / name).read_bytes() for name in names)
            files = [(src / build.GGUF).read_bytes(), (src / "Gemma-LICENSE").read_bytes(),
                     build.NOTICE.encode()]
            self.assertEqual(joined, b"".join(files))
            self.assertEqual(manifest["files"][0]["sha256"], pins[build.GGUF])
            self.assertIn(build.REVISION, build.NOTICE)
            with self.assertRaises(FileExistsError):
                with patch.object(build, "PINS", pins):
                    build.build(src, src / "out", key, part_size=1000)


if __name__ == "__main__":
    unittest.main()
