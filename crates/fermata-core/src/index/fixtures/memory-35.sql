CREATE TABLE IF NOT EXISTS memory_items (
    item TEXT PRIMARY KEY,
    channel TEXT NOT NULL,
    rules INTEGER NOT NULL,
    transcript TEXT NOT NULL,
    inputs TEXT NOT NULL,
    korean TEXT,
    source_kind TEXT NOT NULL,
    embedded_model TEXT,
    line_count INTEGER NOT NULL,
    chunk_count INTEGER NOT NULL,
    songs TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS memory_items_by_channel ON memory_items (channel);
CREATE TABLE IF NOT EXISTS memory_lines (
    item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    start_s REAL NOT NULL,
    end_s REAL NOT NULL,
    is_lyric INTEGER NOT NULL,
    after_song TEXT,
    before_song TEXT,
    text TEXT NOT NULL,
    folded TEXT NOT NULL,
    text_ko TEXT,
    PRIMARY KEY (item, idx)
) STRICT;
CREATE VIRTUAL TABLE IF NOT EXISTS memory_lines_fts USING fts5(
    grams,
    content = '',
    contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 0 categories ''L* N* M* So Co''',
    prefix = '1'
);
CREATE TABLE IF NOT EXISTS memory_chunks (
    item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    start_s REAL NOT NULL,
    end_s REAL NOT NULL,
    first_line INTEGER NOT NULL,
    last_line INTEGER NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (item, idx)
) STRICT;
CREATE TABLE IF NOT EXISTS memory_moments (
    item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    kind TEXT NOT NULL,
    t_s REAL NOT NULL,
    label TEXT NOT NULL,
    quote TEXT NOT NULL,
    quote_ko TEXT,
    song_key TEXT,
    PRIMARY KEY (item, idx)
) STRICT;
CREATE INDEX IF NOT EXISTS memory_moments_by_kind ON memory_moments (kind, item);
CREATE TABLE IF NOT EXISTS memory_terms (
    item TEXT NOT NULL REFERENCES memory_items (item) ON DELETE CASCADE,
    term TEXT NOT NULL,
    count INTEGER NOT NULL,
    first_s REAL NOT NULL,
    PRIMARY KEY (item, term)
) STRICT;
CREATE INDEX IF NOT EXISTS memory_terms_by_term ON memory_terms (term);
INSERT INTO memory_items VALUES ('3d8f0a21-5e4b-4c7f-8a32-8b9d6e1f4c53', '2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42', 1, 'transcript', 'inputs', NULL, 'auto_caption', 'model', 1, 0, '["a"]');
INSERT INTO memory_lines VALUES ('3d8f0a21-5e4b-4c7f-8a32-8b9d6e1f4c53', 0, 5.0, 9.0, 0, 'a', NULL, '話', '話', NULL);
INSERT INTO memory_moments VALUES ('3d8f0a21-5e4b-4c7f-8a32-8b9d6e1f4c53', 0, 'announcement', 5.0, '告知', '話', NULL, 'a');
PRAGMA user_version = 35;
