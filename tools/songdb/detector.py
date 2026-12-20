# /// script
# requires-python = ">=3.12"
# dependencies = ["cryptography==51.0.1", "zstandard==0.26.0"]
# ///
"""Package an offline detector directory. Never upload assets."""

import argparse
from pathlib import Path

from sign import package, signing_key


def build(source, output, version, key):
    if not 2 <= version <= 0xffffffff:
        raise ValueError("invalid model version")
    paths = [source / name for name in (
        "onnxruntime.dll", "ced-mini-encoder.onnx", "b-mini2.onnx",
        "onnxruntime-LICENSE", "onnxruntime-ThirdPartyNotices.txt",
    )] + [Path(__file__).with_name("CED-Mini-NOTICE.txt")]
    return package("detector", version, paths, output, key,
                   limit=96_000_000, member_limit=64_000_000)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--version", required=True, type=int)
    parser.add_argument("--key", required=True, type=Path)
    args = parser.parse_args()
    key = signing_key(args.key)
    result = build(args.source, args.output, args.version, key)
    print(result["name"], result["compressed"]["size"])
