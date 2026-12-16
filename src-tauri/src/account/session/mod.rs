//! The one owner of the account's session. Every refresh, sign-in, import, channel choice, and
//! sign-out runs under one lock, and every result applies only to the generation it started
//! from, so a late result never replaces a newer state.
//!
//! The generation grows with every change of state and after every refresh. Cookies handed to a
//! save carry the generation they were read at, so an expiry signal from cookies older than the
//! last refresh folds into that refresh.

#[cfg(test)]
mod tests;

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use fermata_core::youtube::account::check::Client;
use fermata_core::youtube::account::{Account, Channel, Jar, Session, Verdict, channels, check};
use serde::{Deserialize, Serialize};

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

/// The YouTube channel the account acts as. Identifies the account, so it is never logged.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chosen {
    /// `None` for the Google account's own channel.
    pub page_id: Option<String>,
    pub data_sync_id: Option<String>,
    /// The account switcher's path that makes the profile act as this channel.
    pub switch_path: Option<String>,
}

/// The account switcher lists no path for the Google account's own channel. Its `/signin` without
/// a page ID acts as that channel again.
const OWN_SWITCH: &str = "/signin?action_handle_signin=true&authuser=0&next=%2F&feature=masthead_switcher&skip_identity_prompt=true";

impl From<&Channel> for Chosen {
    fn from(channel: &Channel) -> Self {
        Self {
            page_id: channel.page_id.clone(),
            data_sync_id: channel.data_sync_id.clone(),
            switch_path: channel
                .switch_path
                .clone()
                .or_else(|| channel.page_id.is_none().then(|| OWN_SWITCH.to_owned())),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    SignedOut,
    /// A refresh and a check confirmed that the session stopped working.
    Expired,
    SignedIn,
    /// Not checked since launch, or YouTube could not be reached.
    Unknown,
}

/// The channel a YouTube page acts as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Active {
    Owner,
    Brand(String),
    /// The page did not say.
    Unknown,
}

impl Active {
    fn is(&self, chosen: &Chosen) -> bool {
        match self {
            Self::Owner => chosen.page_id.is_none(),
            Self::Brand(id) => chosen.page_id.as_deref() == Some(id),
            Self::Unknown => true,
        }
    }
}

/// The `youtube` profile, as the owner uses it.
pub trait Browser: Send + Sync {
    /// Loads a YouTube page in the hidden window, so YouTube's own scripts refresh the cookies:
    /// `path` on www.youtube.com, or `https://m.youtube.com/` without one. Returns the channel the
    /// page acts as, or `None` when no page finished loading.
    fn load(&self, path: Option<&str>) -> Option<Active>;
    /// The profile's youtube.com cookies, or `None` when they could not be read.
    fn cookies(&self) -> Option<Jar>;
    /// Deletes everything the profile holds. Returns whether no sign-in cookie is left.
    fn clear(&self) -> bool;
}

/// Keeps where the session lives and its channel across restarts.
pub trait Store: Send + Sync {
    fn save(&self, source: Option<&Source>, chosen: Option<&Chosen>) -> Result<(), String>;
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
    chosen: Option<Chosen>,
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
    /// Held for the whole of each refresh and each change of state.
    serial: Mutex<()>,
}

impl<B: Browser, C: Client + Send + Sync> Owner<B, C> {
    pub fn new(
        stored: Option<(Source, Option<Chosen>)>,
        browser: B,
        client: C,
        store: Box<dyn Store>,
        now: Box<dyn Fn() -> SystemTime + Send + Sync>,
        on_change: Box<dyn Fn(Status) + Send + Sync>,
    ) -> Self {
        let (source, chosen) =
            stored.map_or((None, None), |(source, chosen)| (Some(source), chosen));
        Self {
            browser,
            client,
            store,
            now,
            on_change,
            state: Mutex::new(State {
                status: if source.is_some() {
                    Status::Unknown
                } else {
                    Status::SignedOut
                },
                resuming: source == Some(Source::Profile),
                source,
                chosen,
                generation: 1,
                page: None,
                confirmed: None,
            }),
            resumed: Condvar::new(),
            serial: Mutex::new(()),
        }
    }

