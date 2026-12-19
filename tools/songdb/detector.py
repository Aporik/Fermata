# /// script
# requires-python = ">=3.12"
# dependencies = ["cryptography==51.0.1", "zstandard==0.26.0"]
# ///
"""Package an offline detector directory. Never upload assets."""

import argparse
import base64
from pathlib import Path
from shutil import copyfileobj
from tempfile import TemporaryDirectory

import zstandard
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

from sign import describe, sign

RUNTIME = "0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c"


def build(source, output, version, key):
    if not 2 <= version <= 0xffffffff:
        raise ValueError("invalid model version")
    paths = [source / name for name in (
        "onnxruntime.dll", "ced-mini-encoder.onnx", "b-mini2.onnx",
        "onnxruntime-LICENSE", "onnxruntime-ThirdPartyNotices.txt",
    )] + [Path(__file__).with_name("CED-Mini-NOTICE.txt")]
    files = [dict(name=p.name, **describe(p)) for p in paths]
    if files[0]["sha256"] != RUNTIME or any(not 0 < f["size"] <= 64_000_000 for f in files):
        raise ValueError("unexpected runtime or detector file size")
    folder = output / f"detector-{version}"
    folder.mkdir(parents=True)
    asset = folder / f"detector-{version}.bin.zst"
    with TemporaryDirectory(dir=folder) as tmp:
        raw = Path(tmp) / "bundle"
        with raw.open("xb") as dest:
            for path in paths:
                with path.open("rb") as member:
                    copyfileobj(member, dest)
        expanded = describe(raw)
        with raw.open("rb") as src, asset.open("xb") as dest:
            zstandard.ZstdCompressor(level=12).copy_stream(src, dest)
    manifest = dict(kind="detector", version=version, schema=1, name=asset.name,
                    files=files, compressed=describe(asset), expanded=expanded)
    sign(folder / "detector.json", manifest, key)
    return manifest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--version", required=True, type=int)
    parser.add_argument("--key", required=True, type=Path)
    args = parser.parse_args()
    key = Ed25519PrivateKey.from_private_bytes(args.key.read_bytes())
    pin = Path(__file__).resolve().parents[2] / "src-tauri/src/music/public.key"
    if key.public_key().public_bytes_raw() != base64.b64decode(pin.read_text("ascii")):
        raise ValueError("Signing key does not match the app's public key")
    result = build(args.source, args.output, args.version, key)
    print(result["name"], result["compressed"]["size"])
