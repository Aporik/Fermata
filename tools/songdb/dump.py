"""Read the CC0 core tables in a MusicBrainz full export."""

import hashlib
import re
import shutil
import subprocess
from datetime import datetime, timezone
from pathlib import Path
from urllib.request import urlopen

ROOT = "https://data.metabrainz.org/pub/musicbrainz/data/fullexport/"
ARCHIVE = "mbdump.tar.bz2"

# Schema sequence 31. Each entry gives the COPY width and the fields we read.
RELATION = (9, {0: "id", 1: "link", 2: "entity0", 3: "entity1"})
REDIRECT = (3, {0: "gid", 1: "new_id"})
TABLES = {
    "area": (14, {0: "id", 1: "gid"}),
    "l_area_area": RELATION,
    "artist": (19, {0: "id", 1: "gid", 2: "name", 3: "sort_name", 11: "area", 17: "begin_area"}),
    "artist_alias": (16, {1: "artist", 2: "name", 7: "sort_name"}),
    "artist_credit": (7, {0: "id", 1: "name"}),
    "artist_credit_name": (5, {0: "artist_credit", 1: "position", 2: "artist", 3: "name"}),
    "recording": (9, {0: "id", 1: "gid", 2: "name", 3: "artist_credit", 4: "length", 8: "video"}),
    "recording_alias": (16, {1: "recording", 2: "name"}),
    "work": (7, {0: "id", 1: "gid", 2: "name"}),
    "work_alias": (16, {1: "work", 2: "name"}),
    "l_recording_work": RELATION,
    "l_artist_work": RELATION,
    "link": (11, {0: "id", 1: "link_type"}),
    "link_type": (16, {0: "id", 6: "name"}),
    "link_attribute": (3, {0: "link", 1: "attribute_type"}),
    "link_attribute_type": (8, {0: "id", 5: "name"}),
    "release": (14, {0: "id", 4: "release_group"}),
    "track": (12, {2: "recording", 3: "medium"}),
    "medium": (9, {0: "id", 1: "release"}),
    "isrc": (5, {1: "recording"}),
    "recording_gid_redirect": REDIRECT,
    "work_gid_redirect": REDIRECT,
    "artist_gid_redirect": REDIRECT,
}


def download(folder: Path):
    with urlopen(ROOT + "LATEST", timeout=60) as response:
        latest = response.read(64).decode("ascii").strip()
    if not re.fullmatch(r"[0-9]{8}-[0-9]{6}", latest):
        raise ValueError("Unexpected MusicBrainz dump name")
    for name in ("SHA256SUMS", ARCHIVE):
        with urlopen(f"{ROOT}{latest}/{name}", timeout=120) as response:
            with (folder / name).open("xb") as out:
                shutil.copyfileobj(response, out, 1024 * 1024)


def verify(folder: Path):
    with (folder / ARCHIVE).open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    sums = (folder / "SHA256SUMS").read_text("ascii").splitlines()
    if not any(line in (f"{digest} *{ARCHIVE}", f"{digest}  {ARCHIVE}") for line in sums):
        raise ValueError("MusicBrainz dump checksum mismatch")


def extract(folder: Path, scratch: Path):
    verify(folder)
    tables = [f"mbdump/{name}" for name in TABLES]
    # Parallel bzip2 decoding without a second, uncompressed tar on disk.
    with subprocess.Popen(["7z", "x", "-so", "-mmt=16", folder / ARCHIVE],
                          stdout=subprocess.PIPE) as stream:
        with stream.stdout:
            subprocess.run(["tar", "-xf", "-", "-C", scratch, "TIMESTAMP", "SCHEMA_SEQUENCE",
                            *tables], stdin=stream.stdout, check=True)
            while stream.stdout.read(1024 * 1024):
                pass
        if stream.wait():
            raise RuntimeError("7z failed to decompress the dump")


def timestamp(scratch: Path) -> int:
    if (scratch / "SCHEMA_SEQUENCE").read_text().strip() != "31":
        raise ValueError("Review the MusicBrainz COPY layout before upgrading")
    stamp = datetime.fromisoformat((scratch / "TIMESTAMP").read_text().strip())
    if stamp.tzinfo is None:
        raise ValueError("Missing dump timezone")
    return int(stamp.astimezone(timezone.utc).strftime("%Y%m%d%H%M%S"))


def load(db, scratch: Path):
    db.execute("SET preserve_insertion_order=false; SET enable_progress_bar=false")
    for table, (width, fields) in TABLES.items():
        types = {"gid": "UUID", "name": "VARCHAR", "sort_name": "VARCHAR", "video": "BOOLEAN"}
        columns = {f"c{i}": types.get(fields[i], "INTEGER") if i in fields else "VARCHAR"
                   for i in range(width)}
        select = ", ".join(f'c{i} AS "{name}"' for i, name in fields.items())
        db.execute(fr"""CREATE TABLE {table} AS SELECT {select}
            FROM read_csv(?, delim='\t', quote='', escape='', header=false, nullstr='\N',
                          auto_detect=false, columns={columns}, max_line_size=10000000)""",
                   [str(scratch / "mbdump" / table)])
