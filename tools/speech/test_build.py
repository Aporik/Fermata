"""Exercise the offline builder with generated inputs and a disposable key."""

import base64
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import zstandard
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import build
import sign
from sign import describe


class SpeechPackage(unittest.TestCase):
    def test_pins_envelope_and_layout(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp)
            key = Ed25519PrivateKey.generate()
            for name in [*build.PINS, "onnxruntime.dll", "onnxruntime-LICENSE",
                         "onnxruntime-ThirdPartyNotices.txt"]:
                (src / name).write_bytes(name.encode())
            (src / "config.json").write_bytes(b'{"model":"Haas-ja-v1.5"}')
            with self.assertRaisesRegex(ValueError, "encoder.onnx"):
                build.build(src, src, src, key)
            pins = {name: describe(src / name)["sha256"] for name in build.PINS}
            with patch.object(build, "PINS", pins):
                with self.assertRaisesRegex(ValueError, "unexpected ONNX Runtime"):
                    build.build(src, src, src, key)
                with patch.object(sign, "RUNTIME", describe(src / "onnxruntime.dll")["sha256"]):
                    manifest = build.build(src, src, src, key)
            folder = src / "speech-1"
            signed = json.loads((folder / "speech.json").read_bytes())
            key.public_key().verify(base64.b64decode(signed["signature"]), signed["payload"].encode())
            self.assertEqual(json.loads(signed["payload"]), manifest)
            self.assertEqual(manifest["model"], "Haas-ja-v1.5")
            asset = folder / "speech-1.bin.zst"
            self.assertEqual(describe(asset), manifest["compressed"])
            with zstandard.open(asset, "rb") as stream:
                members = {m["name"]: stream.read(m["size"]) for m in manifest["files"]}
                self.assertEqual(stream.read(), b"")
            self.assertEqual(members["encoder_weights.bin"], b"encoder_weights.bin")
            self.assertEqual(json.loads(members["config.json"]), {
                "language": "ja", "timestamp_lag": 0.24, "model": "Haas-ja-v1.5",
            })


if __name__ == "__main__":
    unittest.main()
