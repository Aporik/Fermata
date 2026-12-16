//! The one owner of the account's session. Every refresh runs under one lock, and every result is
//! stamped with the generation it started from, so a late result never replaces a newer state.
//!
//! The generation grows when the person signs in, imports, or signs out, and after every refresh
//! that completes. Cookies handed to a save carry the generation they were read at. An expiry
//! signal from cookies older than the last refresh folds into that refresh.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use fermata_core::youtube::account::check::{Client, check};
use fermata_core::youtube::account::{Jar, Session, Verdict};

/// How often a hidden page refreshes a signed-in profile.
pub const KEEP_ALIVE: Duration = Duration::from_secs(50 * 60);
/// A save refreshes the profile first when its last page is older than this, since the
/// device-bound `__Secure-*PSIDRTS` cookies last 10 minutes.
const FRESH_FOR_SAVE: Duration = Duration::from_secs(5 * 60);
/// After a refresh caused by an expiry signal, the next signal signs out without a refresh.
const SIGNAL_WINDOW: Duration = Duration::from_secs(10 * 60);
/// A wall-clock gap this much longer than the tick means the system slept.
const SLEPT: Duration = Duration::from_secs(60);
/// The longest a save waits for a resume refresh.
const RESUME_WAIT: Duration = Duration::from_secs(30);

/// Where the session lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The `youtube` WebView2 profile, signed in inside the app.
    Profile,
    /// An imported cookie file, kept encrypted.
    File(Jar),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    SignedOut,
    /// The last check confirmed that the session stopped working.
    Expired,
    SignedIn,
    /// Not checked since launch, or YouTube could not be reached.
    Unknown,
}

/// The `youtube` profile, as the owner uses it.
pub trait Browser: Send + Sync {
    /// Loads a YouTube page in the hidden window, so YouTube's own scripts refresh the cookies.
    /// Returns whether a page finished loading.
    fn load_page(&self) -> bool;
    /// The profile's youtube.com cookies, or `None` when they could not be read.
    fn cookies(&self) -> Option<Jar>;
    /// Deletes everything the profile holds. Returns whether no sign-in cookie is left.
    fn clear(&self) -> bool;
}

/// Saves where the session lives, so it survives a restart.
pub trait Store: Send + Sync {
    fn save(&self, source: Option<&Source>) -> Result<(), String>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Scheduled, or before a save.
    KeepAlive,
    /// After the system resumed, or at launch.
    Resume,
    /// yt-dlp said the cookies stopped working.
    Signal,
    /// The person asked.
    Check,
}

struct State {
    source: Option<Source>,
    status: Status,
    generation: u64,
    /// While true, saves wait for their cookies and no expiry is reported.
    resuming: bool,
    /// When a hidden page last finished loading.
    page: Option<SystemTime>,
    /// When a refresh caused by a signal last confirmed the session.
    confirmed: Option<SystemTime>,
}

pub struct Owner<B, C> {
    browser: B,
    client: C,
    store: Box<dyn Store>,
    now: Box<dyn Fn() -> SystemTime + Send + Sync>,
    on_change: Box<dyn Fn(Status) + Send + Sync>,
    state: Mutex<State>,
    resumed: Condvar,
    /// Held for the whole of each refresh, sign-in, and sign-out.
    refreshing: Mutex<()>,
}

impl<B: Browser, C: Client + Send + Sync> Owner<B, C> {
    pub fn new(
        source: Option<Source>,
        browser: B,
        client: C,
        store: Box<dyn Store>,
        now: Box<dyn Fn() -> SystemTime + Send + Sync>,
        on_change: Box<dyn Fn(Status) + Send + Sync>,
    ) -> Self {
        let status = if source.is_some() {
            Status::Unknown
        } else {
            Status::SignedOut
        };
        Self {
            browser,
            client,
            store,
            now,
            on_change,
            state: Mutex::new(State {
                resuming: source == Some(Source::Profile),
                source,
                status,
                generation: 1,
                page: None,
                confirmed: None,
            }),
            resumed: Condvar::new(),
            refreshing: Mutex::new(()),
        }
    }

    pub fn status(&self) -> Status {
        self.lock().status
    }