    pub fn status(&self) -> Status {
        self.lock().status
    }

    pub fn source(&self) -> Option<Source> {
        self.lock().source.clone()
    }

    /// Refreshes a stored session before anything uses it. Saves wait for it.
    pub fn start(&self) {
        let kind = match self.lock().source {
            Some(Source::Profile) => Kind::Resume,
            Some(Source::File(_)) => Kind::Check,
            None => return,
        };
        self.refresh(kind);
    }

    /// Runs the keep-alive when it is due, and a resume refresh when the wall clock moved further
    /// than `elapsed`, the monotonic time since the last tick at `since`.
    pub fn tick(&self, since: SystemTime, elapsed: Duration) {
        let now = (self.now)();
        let slept = now
            .duration_since(since)
            .is_ok_and(|gap| gap > elapsed + SLEPT);
        let due = {
            let state = self.lock();
            if state.source != Some(Source::Profile) {
                return;
            }
            state.page.is_none_or(|page| age(now, page) >= KEEP_ALIVE)
        };
        if slept {
            self.lock().resuming = true;
            self.refresh(Kind::Resume);
        } else if due {
            self.refresh(Kind::KeepAlive);
        }
    }

    /// The person asked to check the account now.
    pub fn check_now(&self) -> Status {
        self.refresh(Kind::Check);
        self.status()
    }

    /// Cookies for one save, or `None` while no one is signed in. Waits for a resume refresh,
    /// and first refreshes a profile whose last page is too old for its device-bound cookies.
    pub fn session(&self) -> Option<Session> {
        {
            let state = self.lock();
            let (state, _) = self
                .resumed
                .wait_timeout_while(state, RESUME_WAIT, |state| state.resuming)
                .expect("account lock poisoned");
            if !usable(state.status) {
                return None;
            }
        }
        self.refresh(Kind::KeepAlive);
        let (source, chosen, generation) = {
            let state = self.lock();
            if !usable(state.status) {
                return None;
            }
            (
                state.source.clone()?,
                state.chosen.clone(),
                state.generation,
            )
        };
        let jar = match source {
            Source::File(jar) => jar,
            Source::Profile => self.browser.cookies()?,
        };
        jar.signed_in().then(|| Session {
            id: generation,
            jar,
            data_sync_id: chosen.and_then(|chosen| chosen.data_sync_id),
        })
    }

    /// yt-dlp said that the cookies of generation `id` stopped working. A signal from cookies
    /// older than the last refresh folds into it. Otherwise the session refreshes once, and the
    /// next signal within 10 minutes of that refresh signs out without another one. Returns
    /// whether the account is still signed in.
    pub fn expired(&self, id: u64) -> bool {
        let _serial = lock(&self.serial);
        let (current, recent) = {
            let state = self.lock();
            let now = (self.now)();
            let recent = state
                .confirmed
                .is_some_and(|confirmed| age(now, confirmed) < SIGNAL_WINDOW);
            (state.generation, recent)
        };
        if id < current {
            return self.status() == Status::SignedIn;
        }
        if recent {
            self.apply(current, Verdict::SignedOut, Kind::Signal);
        } else {
            self.refresh_serial(Kind::Signal);
        }
        self.status() == Status::SignedIn
    }

