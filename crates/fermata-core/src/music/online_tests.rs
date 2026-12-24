use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;

use super::super::{Catalog, Match, match_body};
use super::*;

/// Canned answers by URL. Every request is recorded; an unknown URL fails like a 503.
#[derive(Default)]
struct Fake {
    answers: HashMap<String, String>,
    calls: RefCell<Vec<String>>,
}

impl Fake {
    fn answer(&mut self, url: String, body: serde_json::Value) {
        self.answers.insert(url, body.to_string());
    }
}

impl Transport for Fake {
    fn get(&self, url: &str) -> Result<String, LookupError> {
        self.calls.borrow_mut().push(url.to_owned());
        self.answers
            .get(url)
            .cloned()
            .ok_or(LookupError::Http(ureq::Error::StatusCode(503)))
    }
}

fn query(title: &str, artist: &str) -> Query {
    Query {
        title: title.into(),
        artist: artist.into(),
    }
}

fn credit(artist: Uuid, name: &str) -> serde_json::Value {
    json!([{ "name": name, "joinphrase": "", "artist": { "id": artist, "name": name, "sort-name": name } }])
}

fn performance(
    work: Uuid,
    title: &str,
    attributes: &[&str],
    writer: Option<Uuid>,
) -> serde_json::Value {
    let writers: Vec<_> = writer
        .into_iter()
        .map(|id| json!({ "type": "composer", "target-type": "artist", "artist": { "id": id, "name": "Writer", "sort-name": "Writer" } }))
        .collect();
    json!({
        "type": "performance",
        "target-type": "work",
        "attributes": attributes,
        "work": { "id": work, "title": title, "relations": writers },
    })
}

struct Scene {
    fake: Fake,
    kumo: Uuid,
    work: Uuid,
    studio: Uuid,
}

/// One search for `Kaze / Kumo` whose answers exercise every rule.
fn scene() -> Scene {
    let kumo = Uuid::new_v4();
    let stranger = Uuid::new_v4();
    let writer = Uuid::new_v4();
    let work = Uuid::new_v4();
    let fragment = Uuid::new_v4();
    let ids: Vec<Uuid> = (0..7).map(|_| Uuid::new_v4()).collect();
    let answer = |id: Uuid, title: &str, artist: (Uuid, &str), extra: serde_json::Value| {
        let mut value = json!({ "id": id, "title": title, "length": 201_000, "artist-credit": credit(artist.0, artist.1) });
        if let (Some(value), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            value.extend(extra.clone());
        }
        value
    };
    let none = json!({});
    let mut fake = Fake::default();
    fake.answer(
        search_url(&query("Kaze", "Kumo")),
        json!({ "recordings": [
            answer(ids[0], "Kaze", (kumo, "Kumo"), none.clone()),
            answer(ids[1], "Kaze (Live)", (kumo, "Kumo"), none.clone()),
            answer(ids[2], "Kaze", (kumo, "Kumo"), json!({ "video": true })),
            answer(ids[3], "Other", (kumo, "Kumo"), none.clone()),
            answer(ids[4], "Kaze", (stranger, "Stranger"), none.clone()),
            answer(ids[5], "Kaze", (kumo, "Kumo"), none.clone()),
            answer(ids[6], "Kaze", (kumo, "Kumo"), none.clone()),
        ]}),
    );
    let relations = |relations: serde_json::Value| json!({ "relations": relations });
    let lookups = [
        (
            0,
            "Kaze",
            relations(json!([performance(work, "Kaze", &[], Some(writer))])),
        ),
        (
            1,
            "Kaze (Live)",
            relations(json!([performance(work, "Kaze", &["live"], None)])),
        ),
        (
            5,
            "Kaze",
            relations(json!([performance(work, "Kaze", &["instrumental"], None)])),
        ),
        (
            6,
            "Kaze",
            relations(json!([performance(fragment, "Medley", &["partial"], None)])),
        ),
    ];
    for (i, title, extra) in lookups {
        fake.answer(
            lookup_url(ids[i]),
            answer(ids[i], title, (kumo, "Kumo"), extra),
        );
    }
    fake.answer(
        search_url(&query("Nothing", "Nobody")),
        json!({ "recordings": [] }),
    );
    Scene {
        fake,
        kumo,
        work,
        studio: ids[0],
    }
}

fn cache() -> (tempfile::TempDir, Cache) {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::open(&dir.path().join("musicbrainz.sqlite")).unwrap();
    (dir, cache)
}

fn answers(cached: usize, complete: bool) -> Answers {
    Answers { cached, complete }
}

