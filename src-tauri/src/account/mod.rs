//! The one YouTube account of this install.

mod dpapi;
pub mod profile;
pub mod session;
#[cfg(all(debug_assertions, not(test)))]
pub mod spike;
mod store;
mod webview;

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use fermata_core::youtube::account::{Jar, MAX_FILE};
use fermata_core::youtube::catalog::Http;
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel as Events;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::media::lock;
use session::{Owner, Source, Status};

/// How often the worker looks whether a keep-alive is due or the system slept.
const TICK: Duration = Duration::from_secs(30);
const SIGN_IN: &str = "youtube-sign-in";

pub type Session = Owner<webview::Profile, Http>;

/// The session owner and the windows that follow its status.
pub struct Account {
    pub owner: Session,
    listeners: Arc<Mutex<Vec<Events<AccountDto>>>>,
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AccountStatusDto {
    SignedOut,
    Expired,
    SignedIn,
    Unknown,
}

#[derive(Clone, Copy, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AccountSourceDto {
    /// Signed in inside the app.
    Profile,
    /// An imported cookie file.
    File,
}

#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AccountDto {
    status: AccountStatusDto,
    source: Option<AccountSourceDto>,
}

/// A channel the account can act as. Its name is shown only in the account screen.
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct YoutubeChannelDto {
    name: String,
    /// `None` for the Google account's own channel.
    page_id: Option<String>,
    selected: bool,
}

impl From<Status> for AccountStatusDto {
    fn from(status: Status) -> Self {
        match status {
            Status::SignedOut => Self::SignedOut,
            Status::Expired => Self::Expired,
            Status::SignedIn => Self::SignedIn,
            Status::Unknown => Self::Unknown,
        }
    }
}

impl Account {
    fn dto(&self) -> AccountDto {
        dto(self.owner.status(), self.owner.source().as_ref())
    }
}

fn dto(status: Status, source: Option<&Source>) -> AccountDto {
    AccountDto {
        status: status.into(),
        source: source.map(|source| match source {
            Source::Profile => AccountSourceDto::Profile,
            Source::File(_) => AccountSourceDto::File,
        }),
    }
}

/// Starts the session owner and its worker, which refreshes a stored session at launch, then
/// keeps it alive and refreshes it after the system resumes.
#[cfg_attr(test, expect(dead_code, reason = "only the app starts the account"))]
pub fn start(app: &AppHandle, folder: PathBuf) {
    let store = store::Folder::new(folder);
    let listeners: Arc<Mutex<Vec<Events<AccountDto>>>> = Arc::default();
    let notify = Arc::clone(&listeners);
    let reader = app.clone();
    let owner = Owner::new(
        store.load(),
        webview::Profile::new(app.clone()),
        Http::default(),
        Box::new(store),
        Box::new(SystemTime::now),
        Box::new(move |status| {
            let source = reader
                .try_state::<Arc<Account>>()
                .and_then(|account| account.owner.source());
            let event = dto(status, source.as_ref());
            lock(&notify).retain(|listener| listener.send(event.clone()).is_ok());
        }),
    );
    let account = Arc::new(Account { owner, listeners });
    app.manage(Arc::clone(&account));
    thread::spawn(move || {
        account.owner.start();
        loop {
            let since = SystemTime::now();
            #[expect(clippy::disallowed_methods, reason = "a periodic timer, not a wait")]
            thread::sleep(TICK);
            account.owner.tick(since, TICK);
        }
    });
}

#[tauri::command]
#[specta::specta]
pub fn account_status(account: State<'_, Arc<Account>>) -> Result<AccountDto, String> {
    Ok(account.dto())
}

/// Sends the account every time its status changes.
#[tauri::command]
#[specta::specta]
pub fn subscribe_account_events(
    on_event: Events<AccountDto>,
    account: State<'_, Arc<Account>>,
) -> Result<(), String> {
    lock(&account.listeners).push(on_event);
    Ok(())
}

