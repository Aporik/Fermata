"""Synthetic MusicBrainz COPY data and two previously shipped catalogs."""

import base64
import hashlib
import json
import sqlite3
import tarfile
import tempfile
import unittest
from contextlib import closing
from io import BytesIO
from pathlib import Path
from unittest.mock import patch
from uuid import UUID

import duckdb
import zstandard
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

import build
import catalog
import dump


def gid(n):
    return str(UUID(int=n))


def fixture(folder):
    rows = {t: [] for t in dump.TABLES}

    def add(table, *values):
        width, fields = dump.TABLES[table]
        row = [r"\N"] * width
        for index, value in zip(fields, values, strict=True):
            row[index] = str(value)
        rows[table].append("\t".join(row) + "\n")

    add("area", 1, "2db42837-c832-3c27-b4a3-08198f75693c")
    add("l_area_area", 1, 1, 1, 2)
    for i, role in enumerate(["part of", "performance", "composer"], 1):
        add("link_type", i, role)
        add("link", i, i)
    for i, attr in enumerate(["instrumental", "karaoke", "live", "medley", "partial", "cover"], 4):
        add("link", i, 2)
        add("link_attribute_type", i, attr)
        add("link_attribute", i, i)
    for i in (1, 2):
        add("artist", i, gid(100 + i), f"Artist{i}", f"Sort{i}", 3, 2 if i == 1 else 3)
        add("artist_credit", i, f"Credit{i}")
        add("artist_credit_name", i, 0, i, f"Credit{i}")
    add("artist_alias", 1, "バンド", "Band")
    add("work", 1, gid(201), "Work")
    add("work_alias", 1, "わーく")
    add("l_artist_work", 1, 3, 2, 1)
    titles = ["歌", "歌 (LIVE)", "歌 [live]", "Other", "Video", "Inst", "Karaoke", "Part",
              "Medley", "Studio", "Live", "Cover", "No ISRC", "Two groups", "One group"]
    for i, name in enumerate(titles, 1):
        add("recording", i, gid(i), name, 2 if i in (3, 4) else 1, 123000, "t" if i == 5 else "f")
        if i < 13:
            add("isrc", i)
    add("recording_alias", 1, "ＡＢＣ")
    for i, link in [(6, 4), (7, 5), (8, 8), (9, 7), (10, 2), (11, 6), (12, 9), (12, 7)]:
        add("l_recording_work", len(rows["l_recording_work"]) + 1, link, i, 1)
    for i in (1, 2):
        add("release", i, i)
        add("medium", i, i)
        add("track", 14, i)
        add("track", 15, 1)
    for old, target in [(31, 3), (41, 5), (51, 2), (61, 1), (62, 1), (63, 1)]:
        add("recording_gid_redirect", gid(old), target)
    add("artist_gid_redirect", gid(301), 1)
    add("work_gid_redirect", gid(401), 1)
    with tarfile.open(folder / dump.ARCHIVE, "w:bz2") as archive:
        for table, lines in rows.items():
            path = folder / table
            path.write_text("".join(lines), "utf-8", newline="\n")
            archive.add(path, "mbdump/" + table)
        for name, data in [("TIMESTAMP", "2026-12-01 00:00:00+00"), ("SCHEMA_SEQUENCE", "31")]:
            (folder / name).write_text(data)
            archive.add(folder / name, name)
    digest = hashlib.sha256((folder / dump.ARCHIVE).read_bytes()).hexdigest()
    (folder / "SHA256SUMS").write_text(f"{digest} *{dump.ARCHIVE}\n")


class Build(unittest.TestCase):
    def test_download_pins_both_files_to_one_latest_snapshot(self):
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            data = b"synthetic core archive"
            latest = "20261201-000000"
            urls = {
                dump.ROOT + "LATEST": (latest + "\n").encode(),
                f"{dump.ROOT}{latest}/SHA256SUMS":
                    f"{hashlib.sha256(data).hexdigest()}  {dump.ARCHIVE}\n".encode(),
                f"{dump.ROOT}{latest}/{dump.ARCHIVE}": data,
            }
            with patch.object(dump, "urlopen", side_effect=lambda url, timeout: BytesIO(urls.pop(url))):
                dump.download(folder)
            self.assertFalse(urls)
            dump.verify(folder)

    def test_checksum_before_extraction(self):
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            fixture(folder)
            (folder / dump.ARCHIVE).write_bytes(b"cut")
            with self.assertRaisesRegex(ValueError, "checksum"):
                dump.extract(folder, folder)
            self.assertFalse((folder / "mbdump").exists())

    def test_selection_skipped_release_and_absent_targets(self):
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            fixture(folder)
            dump.extract(folder, folder)
            history = [folder / "first.sqlite", folder / "second.sqlite"]
            for path, ids in zip(history, [[31, 41, 51, 61], [62]]):
                with closing(sqlite3.connect(path)) as db:
                    for kind, values in [("recording", ids), ("artist", [301]), ("work", [401])]:
                        db.execute(f"CREATE TABLE {kind}(mbid BLOB)")
                        db.executemany(f"INSERT INTO {kind} VALUES (?)", [(UUID(int=i).bytes,) for i in values])
                    db.commit()
            stats = folder / "stats.txt"
            stats.write_text(gid(31) + "\n")
            path = folder / "songdb-2026120100000001.sqlite"
            with duckdb.connect() as db:
                stamp = dump.timestamp(folder)
                dump.load(db, folder)
                version = stamp * 100 + 1
                catalog.build(db, path, stats, history, stamp, version)
            with closing(sqlite3.connect(path)) as db:
                self.assertEqual(db.execute("SELECT id FROM recording ORDER BY id").fetchall(),
                                 [(1,), (3,), (10,), (12,), (14,)])
                self.assertEqual(db.execute("SELECT * FROM work_artist").fetchall(), [(1, 2)])
                self.assertEqual(db.execute("SELECT cover FROM recording_work WHERE recording_id=12").fetchone(), (1,))
                self.assertIn(("abc", 1, 0), db.execute("SELECT * FROM title_key"))
                self.assertIn(("ワーク", 12, 2), db.execute("SELECT * FROM title_key"))
                self.assertIn(("credit1", 1), db.execute("SELECT * FROM artist_key"))
                self.assertEqual({(kind, UUID(bytes=a).int, UUID(bytes=b).int)
                                  for kind, a, b in db.execute("SELECT * FROM redirect")},
                                 {("recording", 31, 3), ("recording", 61, 1), ("recording", 62, 1),
                                  ("artist", 301, 101), ("work", 401, 201)})
            key = Ed25519PrivateKey.generate()
            manifest = build.package(path, stamp, version, key)
            signed = json.loads((folder / "songdb.json").read_text())
            key.public_key().verify(base64.b64decode(signed["signature"]), signed["payload"].encode())
            self.assertEqual(json.loads(signed["payload"]), manifest)
            with zstandard.open(folder / manifest["name"], "rb") as stream:
                self.assertEqual(stream.read(), path.read_bytes())


if __name__ == "__main__":
    unittest.main()