    pub fn is_file(&self) -> bool {
        matches!(self.lock().source, Some(Source::File(_)))
    }

    /// Refreshes before anything else uses a stored session. Saves wait for it.
    pub fn start(&self) {
        let profile = self.lock().source == Some(Source::Profile);
        if profile {
            self.refresh(Kind::Resume, None);
        } else if self.lock().source.is_some() {
            self.refresh(Kind::Check, None);
        }
    }

    /// Runs the keep-alive when it is due, and a resume refresh when the wall clock jumped
    /// further than `elapsed`, the time since the last tick.
    pub fn tick(&self, since: SystemTime, elapsed: Duration) {
        let now = (self.now)();
        let slept = now
            .duration_since(since)
            .is_ok_and(|gap| gap > elapsed + SLEPT);
        let (profile, due) = {
            let state = self.lock();
            let due = state
                .page
                .is_none_or(|page| now.duration_since(page).unwrap_or_default() >= KEEP_ALIVE);
            (state.source == Some(Source::Profile), due)
        };
        if !profile {
            return;
        }
        if slept {
            self.lock().resuming = true;
            self.refresh(Kind::Resume, None);
        } else if due {
            self.refresh(Kind::KeepAlive, None);
        }
    }

    /// The person asked to check the account now.
    pub fn check_now(&self) -> Status {
        if self.lock().source.is_some() {
            self.refresh(Kind::Check, None);
        }
        self.status()
    }

    /// Cookies for one save, or `None` while no one is signed in. Waits for a resume refresh,
    /// and refreshes a profile whose last page is too old for its device-bound cookies.
    pub fn session(&self) -> Option<Session> {
        {
            let state = self.lock();
            let (state, _) = self
                .resumed
                .wait_timeout_while(state, RESUME_WAIT, |state| state.resuming)
                .expect("account lock poisoned");
            if state.status != Status::SignedIn && state.status != Status::Unknown {
                return None;
            }
        }
        let stale = self.lock().page.is_none_or(|page| {
            (self.now)().duration_since(page).unwrap_or_default() >= FRESH_FOR_SAVE
        });
        if stale && self.lock().source == Some(Source::Profile) {
            self.refresh(Kind::KeepAlive, None);
        }
        let (source, generation) = {
            let state = self.lock();
            if state.status != Status::SignedIn && state.status != Status::Unknown {
                return None;
            }
            (state.source.clone()?, state.generation)
        };
        let jar = match source {
            Source::File(jar) => jar,
            Source::Profile => self.browser.cookies()?,
        };
        jar.signed_in().then_some(Session {
            id: generation,
            jar,
        })
    }

    /// yt-dlp said the cookies of generation `id` stopped working. Signals from cookies older
    /// than the last refresh fold into it. Otherwise the session refreshes once, and a later
    /// signal within 10 minutes of that refresh signs out without another one. Returns whether
    /// the account is still signed in.
    pub fn expired(&self, id: u64) -> bool {
        let _refreshing = lock(&self.refreshing);
        let (current, recent) = {
            let state = self.lock();
            let recent = state.confirmed.is_some_and(|confirmed| {
                (self.now)().duration_since(confirmed).unwrap_or_default() < SIGNAL_WINDOW
            });
            (state.generation, recent)
        };
        if id != current {
            return self.status() == Status::SignedIn;
        }
        if recent {
            self.apply(current, Verdict::SignedOut, Kind::Signal);
            return false;
        }
        self.refresh_locked(Kind::Signal);
        self.status() == Status::SignedIn
    }

    /// The sign-in window reached YouTube. Signs in when the profile's session checks out.
    pub fn finish_sign_in(&self) -> Status {
        let _refreshing = lock(&self.refreshing);
        if self.lock().source.is_some() {
            return self.status();
        }
        let Some(jar) = self.browser.cookies() else {
            return Status::Unknown;
        };
        let verdict = check(&jar, &self.client);
        if verdict != Verdict::SignedIn {
            return if verdict == Verdict::Unknown {
                Status::Unknown
            } else {
                Status::SignedOut
            };
        }
        if self.store.save(Some(&Source::Profile)).is_err() {
            return Status::Unknown;
        }
        let now = (self.now)();
        self.set(|state| {
            state.source = Some(Source::Profile);
            state.status = Status::SignedIn;
            state.page = Some(now);
            state.confirmed = None;
        });
        Status::SignedIn
    }