    /// The sign-in window reached YouTube. Signs in, acting as the channel the page acts as,
    /// once the profile's session checks out. Replaces an expired session.
    pub fn finish_sign_in(&self, active: &Active) -> Status {
        let _serial = lock(&self.serial);
        if !self.replaceable() {
            return self.status();
        }
        let Some(jar) = self.browser.cookies() else {
            return Status::Unknown;
        };
        let page_id = match active {
            Active::Brand(id) => Some(id.as_str()),
            Active::Owner | Active::Unknown => None,
        };
        match check(&jar, page_id, &self.client) {
            Verdict::SignedIn => {}
            Verdict::SignedOut => return Status::SignedOut,
            Verdict::Unknown => return Status::Unknown,
        }
        let chosen = channels(&jar, page_id, &self.client).and_then(|list| {
            list.iter()
                .find(|channel| channel.page_id.as_deref() == page_id)
                .map(Chosen::from)
        });
        if self
            .store
            .save(Some(&Source::Profile), chosen.as_ref())
            .is_err()
        {
            return Status::Unknown;
        }
        let now = (self.now)();
        self.set(|state| {
            state.source = Some(Source::Profile);
            state.chosen = chosen;
            state.status = Status::SignedIn;
            state.page = Some(now);
        });
        Status::SignedIn
    }

    /// Stores a cookie file once its session checks out. Refused while a session may still work.
    pub fn import(&self, jar: Jar) -> Result<(), ImportError> {
        let _serial = lock(&self.serial);
        if !self.replaceable() {
            return Err(ImportError::SignedIn);
        }
        match check(&jar, None, &self.client) {
            Verdict::SignedIn => {}
            Verdict::SignedOut => return Err(ImportError::NotSignedIn),
            Verdict::Unknown => return Err(ImportError::Unreachable),
        }
        let chosen = channels(&jar, None, &self.client).and_then(|list| {
            list.iter()
                .find(|channel| channel.page_id.is_none())
                .map(Chosen::from)
        });
        let source = Source::File(jar);
        self.store
            .save(Some(&source), chosen.as_ref())
            .map_err(ImportError::Store)?;
        self.set(|state| {
            state.source = Some(source);
            state.chosen = chosen;
            state.status = Status::SignedIn;
        });
        Ok(())
    }

    /// Whether a sign-in or an import may take the place of the session: none is stored, or it
    /// expired.
    pub fn replaceable(&self) -> bool {
        let state = self.lock();
        state.source.is_none() || state.status == Status::Expired
    }

    /// The channels the account can act as, with the chosen one marked as selected.
    pub fn channels(&self) -> Option<Vec<Channel>> {
        let (source, chosen) = {
            let state = self.lock();
            (state.source.clone()?, state.chosen.clone())
        };
        let jar = match source {
            Source::File(jar) => jar,
            Source::Profile => self.browser.cookies()?,
        };
        let page_id = chosen.as_ref().and_then(|chosen| chosen.page_id.as_deref());
        let mut list = channels(&jar, page_id, &self.client)?;
        for channel in &mut list {
            channel.selected = channel.page_id.as_deref() == page_id;
        }
        Some(list)
    }

    /// Acts as `channel` from now on. A profile switches through the account switcher's path.
    pub fn choose(&self, channel: &Channel) -> Result<(), String> {
        let _serial = lock(&self.serial);
        let chosen = Chosen::from(channel);
        let (source, generation) = {
            let state = self.lock();
            (
                state.source.clone().ok_or("no one is signed in")?,
                state.generation,
            )
        };
        if source == Source::Profile {
            let switched = self.browser.load(chosen.switch_path.as_deref());
            if !switched.is_some_and(|active| active.is(&chosen)) {
                return Err("YouTube did not switch to that channel. Try again".into());
            }
        }
        self.store.save(Some(&source), Some(&chosen))?;
        let now = (self.now)();
        let mut state = self.lock();
        if state.generation == generation {
            state.chosen = Some(chosen);
            state.generation += 1;
            if source == Source::Profile {
                state.page = Some(now);
            }
        }
        Ok(())
    }

