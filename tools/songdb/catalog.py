"""Project the selected MusicBrainz rows into the shipping SQLite schema."""

import re
import sqlite3
import subprocess
from contextlib import closing
from pathlib import Path

HERE = Path(__file__).resolve().parent
EXPORTS = {
    "artist": "SELECT id, gid::BLOB, name, sort_name FROM artist JOIN artists USING(id)",
    "artist_alias": """
        SELECT artist, name FROM artist_alias JOIN artists ON id = artist
        UNION SELECT artist, sort_name FROM artist_alias JOIN artists ON id = artist""",
    "work": "SELECT id, gid::BLOB, name FROM work JOIN works USING(id)",
    "work_alias": "SELECT DISTINCT work, name FROM work_alias JOIN works ON id = work",
    "recording": """
        SELECT r.id, r.gid::BLOB, r.name, a.name, r.length
        FROM recording r JOIN selected USING(id) JOIN artist_credit a ON a.id = r.artist_credit""",
    "recording_alias": """
        SELECT DISTINCT recording, name FROM recording_alias JOIN selected ON id = recording""",
    "work_artist": "SELECT work, artist FROM writers",
    "recording_artist": "SELECT recording, position, artist, credited_as FROM credits",
    "recording_work": "SELECT recording, work, cover, live FROM links",
}

ESCAPES = {"t": "\t", "n": "\n", "r": "\r", "b": "\b", "f": "\f", "v": "\v", "\\": "\\"}


def unescape(value):
    if isinstance(value, str) and "\\" in value:
        return re.sub(r"\\([tnrbfv\\])", lambda m: ESCAPES[m[1]], value)
    return value


def export(db, out, stamp, version):
    out.executescript((HERE / "schema.sql").read_text())
    out.execute("INSERT INTO meta VALUES (?, ?)", (version, stamp))
    for table, query in EXPORTS.items():
        rows = db.execute(query + " ORDER BY ALL")
        marks = ",".join("?" * len(rows.description))
        while batch := rows.fetchmany(50000):
            out.executemany(f"INSERT INTO {table} VALUES ({marks})",
                            (tuple(map(unescape, row)) for row in batch))
    out.commit()


def redirects(db, out, history):
    # MusicBrainz already flattens mergers: new_id is a current entity PK, never another GID.
    # Intersect both ends, including IDs absent for several releases and targets cut by keys.sql.
    for kind, selected in (("recording", "selected"), ("work", "works"), ("artist", "artists")):
        shipped = set()
        for path in history:
            with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)) as old:
                shipped.update(mbid for mbid, in old.execute(f"SELECT mbid FROM {kind}"))
        if not shipped:
            continue
        rows = db.execute(f"""
            SELECT g.gid::BLOB, t.id, t.gid::BLOB FROM {kind}_gid_redirect g
            JOIN {kind} t ON t.id = g.new_id JOIN {selected} s ON s.id = t.id
            ORDER BY g.gid""")
        out.executemany(f"""INSERT INTO redirect SELECT ?, ?, ?
                         WHERE EXISTS (SELECT 1 FROM {kind} WHERE id = ?)""",
                        ((kind, old, new, target) for old, target, new in rows.fetchall()
                         if old in shipped))


def build(db, path, stats, history, stamp, version):
    db.execute("""CREATE TEMP TABLE stats AS SELECT gid FROM read_csv(?,
                  header=false, auto_detect=false, columns={'gid':'UUID'})""", [str(stats)])
    if not db.execute("SELECT count(*) FROM stats").fetchone()[0]:
        raise ValueError("Empty recording list")
    db.execute((HERE / "select.sql").read_text())
    with closing(sqlite3.connect(path)) as out:
        export(db, out, stamp, version)
    subprocess.run(["node", "tools/dev/run.mjs", "core", "run", "--quiet", "--release",
                    "--locked", "--example", "songdb-keys", "--", path.resolve()],
                   cwd=HERE.parents[1], check=True)
    with closing(sqlite3.connect(path)) as out:
        redirects(db, out, history)
        out.commit()
        out.execute("VACUUM")
        if out.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
            raise ValueError("Invalid SQLite catalog")
        counts = {t: out.execute(f"SELECT count(*) FROM {t}").fetchone()[0]
                  for t in (*EXPORTS, "title_key", "artist_key", "redirect")}
        if not all(counts[t] for t in ("recording", "artist", "work", "title_key", "artist_key")):
            raise ValueError("Incomplete catalog")
        return counts
