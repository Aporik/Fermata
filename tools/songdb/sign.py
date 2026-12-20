"""Signed release manifests and offline ONNX packages."""
import base64
import hashlib
import json
from pathlib import Path
from shutil import copyfileobj
from tempfile import TemporaryDirectory

import zstandard
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

RUNTIME = "0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c"


def describe(path):
    with path.open("rb") as f:
        return {"size": path.stat().st_size, "sha256": hashlib.file_digest(f, "sha256").hexdigest()}


def sign(path, manifest, key):
    payload = json.dumps(manifest, separators=(",", ":"))
    signature = base64.b64encode(key.sign(payload.encode())).decode()
    with path.open("x", encoding="utf-8") as f:
        json.dump({"payload": payload, "signature": signature}, f)


def package(kind, version, paths, output, key, *, limit, member_limit, model=None):
    files = [dict(name=p.name, **describe(p)) for p in paths]
    if files[0]["sha256"] != RUNTIME:
        raise ValueError("unexpected ONNX Runtime")
    if any(not 0 < file["size"] <= member_limit for file in files):
        raise ValueError("invalid package member size")
    if sum(file["size"] for file in files) > limit:
        raise ValueError("oversize expanded package")
    folder = output / f"{kind}-{version}"
    folder.mkdir(parents=True)
    asset = folder / f"{kind}-{version}.bin.zst"
    with TemporaryDirectory(dir=folder) as tmp:
        raw = Path(tmp) / "bundle"
        with raw.open("xb") as dest:
            for path in paths:
                with path.open("rb") as member:
                    copyfileobj(member, dest)
        expanded = describe(raw)
        with raw.open("rb") as src, asset.open("xb") as dest:
            zstandard.ZstdCompressor(level=12).copy_stream(src, dest)
    manifest = dict(kind=kind, version=version, schema=1, name=asset.name,
                    files=files, compressed=describe(asset), expanded=expanded)
    if manifest["compressed"]["size"] > limit:
        raise ValueError("oversize compressed package")
    if model is not None:
        manifest["model"] = model
    sign(folder / f"{kind}.json", manifest, key)
    return manifest


def signing_key(path):
    key = Ed25519PrivateKey.from_private_bytes(path.read_bytes())
    pin = Path(__file__).resolve().parents[2] / "src-tauri/src/music/public.key"
    if key.public_key().public_bytes_raw() != base64.b64decode(pin.read_text("ascii")):
        raise ValueError("Signing key does not match the app's public key")
    return key