    /// Forgets the session. A profile session is deleted from the profile first, and stays
    /// when that fails.
    pub fn sign_out(&self) -> Result<(), String> {
        let _serial = lock(&self.serial);
        if self.lock().source == Some(Source::Profile) && !self.browser.clear() {
            return Err("the YouTube profile still holds a sign-in. Try again".into());
        }
        self.store.save(None, None)?;
        self.set(|state| {
            state.source = None;
            state.chosen = None;
            state.status = Status::SignedOut;
            state.page = None;
            state.confirmed = None;
            state.resuming = false;
        });
        Ok(())
    }

    fn refresh(&self, kind: Kind) {
        let _serial = lock(&self.serial);
        self.refresh_serial(kind);
    }

    /// Loads a page in the profile when it holds the session, switches it back when it acts as
    /// another channel, then checks the account as the chosen channel.
    fn refresh_serial(&self, kind: Kind) {
        let (source, chosen, generation, page) = {
            let state = self.lock();
            (
                state.source.clone(),
                state.chosen.clone(),
                state.generation,
                state.page,
            )
        };
        let Some(source) = source else {
            return;
        };
        let fresh = page.is_some_and(|page| age((self.now)(), page) < FRESH_FOR_SAVE);
        let (jar, active) = match &source {
            // Saves that waited for one refresh do not start another, and nothing renews a file.
            Source::Profile if kind == Kind::KeepAlive && fresh => return,
            Source::File(_) if kind == Kind::KeepAlive => return,
            Source::Profile => {
                let mut active = self.browser.load(None);
                if let (Some(found), Some(chosen)) = (&active, &chosen)
                    && !found.is(chosen)
                {
                    active = self.browser.load(chosen.switch_path.as_deref());
                }
                if active.is_some() {
                    let now = (self.now)();
                    let mut state = self.lock();
                    if state.generation == generation {
                        state.page = Some(now);
                    }
                }
                (self.browser.cookies(), active)
            }
            Source::File(jar) => (Some(jar.clone()), None),
        };
        // A session stored without a channel acts as the one the profile acts as.
        let page_id = match (&chosen, &active) {
            (Some(chosen), _) => chosen.page_id.clone(),
            (None, Some(Active::Brand(id))) => Some(id.clone()),
            (None, _) => None,
        };
        let Some(jar) = jar else {
            self.apply(generation, Verdict::Unknown, kind);
            return;
        };
        let verdict = check(&jar, page_id.as_deref(), &self.client);
        if chosen.is_none()
            && verdict == Verdict::SignedIn
            && matches!(active, Some(Active::Owner | Active::Brand(_)))
        {
            self.adopt(&source, &jar, page_id.as_deref(), generation);
        }
        self.apply(generation, verdict, kind);
    }

    /// Keeps the channel that `page_id` names as the chosen one.
    fn adopt(&self, source: &Source, jar: &Jar, page_id: Option<&str>, generation: u64) {
        let Some(found) = channels(jar, page_id, &self.client).and_then(|list| {
            list.iter()
                .find(|channel| channel.page_id.as_deref() == page_id)
                .map(Chosen::from)
        }) else {
            return;
        };
        if self.store.save(Some(source), Some(&found)).is_ok() {
            let mut state = self.lock();
            if state.generation == generation {
                state.chosen = Some(found);
            }
        }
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
        state.resuming = false;
        self.resumed.notify_all();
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
        state.confirmed = None;
        self.resumed.notify_all();
        let after = state.status;
        drop(state);
        if before != after {
            (self.on_change)(after);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }
}

impl<B: Browser, C: Client + Send + Sync> Account for Owner<B, C> {
    fn session(&self) -> Option<Session> {
        Self::session(self)
    }

    fn expired(&self, id: u64) -> bool {
        Self::expired(self, id)
    }
}

/// Whether a save may try the session. An unchecked session may still work.
fn usable(status: Status) -> bool {
    matches!(status, Status::SignedIn | Status::Unknown)
}

fn age(now: SystemTime, then: SystemTime) -> Duration {
    now.duration_since(then).unwrap_or_default()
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
