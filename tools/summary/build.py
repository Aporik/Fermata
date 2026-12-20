# /// script
# requires-python = ">=3.12"
# dependencies = ["cryptography==51.0.1", "zstandard==0.26.0"]
# ///
"""Split and sign the summary model release without publishing it."""

import argparse
import hashlib
import io
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "songdb"))
from sign import describe, sign, signing_key

VERSION = 1
MODEL = "gemma-4-E2B-it-qat-q4_0"
REPOSITORY = "google/gemma-4-E2B-it-qat-q4_0-gguf"
REVISION = "675cff42a74c774d6cb76f76d8eacb49b48c9b93"
GGUF = "gemma-4-E2B_q4_0-it.gguf"
PINS = {
    GGUF: "fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634",
    "Gemma-LICENSE": "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
}
# GitHub release assets must stay under 2 GiB. Smaller parts make a resumed download cheaper.
PART_SIZE = 1 << 30
LIMIT = 8_000_000_000
NOTICE = (
    "Gemma 4 E2B instruction-tuned, QAT Q4_0 GGUF, by Google DeepMind.\n"
    "Licensed under the Apache License, Version 2.0, in LICENSE.\n"
    f"Source: https://huggingface.co/{REPOSITORY}/blob/{REVISION}/{GGUF}\n"
    "The upstream repository ships no NOTICE file. Fermata distributes the file unmodified\n"
    "as model.gguf, split into release parts that the app joins before use.\n"
)


def build(source, output, key, part_size=PART_SIZE):
    pinned = {name: describe(source / name) for name in PINS}
    for name, digest in PINS.items():
        if pinned[name]["sha256"] != digest:
            raise ValueError(f"{name} differs from the pinned input")
    notice = NOTICE.encode()
    files = [dict(name="model.gguf", **pinned[GGUF]),
             dict(name="LICENSE", **pinned["Gemma-LICENSE"]),
             dict(name="NOTICE.txt", size=len(notice), sha256=hashlib.sha256(notice).hexdigest())]
    if sum(f["size"] for f in files) > LIMIT:
        raise ValueError("oversize summary model")
    members = [lambda: (source / GGUF).open("rb"), lambda: (source / "Gemma-LICENSE").open("rb"),
               lambda: io.BytesIO(notice)]
    folder = output / f"summary-{VERSION}"
    folder.mkdir(parents=True)
    parts, part, digest = [], None, None

    def close():
        parts.append(dict(name=Path(part.name).name, size=part.tell(), sha256=digest.hexdigest()))
        part.close()

    try:
        for member in members:
            with member() as stream:
                while chunk := stream.read(1 << 20):
                    while chunk:
                        if part is None:
                            name = f"summary-{VERSION}.gguf.part-{len(parts) + 1}"
                            part, digest = (folder / name).open("xb"), hashlib.sha256()
                        taken = chunk[:part_size - part.tell()]
                        part.write(taken)
                        digest.update(taken)
                        chunk = chunk[len(taken):]
                        if part.tell() == part_size:
                            close()
                            part = None
        if part is not None:
            close()
            part = None
    finally:
        if part is not None:
            part.close()
    manifest = dict(kind="summary", schema=1, version=VERSION, model=MODEL, parts=parts,
                    files=files)
    sign(folder / "summary.json", manifest, key)
    return manifest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--key", required=True, type=Path)
    args = parser.parse_args()
    result = build(args.source, args.output, signing_key(args.key))
    for part in result["parts"]:
        print(part["name"], part["size"], part["sha256"])
