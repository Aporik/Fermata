//! Keeps where the session lives and its channel beside the Workspaces, never in an Archive:
//! `account/account.json`, and an imported cookie file encrypted for the current Windows user
//! in `account/cookies.dpapi`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use fermata_core::youtube::account::Jar;
use serde::{Deserialize, Serialize};

use super::session::{Chosen, Source, Store};
use crate::dpapi;

const ACCOUNT: &str = "account.json";
const COOKIES: &str = "cookies.dpapi";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    source: Kind,
    chosen: Option<Chosen>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Profile,
    File,
}

pub struct Folder(PathBuf);

impl Folder {
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    /// The stored session. A missing or unreadable record means no one is signed in.
    pub fn load(&self) -> Option<(Source, Option<Chosen>)> {
        let saved: Saved = serde_json::from_slice(&fs::read(self.0.join(ACCOUNT)).ok()?).ok()?;
        let source = match saved.source {
            Kind::Profile => Source::Profile,
            Kind::File => {
                let sealed = fs::read(self.0.join(COOKIES)).ok()?;
                Source::File(Jar::parse(&dpapi::unprotect(&sealed, dpapi::COOKIES).ok()?).ok()?)
            }
        };
        Some((source, saved.chosen))
    }
}

impl Store for Folder {
    fn save(&self, source: Option<&Source>, chosen: Option<&Chosen>) -> Result<(), String> {
        self.write(source, chosen)
            .map_err(|error| format!("saving the account failed: {error}"))
    }
}

impl Folder {
    /// Writes the cookie file before the record that names it, and removes it only after the
    /// record no longer does, so a failure never leaves a record without its cookies.
    fn write(&self, source: Option<&Source>, chosen: Option<&Chosen>) -> std::io::Result<()> {
        fs::create_dir_all(&self.0)?;
        let kind = match source {
            None => {
                remove(&self.0.join(ACCOUNT))?;
                return remove(&self.0.join(COOKIES));
            }
            Some(Source::Profile) => Kind::Profile,
            Some(Source::File(jar)) => {
                let sealed = dpapi::protect(jar.to_netscape().as_bytes(), dpapi::COOKIES)?;
                replace(&self.0.join(COOKIES), &sealed)?;
                Kind::File
            }
        };
        let saved = Saved {
            source: kind,
            chosen: chosen.cloned(),
        };
        replace(&self.0.join(ACCOUNT), &serde_json::to_vec_pretty(&saved)?)?;
        if source == Some(&Source::Profile) {
            remove(&self.0.join(COOKIES))?;
        }
        Ok(())
    }
}

/// Writes a sibling file and renames it over `path`, so a crash leaves the old or the new file.
fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let staged = path.with_extension("partial");
    let mut file = fs::File::create(&staged)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&staged, path)
}

fn remove(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use fermata_core::youtube::account::Cookie;

    use super::*;

    fn jar() -> Jar {
        let cookie = |name: &str| Cookie {
            domain: "youtube.com".into(),
            subdomains: true,
            path: "/".into(),
            secure: true,
            http_only: false,
            expires: 4_000_000_000,
            name: name.into(),
            value: "test".into(),
        };
        Jar::new([cookie("LOGIN_INFO"), cookie("SAPISID")])
    }

    #[test]
    fn a_saved_file_session_loads_back_and_sign_out_removes_it() {
        let folder = tempfile::tempdir().unwrap();
        let store = Folder::new(folder.path().join("account"));
        assert!(store.load().is_none());
        let chosen = Chosen {
            page_id: Some("page".into()),
            data_sync_id: Some("page||user".into()),
            switch_path: None,
        };
        store
            .save(Some(&Source::File(jar())), Some(&chosen))
            .unwrap();
        let sealed = fs::read(folder.path().join("account").join(COOKIES)).unwrap();
        assert!(!sealed.windows(10).any(|window| window == b"LOGIN_INFO"));
        assert_eq!(
            store.load(),
            Some((Source::File(jar()), Some(chosen.clone())))
        );

        store.save(Some(&Source::Profile), None).unwrap();
        assert_eq!(store.load(), Some((Source::Profile, None)));
        assert!(!folder.path().join("account").join(COOKIES).exists());

        store.save(None, None).unwrap();
        assert!(store.load().is_none());
    }
}