#[test]
fn a_pass_verifies_answers_and_caches_hits_and_misses() {
    let scene = scene();
    let (_dir, cache) = cache();
    let queries = [
        query("Kaze", "Kumo"),
        query("Nothing", "Nobody"),
        query("Kaze", "Kumo"),
    ];
    let (_, empty) = cache.layer().unwrap();
    assert_eq!(
        cache.pass(&scene.fake, &queries[1..2], &|| true).unwrap(),
        answers(1, true)
    );
    // A cached miss matches nothing, so the stamp, and every derived setlist line, stays.
    assert_eq!(cache.layer().unwrap().1, empty);
    assert_eq!(
        cache.pass(&scene.fake, &queries, &|| true).unwrap(),
        answers(1, true)
    );
    assert_ne!(cache.layer().unwrap().1, empty);
    // The miss's search, then a search and lookups for the four answers whose title and artist
    // match.
    assert_eq!(scene.fake.calls.borrow().len(), 6);
    assert_eq!(
        cache.pass(&scene.fake, &queries, &|| true).unwrap(),
        answers(0, true)
    );
    assert_eq!(scene.fake.calls.borrow().len(), 6);

    let (layer, _) = cache.layer().unwrap();
    let Match::Song { link, length, .. } = match_body("Kaze / Kumo", &layer).unwrap() else {
        panic!("expected a cached song");
    };
    assert_eq!(
        (link.id, link.recording, length),
        (scene.work.to_string(), Some(scene.studio), Some(201_000))
    );
    // The writer confirms the artist too, and nothing else was kept.
    assert!(matches!(
        match_body("Kaze / Writer", &layer).unwrap(),
        Match::Song { .. }
    ));
    let kept: Vec<_> = layer
        .titles("kaze")
        .unwrap()
        .into_iter()
        .map(|h| h.recording.mbid)
        .collect();
    assert_eq!(kept, vec![scene.studio]);
    assert_eq!(layer.artists("kumo").unwrap(), BTreeSet::from([scene.kumo]));
}

#[test]
fn background_passes_need_automation() {
    let scene = scene();
    let (_dir, cache) = cache();
    let queries = [query("Kaze", "Kumo")];
    assert_eq!(
        cache.pass(&scene.fake, &queries, &|| false).unwrap(),
        answers(0, false)
    );
    assert!(scene.fake.calls.borrow().is_empty());
    // Turning automation off mid-pass stops before the next query.
    let queries = [query("Nothing", "Nobody"), query("Kaze", "Kumo")];
    let automation = std::cell::Cell::new(true);
    let allowed = || automation.replace(false);
    assert_eq!(
        cache.pass(&scene.fake, &queries, &allowed).unwrap(),
        answers(1, false)
    );
    assert_eq!(scene.fake.calls.borrow().len(), 1);
    // Turning it off after a search sends none of its lookups and leaves the query uncached.
    let queries = [query("Kaze", "Kumo")];
    automation.set(true);
    assert_eq!(
        cache.pass(&scene.fake, &queries, &allowed).unwrap(),
        answers(0, false)
    );
    assert_eq!(scene.fake.calls.borrow().len(), 2);
    assert!(!cache.contains(&queries[0].key().unwrap()).unwrap());
}

#[test]
fn the_first_error_ends_the_pass_and_keeps_earlier_answers() {
    let scene = scene();
    let (_dir, cache) = cache();
    let queries = [
        query("Nothing", "Nobody"),
        query("Down", "Server"),
        query("Kaze", "Kumo"),
    ];
    assert!(matches!(
        cache.pass(&scene.fake, &queries, &|| true),
        Err(LookupError::Http(ureq::Error::StatusCode(503)))
    ));
    assert_eq!(scene.fake.calls.borrow().len(), 2);
    // The next pass skips the cached miss and retries the rest.
    assert!(cache.pass(&scene.fake, &queries, &|| true).is_err());
    assert_eq!(scene.fake.calls.borrow()[2..], [search_url(&queries[1])]);
}

#[test]
fn a_cache_from_other_rules_starts_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("musicbrainz.sqlite");
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE query(key TEXT PRIMARY KEY, found TEXT NOT NULL) STRICT;
             INSERT INTO query VALUES ('old', '[]'); PRAGMA user_version = 0;",
        )
        .unwrap();
    }
    let cache = Cache::open(&path).unwrap();
    assert!(!cache.contains("old").unwrap());
    cache.put("kept", &[]).unwrap();
    drop(cache);
    assert!(Cache::open(&path).unwrap().contains("kept").unwrap());
}

#[test]
fn requests_name_fermata_and_escape_the_query() {
    assert_eq!(
        user_agent(),
        format!(
            "Fermata/{} ( https://github.com/Aporik/Fermata )",
            env!("CARGO_PKG_VERSION")
        )
    );
    assert_eq!(
        search_url(&query(" Say \"Hi\" ", "A\\B & 子")),
        "https://musicbrainz.org/ws/2/recording?query=recording%3A%22Say%20%5C%22Hi%5C%22%22%20AND%20\
         artist%3A%22A%5C%5CB%20%26%20%E5%AD%90%22&limit=10&fmt=json"
    );
    assert_eq!(query("Title", "♪").key(), None);
}

#[test]
fn the_pacer_spaces_calls_across_threads() {
    let pacer = Arc::new(Pacer::new(Duration::from_millis(60)));
    let spans: Vec<(Instant, Instant)> = (0..3)
        .map(|_| {
            let pacer = Arc::clone(&pacer);
            std::thread::spawn(move || pacer.run(|| (Instant::now(), Instant::now())))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    let mut spans = spans;
    spans.sort();
    for pair in spans.windows(2) {
        assert!(pair[1].0.duration_since(pair[0].1) >= Duration::from_millis(60));
    }
}

#[test]
fn a_damaged_cache_file_starts_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("musicbrainz.sqlite");
    std::fs::write(
        &path,
        b"not a database, but long enough to look like a header....",
    )
    .unwrap();
    let cache = Cache::open(&path).unwrap();
    cache.put("kept", &[]).unwrap();
    assert!(cache.contains("kept").unwrap());
}

#[test]
fn a_panicking_call_still_counts_for_pacing() {
    let pacer = Pacer::new(Duration::from_millis(60));
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pacer.run(|| panic!("request failed"))
    }));
    assert!(panicked.is_err());
    let before = Instant::now();
    pacer.run(|| ());
    assert!(before.elapsed() >= Duration::from_millis(50));
}
