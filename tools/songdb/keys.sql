PRAGMA cache_size = -131072;
BEGIN;
CREATE TEMP TABLE titles AS
SELECT r.id, a.artist_id, song_key(r.name) AS key, live_base(r.name) AS base
FROM recording r LEFT JOIN recording_artist a ON a.recording_id = r.id AND a.position = 0;
CREATE INDEX originals ON titles(artist_id, key) WHERE base IS NULL;
CREATE TEMP TABLE redundant AS
SELECT t.id FROM titles t WHERE t.base IS NOT NULL
AND NOT EXISTS (SELECT 1 FROM recording_work WHERE recording_id = t.id)
AND EXISTS (SELECT 1 FROM titles o WHERE o.artist_id = t.artist_id AND o.key = t.base AND o.base IS NULL);

DELETE FROM recording WHERE id IN (SELECT id FROM redundant);
DELETE FROM recording_artist WHERE recording_id IN (SELECT id FROM redundant);
DELETE FROM recording_alias WHERE recording_id IN (SELECT id FROM redundant);
DELETE FROM titles WHERE id IN (SELECT id FROM redundant);
DELETE FROM artist WHERE id NOT IN (SELECT artist_id FROM recording_artist UNION SELECT artist_id FROM work_artist);
DELETE FROM artist_alias WHERE artist_id NOT IN (SELECT id FROM artist);

-- Basis 0 is a recording title or alias, 1 a shortened title, 2 a Work title or alias.
INSERT OR IGNORE INTO title_key
SELECT key, id, 0 FROM titles WHERE key <> ''
UNION ALL SELECT base, id, 1 FROM titles WHERE base IS NOT NULL
UNION ALL SELECT song_key(name), recording_id, 0 FROM recording_alias
UNION ALL SELECT song_key(w.name), l.recording_id, 2 FROM recording_work l JOIN work w ON w.id = l.work_id
UNION ALL SELECT song_key(a.name), l.recording_id, 2 FROM recording_work l JOIN work_alias a USING(work_id);
DELETE FROM title_key WHERE key = '';

INSERT OR IGNORE INTO artist_key
SELECT song_key(name), id FROM artist
UNION ALL SELECT song_key(sort_name), id FROM artist
UNION ALL SELECT song_key(name), artist_id FROM artist_alias
UNION ALL SELECT song_key(credited_as), artist_id FROM recording_artist WHERE credited_as IS NOT NULL;
DELETE FROM artist_key WHERE key = '';
COMMIT;