/// Opens Google's sign-in page on the `youtube` profile. The window closes itself once YouTube
/// accepts the session, and the status changes to `signedIn`.
#[tauri::command]
#[specta::specta]
pub async fn sign_in(app: AppHandle, account: State<'_, Arc<Account>>) -> Result<(), String> {
    if account.owner.source().is_some() {
        return Err("sign out first".into());
    }
    if let Some(window) = app.get_webview_window(SIGN_IN) {
        return window.set_focus().map_err(|error| error.to_string());
    }
    let account = Arc::clone(&account);
    profile::sign_in_window(&app, SIGN_IN)
        .on_page_load(move |window, payload| {
            if payload.event() != PageLoadEvent::Finished || !profile::is_youtube(payload.url()) {
                return;
            }
            let account = Arc::clone(&account);
            thread::spawn(move || {
                let active = webview::active(&window);
                if account.owner.finish_sign_in(&active) == Status::SignedIn {
                    let _ = window.close();
                }
            });
        })
        .build()
        .map(drop)
        .map_err(|error| error.to_string())
}

/// Asks for a Netscape cookie file and signs in with it. `Ok(false)` when nothing was picked.
#[tauri::command]
#[specta::specta]
pub async fn import_cookie_file(
    app: AppHandle,
    account: State<'_, Arc<Account>>,
) -> Result<bool, String> {
    let account = Arc::clone(&account);
    tauri::async_runtime::spawn_blocking(move || {
        if account.owner.source().is_some() {
            return Err("sign out before importing a cookie file".to_owned());
        }
        let Some(path) = app
            .dialog()
            .file()
            .add_filter("Cookie file", &["txt"])
            .blocking_pick_file()
            .and_then(|path| path.into_path().ok())
        else {
            return Ok(false);
        };
        let mut bytes = Vec::new();
        fs::File::open(&path)
            .and_then(|file| {
                file.take(u64::try_from(MAX_FILE + 1).expect("4 MiB fits"))
                    .read_to_end(&mut bytes)
            })
            .map_err(|error| format!("reading the cookie file failed: {error}"))?;
        let jar = Jar::parse(&bytes).map_err(|error| error.to_string())?;
        account
            .owner
            .import(jar)
            .map_err(|error| error.to_string())?;
        Ok(true)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Forgets the session. A session signed in inside the app is deleted from the profile.
#[tauri::command]
#[specta::specta]
pub async fn sign_out(account: State<'_, Arc<Account>>) -> Result<(), String> {
    let account = Arc::clone(&account);
    tauri::async_runtime::spawn_blocking(move || account.owner.sign_out())
        .await
        .map_err(|error| error.to_string())?
}

/// Refreshes the session and asks YouTube whether it still works.
#[tauri::command]
#[specta::specta]
pub async fn check_account(account: State<'_, Arc<Account>>) -> Result<AccountDto, String> {
    let account = Arc::clone(&account);
    tauri::async_runtime::spawn_blocking(move || {
        account.owner.check_now();
        account.dto()
    })
    .await
    .map_err(|error| error.to_string())
}

/// The channels the account can act as. Empty while signed out or when YouTube did not answer.
#[tauri::command]
#[specta::specta]
pub async fn list_youtube_channels(
    account: State<'_, Arc<Account>>,
) -> Result<Vec<YoutubeChannelDto>, String> {
    let account = Arc::clone(&account);
    tauri::async_runtime::spawn_blocking(move || {
        account
            .owner
            .channels()
            .ok_or_else(|| "YouTube did not list the channels. Try again".to_owned())
            .map(|list| {
                list.into_iter()
                    .map(|channel| YoutubeChannelDto {
                        name: channel.name,
                        page_id: channel.page_id,
                        selected: channel.selected,
                    })
                    .collect()
            })
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Makes Fermata act as the channel with `page_id`, or the account's own channel for `None`.
#[tauri::command]
#[specta::specta]
pub async fn choose_youtube_channel(
    page_id: Option<String>,
    account: State<'_, Arc<Account>>,
) -> Result<(), String> {
    let account = Arc::clone(&account);
    tauri::async_runtime::spawn_blocking(move || {
        let list = account
            .owner
            .channels()
            .ok_or("YouTube did not list the channels. Try again")?;
        let channel = list
            .iter()
            .find(|channel| channel.page_id == page_id)
            .ok_or("the account no longer has that channel")?;
        account.owner.choose(channel)
    })
    .await
    .map_err(|error| error.to_string())?
}
