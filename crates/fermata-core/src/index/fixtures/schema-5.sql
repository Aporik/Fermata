-- A Workspace that Fermata wrote at schema 5, before versions named their origin.
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE subscriptions (channel TEXT PRIMARY KEY, subscribed_at TEXT NOT NULL) STRICT;
CREATE TABLE scanned_sources (
    provider TEXT NOT NULL, source_id TEXT NOT NULL, completed_at TEXT NOT NULL,
    PRIMARY KEY (provider, source_id)
) STRICT;
CREATE TABLE indexed_archive (id TEXT NOT NULL) STRICT;
CREATE TABLE discoveries (
    item TEXT PRIMARY KEY,
    channel TEXT NOT NULL,
    class TEXT NOT NULL,
    first_seen TEXT NOT NULL,
    broadcast TEXT,
    pending INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX pending_discoveries ON discoveries (item) WHERE pending;
CREATE TABLE rules (
    id INTEGER PRIMARY KEY,
    channel TEXT NOT NULL,
    position INTEGER NOT NULL,
    record TEXT NOT NULL
) STRICT;
CREATE TABLE batches (
    id INTEGER PRIMARY KEY,
    channel TEXT NOT NULL,
    record TEXT NOT NULL
) STRICT;
CREATE TABLE watched_sources (
    provider TEXT NOT NULL,
    source_id TEXT NOT NULL,
    since TEXT NOT NULL,
    recent_at TEXT,
    feed TEXT,
    members_feed TEXT,
    PRIMARY KEY (provider, source_id)
) STRICT;
CREATE TABLE jobs (
    id INTEGER PRIMARY KEY,
    item TEXT NOT NULL,
    purpose TEXT NOT NULL,
    record TEXT NOT NULL,
    state TEXT NOT NULL,
    at TEXT,
    UNIQUE (item, purpose)
) STRICT;
CREATE TABLE channels (
    id TEXT PRIMARY KEY,
    folder TEXT NOT NULL,
    record TEXT NOT NULL
) STRICT;
CREATE TABLE items (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL REFERENCES channels (id),
    folder TEXT NOT NULL,
    record TEXT NOT NULL,
    missing TEXT NOT NULL
) STRICT;
INSERT INTO settings VALUES ('theme', 'dark');
INSERT INTO indexed_archive VALUES ('9a1d6c3e-5b7f-4f0e-8c2a-1e4d7b9f0a11');
INSERT INTO channels VALUES ('2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42', 'channels/Creator [2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42]', '{"format":1,"id":"2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42","name":"Creator","sources":[{"provider":"youtube","id":"UC-creator"}]}');
INSERT INTO items VALUES ('3d8f0a21-5e4b-4c7f-8a32-8b9d6e1f4c53', '2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42', 'channels/Creator [2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42]/items/3d8f0a21-5e4b-4c7f-8a32-8b9d6e1f4c53', '{"format":1,"id":"3d8f0a21-5e4b-4c7f-8a32-8b9d6e1f4c53","title":"Imported","versions":[{"id":"6abc3d54-8b7e-4fa2-9d65-1e2a9b4c7f86","kind":"audio"}],"representative":"6abc3d54-8b7e-4fa2-9d65-1e2a9b4c7f86","imports":[{"version":"6abc3d54-8b7e-4fa2-9d65-1e2a9b4c7f86","name":"talk.flac","size":7,"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}', '[]');
INSERT INTO items VALUES ('4e9a1b32-6f5c-4d80-9b43-9c0e7f2a5d64', '2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42', 'channels/Creator [2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42]/items/4e9a1b32-6f5c-4d80-9b43-9c0e7f2a5d64', '{"format":1,"id":"4e9a1b32-6f5c-4d80-9b43-9c0e7f2a5d64","title":"Downloaded","source":{"provider":"youtube","id":"video"},"versions":[{"id":"7bcd4e65-9c8f-40b3-8e76-2f3b0c5d8a97","kind":"video"},{"id":"8cde5f76-ad90-41c4-9f87-3a4c1d6e9ba8","kind":"video"}],"representative":"7bcd4e65-9c8f-40b3-8e76-2f3b0c5d8a97","downloads":[{"version":"7bcd4e65-9c8f-40b3-8e76-2f3b0c5d8a97","formats":"137+251","size":7,"sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","at":"2026-11-01T00:00:00Z"},{"version":"8cde5f76-ad90-41c4-9f87-3a4c1d6e9ba8","formats":"251","size":7,"sha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","at":"2026-11-02T00:00:00Z"}]}', '["8cde5f76-ad90-41c4-9f87-3a4c1d6e9ba8"]');
INSERT INTO items VALUES ('5fab2c43-7a6d-4e91-8c54-0d1f8a3b6e75', '2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42', 'channels/Creator [2c7e9f10-4d3a-4b6e-9f21-7a8c5d0e3b42]/items/5fab2c43-7a6d-4e91-8c54-0d1f8a3b6e75', '{"format":1,"id":"5fab2c43-7a6d-4e91-8c54-0d1f8a3b6e75","title":"Listed","source":{"provider":"youtube","id":"listed"}}', '[]');
PRAGMA user_version = 5;
