PRAGMA user_version = 1;
CREATE TABLE meta(version INTEGER PRIMARY KEY, dump INTEGER NOT NULL) STRICT;
CREATE TABLE recording(id INTEGER PRIMARY KEY, mbid BLOB NOT NULL, name TEXT NOT NULL,
                       credit TEXT NOT NULL, length INTEGER) STRICT;
CREATE TABLE artist(id INTEGER PRIMARY KEY, mbid BLOB NOT NULL, name TEXT NOT NULL,
                    sort_name TEXT NOT NULL) STRICT;
CREATE TABLE work(id INTEGER PRIMARY KEY, mbid BLOB NOT NULL, name TEXT NOT NULL) STRICT;
CREATE UNIQUE INDEX work_mbid ON work(mbid);
CREATE UNIQUE INDEX artist_mbid ON artist(mbid);
-- Narrow a recording lookup to about 13 candidates without storing each UUID twice.
CREATE INDEX recording_prefix ON recording(substr(mbid, 1, 2));
CREATE TABLE recording_artist(recording_id INTEGER, position INTEGER, artist_id INTEGER NOT NULL,
                              credited_as TEXT, PRIMARY KEY(recording_id, position)) STRICT, WITHOUT ROWID;
CREATE TABLE recording_work(recording_id INTEGER, work_id INTEGER, cover INTEGER NOT NULL,
                            live INTEGER NOT NULL, PRIMARY KEY(recording_id, work_id)) STRICT, WITHOUT ROWID;
CREATE INDEX by_work ON recording_work(work_id);
CREATE TABLE work_artist(work_id INTEGER, artist_id INTEGER,
                         PRIMARY KEY(work_id, artist_id)) STRICT, WITHOUT ROWID;
CREATE TABLE artist_alias(artist_id INTEGER, name TEXT, PRIMARY KEY(artist_id, name)) STRICT, WITHOUT ROWID;
CREATE TABLE recording_alias(recording_id INTEGER, name TEXT, PRIMARY KEY(recording_id, name)) STRICT, WITHOUT ROWID;
CREATE TABLE work_alias(work_id INTEGER, name TEXT, PRIMARY KEY(work_id, name)) STRICT, WITHOUT ROWID;
CREATE TABLE title_key(key TEXT, recording_id INTEGER, basis INTEGER,
                       PRIMARY KEY(key, recording_id, basis)) STRICT, WITHOUT ROWID;
CREATE TABLE artist_key(key TEXT, artist_id INTEGER, PRIMARY KEY(key, artist_id)) STRICT, WITHOUT ROWID;
CREATE TABLE redirect(kind TEXT, old_mbid BLOB, new_mbid BLOB NOT NULL,
                      PRIMARY KEY(kind, old_mbid)) STRICT, WITHOUT ROWID;

THIS IS NOT SQL;
