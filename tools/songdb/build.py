# /// script
# requires-python = ">=3.12"
# dependencies = ["cryptography==51.0.1", "duckdb==2.0.1", "zstandard==0.26.0"]
# ///
"""Build a signed song catalog locally. No release credentials or uploads."""

import argparse
import base64
import hashlib
import json
import sqlite3
import tempfile
import time
from contextlib import closing
from pathlib import Path

import duckdb
import zstandard
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import catalog
import dump


def describe(path):
    with path.open("rb") as f:
        return {"size": path.stat().st_size, "sha256": hashlib.file_digest(f, "sha256").hexdigest()}


def package(path, stamp, version, key):
    with closing(sqlite3.connect(path)) as db:
        schema = db.execute("PRAGMA user_version").fetchone()[0]
    compressed = path.with_suffix(".sqlite.zst")
    with path.open("rb") as source, compressed.open("xb") as dest:
        zstandard.ZstdCompressor(level=19, threads=-1).copy_stream(source, dest)
    manifest = {
        "kind": "songdb", "version": version, "schema": schema, "dump": stamp,
        "name": compressed.name, "compressed": describe(compressed), "expanded": describe(path),
    }
    payload = json.dumps(manifest, separators=(",", ":"))
    signature = base64.b64encode(key.sign(payload.encode())).decode()
    with (path.parent / "songdb.json").open("x", encoding="utf-8") as f:
        json.dump({"payload": payload, "signature": signature}, f)
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stats", required=True, type=Path)
    parser.add_argument("--key", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--history", required=True, type=Path)
    parser.add_argument("--dump", type=Path, help="Verified offline input folder with SHA256SUMS")
    parser.add_argument("--revision", default=1, type=int, choices=range(1, 100), metavar="1-99")
    args = parser.parse_args()
    start = time.monotonic()
    key = Ed25519PrivateKey.from_private_bytes(args.key.read_bytes())
    pin = catalog.HERE.parents[1] / "src-tauri/src/music/public.key"
    if key.public_key().public_bytes_raw() != base64.b64decode(pin.read_text("ascii")):
        raise ValueError("Signing key does not match the app's public key")
    history = [p for p in args.history.iterdir() if p.suffix == ".sqlite"]
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output) as folder:
        scratch = Path(folder)
        if not args.dump:
            dump.download(scratch)
        dump.extract(args.dump or scratch, scratch)
        if not args.dump:
            (scratch / dump.ARCHIVE).unlink()
        stamp = dump.timestamp(scratch)
        version = stamp * 100 + args.revision
        release = args.output / str(version)
        if release.exists():
            raise FileExistsError(release)
        with duckdb.connect(str(scratch / "core.duckdb")) as db:
            dump.load(db, scratch)
            stage = scratch / "release"
            stage.mkdir()
            path = stage / f"songdb-{version}.sqlite"
            counts = catalog.build(db, path, args.stats, history, stamp, version)
        manifest = package(path, stamp, version, key)
        stage.rename(release)
    print(json.dumps(dict(manifest, counts=counts, seconds=round(time.monotonic() - start, 1))))


if __name__ == "__main__":
    main()
