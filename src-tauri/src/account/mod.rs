//! The one YouTube account of this install.

pub mod profile;
mod session;
mod store;
mod webview;

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime};

use fermata_core::channels::fetch_account_photo;
use fermata_core::diagnostics::{App, Event};
use fermata_core::queue;
use fermata_core::youtube::Backoff;
use fermata_core::youtube::account::{
    Account as SaveAccount, Answer, Channel, Innertube, Jar, MAX_FILE, Session,
};
use fermata_core::youtube::catalog::Http;
use fermata_core::youtube::catalog::members::SignedIn;
use serde::Serialize;
use specta::Type;
use tauri::ipc::Channel as Events;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::background::Background;
use crate::channels::avatars;
use crate::diagnostics;
use crate::live::Recorder;
use crate::media::{lock, run_blocking};
use session::{Owner, SourceKind, Status};

/// How often the worker looks whether a keep-alive is due or the system slept.
const TICK: Duration = Duration::from_secs(30);
/// A tick this much later than planned goes into the log.
const TICK_GAP: Duration = Duration::from_secs(60);
const SIGN_IN: &str = "youtube-sign-in";

/// The session owner and the windows that follow its status.
pub struct Account {
    pub owner: Owner<webview::Profile, Http>,
    listeners: Arc<Mutex<Vec<Events<AccountDto>>>>,
    /// The channels' profile photos as `data:` URLs, by address. Never written to disk.
    photos: Mutex<HashMap<String, String>>,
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

/// A channel the account can act as. What names it is shown only in the account screen.
#[derive(Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct YoutubeChannelDto {
    name: String,
    handle: Option<String>,
    /// A `data:` URL.
    photo: Option<String>,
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

/// Lets the queue hold saves that need a sign-in until the session changes.
impl queue::Account for Account {
    fn signed_in(&self) -> bool {
        self.owner.snapshot().0 == Status::SignedIn
    }

    fn session(&self) -> u64 {
        self.owner.generation()
    }

    fn sign_in(&self) -> Option<u64> {
        self.owner.sign_in()
    }
}

/// The account as live probes and setlist checks send with it, with the signed-in context's
/// backoff.
pub struct Signing {
    account: Arc<Account>,
    signed_in: Arc<SignedIn>,
}

impl Signing {
    pub fn new(app: &AppHandle) -> Self {
        Self {
            account: app.state::<Arc<Account>>().inner().clone(),
            signed_in: app.state::<Arc<SignedIn>>().inner().clone(),
        }
    }
}

impl SaveAccount for Signing {
    fn session(&self) -> Option<Session> {
        self.account.owner.session()
    }

    fn expired(&self, id: u64) -> bool {
        self.account.owner.expired(id)
    }

    fn backoff(&self) -> &Mutex<Backoff> {
        self.signed_in.backoff()
    }
}

/// Lets the members listing send requests as the chosen channel.
impl Innertube for Account {
    fn signed_in(&self) -> bool {
        self.owner.signed_in()
    }

    fn browse(&self, body: serde_json::Value) -> Answer {
        self.owner.browse(body)
    }
}

impl Account {
    fn dto(&self) -> AccountDto {
        let (status, source) = self.owner.snapshot();
        dto(status, source)
    }

