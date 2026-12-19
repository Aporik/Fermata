//! A small synthetic song database built with the shipped schema and key script.

use std::collections::HashMap;

use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;
use tempfile::TempDir;
use uuid::Uuid;

use super::{Entity, Installed, key, live_base};

pub struct Credit<'a> {
    pub artist: Uuid,
    pub credited_as: Option<&'a str>,
}

pub struct Link {
    pub work: Uuid,
    pub cover: bool,
    pub live: bool,
}

impl Link {
    pub fn of(work: Uuid) -> Self {
        Self {
            work,
            cover: false,
            live: false,
        }
    }
}

pub struct Db {
    db: Connection,
    ids: HashMap<Uuid, i64>,
    next: i64,
}

impl Db {
    pub fn new() -> Self {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../../../../tools/songdb/schema.sql"))
            .unwrap();
        db.execute(
            "INSERT INTO meta VALUES (2026010100000001, 20260101000000)",
            [],
        )
        .unwrap();
        Self {
            db,
            ids: HashMap::new(),
            next: 1,
        }
    }

    fn id(&mut self, mbid: Uuid) -> i64 {
        let id = self.next;
        self.next += 1;
        self.ids.insert(mbid, id);
        id
    }

    pub fn artist(&mut self, name: &str, aliases: &[&str]) -> Uuid {
        let mbid = Uuid::new_v4();
        let id = self.id(mbid);
        self.db
            .execute(
                "INSERT INTO artist VALUES (?1, ?2, ?3, ?3)",
                (id, mbid.as_bytes(), name),
            )
            .unwrap();
        for alias in aliases {
            self.db
                .execute("INSERT INTO artist_alias VALUES (?1, ?2)", (id, alias))
                .unwrap();
        }
        mbid
    }

    pub fn work(&mut self, name: &str, writers: &[Uuid]) -> Uuid {
        let mbid = Uuid::new_v4();
        let id = self.id(mbid);
        self.db
            .execute(
                "INSERT INTO work VALUES (?1, ?2, ?3)",
                (id, mbid.as_bytes(), name),
            )
            .unwrap();
        for writer in writers {
            self.db
                .execute(
                    "INSERT INTO work_artist VALUES (?1, ?2)",
                    (id, self.ids[writer]),
                )
                .unwrap();
        }
        mbid
    }

    pub fn recording(
        &mut self,
        name: &str,
        credit: &str,
        artists: &[Credit],
        length: Option<u32>,
        links: &[Link],
    ) -> Uuid {
        let mbid = Uuid::new_v4();
        let id = self.id(mbid);
        self.db
            .execute(
                "INSERT INTO recording VALUES (?1, ?2, ?3, ?4, ?5)",
                (id, mbid.as_bytes(), name, credit, length),
            )
            .unwrap();
        for (position, artist) in artists.iter().enumerate() {
            self.db
                .execute(
                    "INSERT INTO recording_artist VALUES (?1, ?2, ?3, ?4)",
                    (
                        id,
                        position as i64,
                        self.ids[&artist.artist],
                        artist.credited_as,
                    ),
                )
                .unwrap();
        }
        for link in links {
            self.db
                .execute(
                    "INSERT INTO recording_work VALUES (?1, ?2, ?3, ?4)",
                    (id, self.ids[&link.work], link.cover, link.live),
                )
                .unwrap();
        }
        mbid
    }

    /// A recording credited to one artist as named.
    pub fn simple(&mut self, name: &str, artist: (Uuid, &str), links: &[Link]) -> Uuid {
        self.recording(
            name,
            artist.1,
            &[Credit {
                artist: artist.0,
                credited_as: None,
            }],
            Some(200_000),
            links,
        )
    }

    /// Lists `old` as merged into or redirected to `new`, as the build does for an MBID that an
    /// earlier database shipped.
    pub fn redirect(&mut self, kind: Entity, old: Uuid, new: Uuid) {
        self.db
            .execute(
                "INSERT INTO redirect VALUES (?1, ?2, ?3)",
                (kind.name(), old.as_bytes(), new.as_bytes()),
            )
            .unwrap();
    }

    /// Run the build's key script and open the result as the installed catalog.
    pub fn install(self) -> (TempDir, Installed) {
        let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
        self.db
            .create_scalar_function("song_key", 1, flags, |args| {
                Ok(key(args.get_raw(0).as_str()?))
            })
            .unwrap();
        self.db
            .create_scalar_function("live_base", 1, flags, |args| {
                Ok(live_base(args.get_raw(0).as_str()?))
            })
            .unwrap();
        self.db
            .execute_batch(include_str!("../../../../tools/songdb/keys.sql"))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("songdb.sqlite");
        self.db
            .execute("VACUUM INTO ?1", [path.to_str().unwrap()])
            .unwrap();
        let installed = Installed::open(&path).unwrap();
        (dir, installed)
    }
}
