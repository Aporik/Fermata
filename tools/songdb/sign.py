"""Shared music-v1 digest and envelope format."""
import base64
import hashlib
import json


def describe(path):
    with path.open("rb") as f:
        return {"size": path.stat().st_size, "sha256": hashlib.file_digest(f, "sha256").hexdigest()}


def sign(path, manifest, key):
    payload = json.dumps(manifest, separators=(",", ":"))
    signature = base64.b64encode(key.sign(payload.encode())).decode()
    with path.open("x", encoding="utf-8") as f:
        json.dump({"payload": payload, "signature": signature}, f)