    /// Stores a cookie file once its session checks out. Refused while signed in.
    pub fn import(&self, jar: Jar) -> Result<(), ImportError> {
        let _refreshing = lock(&self.refreshing);
        if matches!(self.status(), Status::SignedIn | Status::Unknown) {
            return Err(ImportError::SignedIn);
        }
        match check(&jar, &self.client) {
            Verdict::SignedIn => {}
            Verdict::SignedOut => return Err(ImportError::NotSignedIn),
            Verdict::Unknown => return Err(ImportError::Unreachable),
        }
        let source = Source::File(jar);
        self.store.save(Some(&source)).map_err(ImportError::Store)?;
        self.set(|state| {
            state.source = Some(source);
            state.status = Status::SignedIn;
            state.confirmed = None;
        });
        Ok(())
    }

    /// Forgets the session. A profile session is deleted from the profile first, and stays
    /// when that fails.
    pub fn sign_out(&self) -> Result<(), String> {
        let _refreshing = lock(&self.refreshing);
        if self.lock().source == Some(Source::Profile) && !self.browser.clear() {
            return Err("the YouTube profile still holds a sign-in. Try again".into());
        }
        self.store.save(None)?;
        self.set(|state| {
            state.source = None;
            state.status = Status::SignedOut;
            state.page = None;
            state.confirmed = None;
            state.resuming = false;
        });
        Ok(())
    }

    fn refresh(&self, kind: Kind, _: Option<()>) {
        let _refreshing = lock(&self.refreshing);
        self.refresh_locked(kind);
    }

    /// Loads a page in the profile when it holds the session, then checks the account.
    fn refresh_locked(&self, kind: Kind) {
        let (source, generation, page) = {
            let state = self.lock();
            (state.source.clone(), state.generation, state.page)
        };
        let fresh = page.is_some_and(|page| {
            (self.now)().duration_since(page).unwrap_or_default() < FRESH_FOR_SAVE
        });
        let verdict = match source {
            None => Verdict::Unknown,
            Some(Source::File(jar)) => check(&jar, &self.client),
            // Saves that waited for one refresh do not start another.
            Some(Source::Profile) if kind == Kind::KeepAlive && fresh => return,
            Some(Source::Profile) => {
                if self.browser.load_page() {
                    let now = (self.now)();
                    self.set_if(generation, |state| state.page = Some(now));
                }
                self.browser
                    .cookies()
                    .map_or(Verdict::Unknown, |jar| check(&jar, &self.client))
            }
        };
        self.apply(generation, verdict, kind);
    }

    /// Applies a verdict only to the generation it was reached for.
    fn apply(&self, generation: u64, verdict: Verdict, kind: Kind) {
        let now = (self.now)();
        let mut state = self.lock();
        if state.generation != generation || state.source.is_none() {
            return;
        }
        let before = state.status;
        match verdict {
            Verdict::SignedIn => {
                state.status = Status::SignedIn;
                if kind == Kind::Signal {
                    state.confirmed = Some(now);
                }
            }
            Verdict::SignedOut => {
                state.status = Status::Expired;
                state.confirmed = None;
            }
            Verdict::Unknown => {}
        }
        state.generation += 1;
        if kind == Kind::Resume {
            state.resuming = false;
            self.resumed.notify_all();
        }
        let after = state.status;
        drop(state);
        if before != after {
            (self.on_change)(after);
        }
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        let before = state.status;
        change(&mut state);
        state.generation += 1;
        let after = state.status;
        self.resumed.notify_all();
        drop(state);
        if before != after {
            (self.on_change)(after);
        }
    }

    fn set_if(&self, generation: u64, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        if state.generation == generation {
            change(&mut state);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("sign out before importing a cookie file")]
    SignedIn,
    #[error("YouTube does not accept these cookies. Export them again")]
    NotSignedIn,
    #[error("YouTube could not be reached. Try again")]
    Unreachable,
    #[error("the cookie file could not be stored: {0}")]
    Store(String),
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("account lock poisoned")
}
