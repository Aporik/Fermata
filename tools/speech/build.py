# /// script
# requires-python = ">=3.12"
# dependencies = ["cryptography==51.0.1", "zstandard==0.26.0"]
# ///
"""Build the signed offline Haas package without publishing it."""

import argparse
import json
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "songdb"))
from sign import describe, package, signing_key

REVISION = "c456bae7792f550169e40c6141ce311f112795c7"
PINS = {
    "encoder.onnx": "b273cdd8d185dfcac1814fde5bf7065af3f0f98fd699ddc6eb796c31fbbd80a1",
    "encoder_weights.bin": "5bdc29727071800d5164282b04024703d8bda5e4eeae5b8d5db9a57f3fc9072d",
    "decoder_step.onnx": "37b3ee9e7b6b122ec78921d335aac36974c71e1d189db7bc16bc3fc5013581ea",
    "decoder_joint.onnx": "4b3e45d2570df3050f403e4394738910d6ee91c252701e2c87ff82712adfa871",
    "tokenizer.json": "84b89b105a1fad5df41331da14326f3edb80ecb9970a9bda5f1892b5c278a832",
    "vocab.json": "156c91933e9297a962ace483cf6a82af744e973c68ed6087b9b283ea0ed5c0d0",
    "mel_filterbank.f32": "eb5cf9eb93b8038062ebc849b14ec85098abe1c915bc22262be8ad336bcf563a",
    "mel_window.f32": "6a66c2c694505b41b8987c4885a618e1a32612b43a4935a208a3c9c956b22d02",
    "config.json": "e3ccbbed7eb0e69088bfe80bf33a5daa1784875af8fda99095614c22bcd5c7b9",
    "Haas-LICENSE": "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
}


def build(source, runtime, output, key):
    for name, digest in PINS.items():
        if describe(source / name)["sha256"] != digest:
            raise ValueError(f"{name} differs from the pinned input")
    output.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=output) as tmp:
        config = Path(tmp) / "config.json"
        data = json.loads((source / config.name).read_text("utf-8"))
        data.update(language="ja", timestamp_lag=0.24)
        config.write_bytes(json.dumps(data, ensure_ascii=False, indent=2).encode())
        notice = Path(tmp) / "Haas-NOTICE.txt"
        notice.write_bytes((
            "Haas-ja-v1.5 INT8 ONNX by Third Intelligence, Apache License 2.0.\n"
            f"https://huggingface.co/third-intelligence/Haas-ja-v1.5-ONNX/tree/{REVISION}/Haas-ja-v1.5-int8\n"
            "Fermata added language and timestamp_lag (seconds) to config.json.\n"
        ).encode())
        paths = [
            runtime / "onnxruntime.dll",
            *(source / name for name in PINS if name not in ("config.json", "Haas-LICENSE")),
            config, source / "Haas-LICENSE", notice,
            runtime / "onnxruntime-LICENSE", runtime / "onnxruntime-ThirdPartyNotices.txt",
        ]
        return package("speech", 1, paths, output, key, model=data["model"],
                       limit=900_000_000, member_limit=800_000_000)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--runtime", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--key", required=True, type=Path)
    args = parser.parse_args()
    result = build(args.source, args.runtime, args.output, signing_key(args.key))
    print(result["name"], result["compressed"])
