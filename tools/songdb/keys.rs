//! Generate the on-demand search keys with the app's Rust and ICU versions.
use fermata_core::music::{key, live_base};
use rusqlite::{Connection, Result, functions::FunctionFlags};

fn index(db: &Connection) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    db.create_scalar_function("song_key", 1, flags, |args| {
        Ok(key(args.get_raw(0).as_str()?))
    })?;
    db.create_scalar_function("live_base", 1, flags, |args| {
        Ok(live_base(args.get_raw(0).as_str()?))
    })?;
    db.execute_batch(include_str!("keys.sql"))
}

fn main() -> Result<()> {
    let db = Connection::open(std::env::args_os().nth(1).expect("song database path"))?;
    index(&db)
}
