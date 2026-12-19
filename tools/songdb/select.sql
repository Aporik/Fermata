-- Japan and its sub-areas. A "part of" link goes from container to member.
CREATE TEMP TABLE japan AS
WITH RECURSIVE areas(id) AS (
    SELECT id FROM area WHERE gid = '2db42837-c832-3c27-b4a3-08198f75693c'
    UNION
    SELECT l.entity1 FROM areas
    JOIN l_area_area l ON l.entity0 = areas.id
    JOIN link k ON k.id = l.link
    JOIN link_type t ON t.id = k.link_type AND t.name = 'part of'
)
SELECT id FROM areas;

CREATE TEMP TABLE candidates AS
WITH credits AS (
    SELECT DISTINCT c.artist_credit FROM artist_credit_name c
    JOIN artist a ON a.id = c.artist
    WHERE a.area IN (SELECT id FROM japan) OR a.begin_area IN (SELECT id FROM japan)
), repeated AS (
    SELECT t.recording FROM track t
    JOIN medium m ON m.id = t.medium
    JOIN release r ON r.id = m.release
    GROUP BY t.recording HAVING count(DISTINCT r.release_group) >= 2
), chosen AS (
    SELECT id FROM recording WHERE gid IN (SELECT gid FROM stats)
    UNION
    SELECT new_id FROM recording_gid_redirect WHERE gid IN (SELECT gid FROM stats)
)
SELECT id FROM recording WHERE NOT video AND (
    id IN (SELECT id FROM chosen) OR (
        artist_credit IN (SELECT artist_credit FROM credits) AND
        (id IN (SELECT recording FROM repeated) OR id IN (SELECT recording FROM isrc))
    )
);

-- Filter individual performances before combining multiple links to one Work.
CREATE TEMP TABLE performances AS
SELECT p.entity0 AS recording, p.entity1 AS work,
       bool_or(t.name IN ('instrumental', 'karaoke')) AS excluded,
       bool_or(t.name IN ('partial', 'medley')) AS fragment,
       coalesce(bool_or(t.name = 'live'), false) AS live,
       coalesce(bool_or(t.name = 'cover'), false) AS cover
FROM l_recording_work p
JOIN candidates c ON c.id = p.entity0
JOIN link k ON k.id = p.link
JOIN link_type lt ON lt.id = k.link_type AND lt.name = 'performance'
LEFT JOIN link_attribute a ON a.link = p.link
LEFT JOIN link_attribute_type t ON t.id = a.attribute_type
GROUP BY p.id, p.entity0, p.entity1;

CREATE TEMP TABLE valid AS
SELECT recording, work, bool_and(live) AS live, bool_and(cover) AS cover
FROM performances WHERE fragment IS NOT TRUE
AND recording NOT IN (SELECT recording FROM performances WHERE excluded)
GROUP BY recording, work;

CREATE TEMP TABLE selected AS
SELECT id FROM candidates WHERE id NOT IN (SELECT recording FROM performances)
UNION
SELECT recording FROM valid GROUP BY recording
HAVING NOT bool_and(live) OR NOT bool_or(work IN (SELECT work FROM valid WHERE NOT live));

CREATE TEMP TABLE links AS
SELECT * FROM valid WHERE recording IN (SELECT id FROM selected);

CREATE TEMP TABLE works AS SELECT DISTINCT work AS id FROM links;

CREATE TEMP TABLE writers AS
SELECT DISTINCT l.entity1 AS work, l.entity0 AS artist
FROM l_artist_work l JOIN works w ON w.id = l.entity1
JOIN link k ON k.id = l.link JOIN link_type t ON t.id = k.link_type
WHERE t.name IN ('composer', 'lyricist', 'writer');

CREATE TEMP TABLE credits AS
SELECT r.id AS recording, c.position, c.artist,
       CASE WHEN c.name <> a.name THEN c.name END AS credited_as
FROM selected s JOIN recording r USING (id)
JOIN artist_credit_name c ON c.artist_credit = r.artist_credit
JOIN artist a ON a.id = c.artist;

CREATE TEMP TABLE artists AS
SELECT artist AS id FROM credits UNION SELECT artist FROM writers;