    /// The profile photo of each channel. `None` where it has none or it could not be fetched.
    fn photos(&self, channels: &[Channel]) -> Vec<Option<String>> {
        let missing: Vec<&str> = {
            let kept = lock(&self.photos);
            (channels.iter())
                .filter_map(|channel| channel.photo.as_deref())
                .filter(|url| !kept.contains_key(*url))
                .collect()
        };
        let fetched = avatars(missing.iter().copied().map(Some), fetch_account_photo);
        let mut kept = lock(&self.photos);
        kept.extend(
            (missing.into_iter().zip(fetched))
                .filter_map(|(url, photo)| Some((url.to_owned(), photo?))),
        );
        (channels.iter())
            .map(|channel| kept.get(channel.photo.as_deref()?).cloned())
            .collect()
    }
}

fn dto(status: Status, source: Option<SourceKind>) -> AccountDto {
    AccountDto {
        status: status.into(),
        source: source.map(|source| match source {
            SourceKind::Profile => AccountSourceDto::Profile,
            SourceKind::File => AccountSourceDto::File,
        }),
    }
}

/// Starts the session owner and its worker, which refreshes a stored session at launch, then
/// keeps it alive and refreshes it after the system resumes.
#[cfg_attr(test, expect(dead_code, reason = "only the app starts the account"))]
pub fn start(app: &AppHandle, folder: PathBuf) -> Arc<Account> {
    let store = store::Folder::new(folder);
    let listeners: Arc<Mutex<Vec<Events<AccountDto>>>> = Arc::default();
    let notify = Arc::clone(&listeners);
    let owner = Owner::new(
        store.load(),
        webview::Profile::new(app.clone()),
        Http::default(),
        Box::new(store),
        Box::new(SystemTime::now),
        Box::new({
            let app = app.clone();
            move |status, source| {
                let event = dto(status, source);
                lock(&notify).retain(|listener| listener.send(event.clone()).is_ok());
                // What waits for a sign-in runs again once the session changes.
                if let Some(background) = app.try_state::<Arc<Background>>() {
                    background.wake();
                }
                if let Some(recorder) = app.try_state::<Arc<Recorder>>() {
                    recorder.wake();
                }
            }
        }),
    );
    let account = Arc::new(Account {
        owner,
        listeners,
        photos: Mutex::default(),
    });
    app.manage(Arc::clone(&account));
    let worker = Arc::clone(&account);
    thread::spawn(move || {
        worker.owner.start();
        loop {
            let since = SystemTime::now();
            #[expect(clippy::disallowed_methods, reason = "a periodic timer, not a wait")]
            thread::sleep(TICK);
            // The wall clock moves on while the system sleeps, and the timer does not.
            let late = SystemTime::now()
                .duration_since(since)
                .unwrap_or_default()
                .saturating_sub(TICK);
            if late >= TICK_GAP {
                diagnostics::emit(Event::App(App::TickGap {
                    seconds: late.as_secs(),
                }));
            }
            worker.owner.tick(since, TICK);
        }
    });
    account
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

/// Opens Google's sign-in page on the `youtube` profile, or focuses it, and resolves when the
/// window closes. The window closes itself once YouTube accepts the session, and the status
/// changes to `signedIn`.
#[tauri::command]
#[specta::specta]
pub async fn sign_in(app: AppHandle, account: State<'_, Arc<Account>>) -> Result<(), String> {
    if !account.owner.replaceable() {
        return Err("sign out first".into());
    }
    let window = match app.get_webview_window(SIGN_IN) {
        Some(window) => {
            window.set_focus().map_err(|error| error.to_string())?;
            window
        }
        None => {
            let account = Arc::clone(&account);
            profile::sign_in_window(&app, SIGN_IN)
                .on_page_load(move |window, payload| {
                    if payload.event() != PageLoadEvent::Finished || !webview::landed(payload.url())
                    {
                        return;
                    }
                    let account = Arc::clone(&account);
                    thread::spawn(move || {
                        let active = webview::active(&window);
                        if account.owner.finish_sign_in(&active) == Some(Status::SignedIn) {
                            let _ = window.close();
                        }
                    });
                })
                .build()
                .map_err(|error| error.to_string())?
        }
    };
    let (closed, wait) = mpsc::channel();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            let _ = closed.send(());
        }
    });
    drop(window);
    // The window may have closed before the listener was added.
    if app.get_webview_window(SIGN_IN).is_none() {
        return Ok(());
    }
    run_blocking(move || {
        // Also returns when the window drops the sender without the event.
        let _ = wait.recv();
    })
    .await
}

/// Asks for a Netscape cookie file and signs in with it. `Ok(false)` when nothing was picked.
#[tauri::command]
#[specta::specta]
pub async fn import_cookie_file(
    app: AppHandle,
    account: State<'_, Arc<Account>>,
) -> Result<bool, String> {
    let account = Arc::clone(&account);
    run_blocking(move || {
        if !account.owner.replaceable() {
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
    .await?
}

/// Forgets the session. A session signed in inside the app is deleted from the profile.
#[tauri::command]
#[specta::specta]
pub async fn sign_out(account: State<'_, Arc<Account>>) -> Result<(), String> {
    let account = Arc::clone(&account);
    run_blocking(move || {
        account.owner.sign_out()?;
        lock(&account.photos).clear();
        Ok(())
    })
    .await?
}

/// Refreshes the session and asks YouTube whether it still works.
#[tauri::command]
#[specta::specta]
pub async fn check_account(account: State<'_, Arc<Account>>) -> Result<AccountDto, String> {
    let account = Arc::clone(&account);
    run_blocking(move || {
        account.owner.check_now();
        account.dto()
    })
    .await
}

/// The channels the account can act as. Empty while signed out or when YouTube did not answer.
#[tauri::command]
#[specta::specta]
pub async fn list_youtube_channels(
    account: State<'_, Arc<Account>>,
) -> Result<Vec<YoutubeChannelDto>, String> {
    let account = Arc::clone(&account);
    run_blocking(move || {
        let channels =
            (account.owner.channels()).ok_or("YouTube did not list the channels. Try again")?;
        let photos = account.photos(&channels);
        Ok(channels
            .into_iter()
            .zip(photos)
            .map(|(channel, photo)| YoutubeChannelDto {
                name: channel.name,
                handle: channel.handle,
                photo,
                page_id: channel.page_id,
                selected: channel.selected,
            })
            .collect())
    })
    .await?
}

/// Makes Fermata act as the channel with `page_id`, or the account's own channel for `None`.
#[tauri::command]
#[specta::specta]
pub async fn choose_youtube_channel(
    page_id: Option<String>,
    account: State<'_, Arc<Account>>,
) -> Result<(), String> {
    let account = Arc::clone(&account);
    run_blocking(move || account.owner.choose(page_id.as_deref())).await?
}
