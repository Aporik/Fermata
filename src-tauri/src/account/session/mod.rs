//! The one owner of the account's session. Every refresh, sign-in, import, channel choice,
//! sign-out, and read of the profile runs under one lock, so saves wait for a refresh in progress,
//! such as the one after the system resumes, and never see half of a change.
//!
//! The generation grows with every change of state and with every refresh that renewed the
//! cookies or reached a verdict. Cookies handed to a save carry the generation they were read at,
//! so an expiry signal from cookies older than the last refresh folds into that refresh. The
//! sign-in grows only with each change the person makes.

#[cfg(test)]
mod tests;

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use fermata_core::diagnostics::{self, AccountOutcome, Event, Trigger};
use fermata_core::youtube::account::check::Client;
use fermata_core::youtube::account::{
    Answer, Channel, Innertube, Jar, Session, Verdict, browse, channels, check,
};
use serde::{Deserialize, Serialize};

use crate::diagnostics::emit;
use crate::media::lock;

/// How often a hidden page refreshes a signed-in profile.
pub const KEEP_ALIVE: Duration = Duration::from_secs(50 * 60);
/// A save refreshes the profile first when its last page is older than this, since the
/// device-bound `__Secure-*PSIDRTS` cookies last 10 minutes.
const FRESH_FOR_SAVE: Duration = Duration::from_secs(5 * 60);
/// After a refresh caused by an expiry signal, the next signal signs out without a refresh.
const SIGNAL_WINDOW: Duration = Duration::from_secs(10 * 60);
/// After a page failed to load, the next scheduled or save-driven attempt waits this long.
const RETRY: Duration = Duration::from_secs(5 * 60);
/// A wall-clock gap this much longer than the tick means the system slept.
const SLEPT: Duration = Duration::from_secs(60);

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

/// The path the account switcher lists for the Google account's own channel while acting as a brand
/// channel. The list made while acting as the own channel omits it.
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

/// Where the session lives, without its cookies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Profile,
    File,
}

impl Source {
    pub fn kind(&self) -> SourceKind {
        match self {
            Self::Profile => SourceKind::Profile,
            Self::File(_) => SourceKind::File,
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
            Self::Unknown => false,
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

/// Called with the status and source after every change of status.
pub type OnChange = Box<dyn Fn(Status, Option<SourceKind>) + Send + Sync>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Scheduled, or before a save. Skipped while the last page is younger than this or a failed
    /// load is recent.
    IfOlder(Duration),
    /// At launch, after the system resumed, or when the person asked.
    Force,
    /// yt-dlp said the cookies stopped working.
    Signal,
}

struct State {
    source: Option<Source>,
    chosen: Option<Chosen>,
    status: Status,
    generation: u64,
    /// Grows with every sign-in, import, channel choice, and sign-out, and never on a refresh.
    sign_in: u64,
    /// Last loaded profile page that confirmed the chosen channel, if one was chosen.
    page: Option<SystemTime>,
    /// When the last page load started, finished or not.
    tried: Option<SystemTime>,
    /// When a refresh caused by a signal last confirmed the session.
    confirmed: Option<SystemTime>,
}

pub struct Owner<B, C> {
    browser: B,
    client: C,
    store: Box<dyn Store>,
    now: Box<dyn Fn() -> SystemTime + Send + Sync>,
    on_change: OnChange,
    state: Mutex<State>,
    /// Held for the whole of each refresh, each change of state, and each use of the profile.
    serial: Mutex<()>,
}

impl<B: Browser, C: Client + Send + Sync> Owner<B, C> {
    pub fn new(
        stored: Option<(Source, Option<Chosen>)>,
        browser: B,
        client: C,
        store: Box<dyn Store>,
        now: Box<dyn Fn() -> SystemTime + Send + Sync>,
        on_change: OnChange,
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
                source,
                chosen,
                generation: 1,
                sign_in: 1,
                page: None,
                tried: None,
                confirmed: None,
            }),
            serial: Mutex::new(()),
        }
    }

    /// The status and where the session lives, read together.
    pub fn snapshot(&self) -> (Status, Option<SourceKind>) {
        let state = self.lock();
        (state.status, state.source.as_ref().map(Source::kind))
    }

    /// Grows whenever the session changes, so the queue can tell that a sign-in happened.
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    /// The current sign-in while the session is confirmed signed in. It grows only when the
    /// person changes the account, so the queue can tell a save that ran under an earlier
    /// sign-in from one that ran under this one.
    pub fn sign_in(&self) -> Option<u64> {
        let state = self.lock();
        (state.status == Status::SignedIn).then_some(state.sign_in)
    }

    /// Refreshes a stored session at launch, unless a save already did. Saves wait for it.
    pub fn start(&self) {
        let kind = match self.snapshot().1 {
            Some(SourceKind::Profile) => Kind::IfOlder(FRESH_FOR_SAVE),
            Some(SourceKind::File) => Kind::Force,
            None => return,
        };
        self.refresh(kind, Trigger::Launch);
    }

    /// Runs the keep-alive when it is due, and a resume refresh when the wall clock moved further
    /// than `elapsed`, the monotonic time since the last tick at `since`.
    pub fn tick(&self, since: SystemTime, elapsed: Duration) {
        let slept = (self.now)()
            .duration_since(since)
            .is_ok_and(|gap| gap > elapsed + SLEPT);
        if slept {
            self.refresh(Kind::Force, Trigger::Resume);
        } else {
            self.refresh(Kind::IfOlder(KEEP_ALIVE), Trigger::KeepAlive);
        }
    }

    /// The person asked to check the account now.
    pub fn check_now(&self) -> Status {
        self.refresh(Kind::Force, Trigger::CheckNow);
        self.lock().status
    }

    /// Cookies for one save, or `None` while no session may work. First refreshes a profile
    /// whose last page is too old for its device-bound cookies.
    pub fn session(&self) -> Option<Session> {
        let (jar, chosen, generation) = self.signed()?;
        let chosen = chosen.unwrap_or_default();
        Some(Session {
            id: generation,
            jar,
            data_sync_id: chosen.data_sync_id,
            page_id: chosen.page_id,
        })
    }

    /// Sends one InnerTube `browse` request as the chosen channel, with the cookies a save would
    /// get. Nothing is sent while no session may work.
    pub fn browse(&self, body: serde_json::Value) -> Answer {
        let Some((jar, chosen, _)) = self.signed() else {
            return Answer::SignedOut;
        };
        let page_id = chosen.as_ref().and_then(|chosen| chosen.page_id.as_deref());
        browse(&jar, page_id, body, &self.client)
    }

    /// Whether a session may sign requests, without refreshing or sending anything.
    pub fn signed_in(&self) -> bool {
        let state = self.lock();
        state.source.is_some() && usable(state.status)
    }

    /// The cookies that requests may use now, the chosen channel, and the generation. Refreshes
    /// a profile whose last page is too old first.
    fn signed(&self) -> Option<(Jar, Option<Chosen>, u64)> {
        let _serial = lock(&self.serial);
        self.refresh_serial(Kind::IfOlder(FRESH_FOR_SAVE), Trigger::BeforeSave);
        let (source, chosen, generation) = {
            let state = self.lock();
            if !usable(state.status) {
                return None;
            }
            if state.source == Some(Source::Profile)
                && state.chosen.is_some()
                && state.page.is_none()
            {
                return None;
            }
            (
                state.source.clone()?,
                state.chosen.clone(),
                state.generation,
            )
        };
        let jar = self.jar(source)?;
        jar.signed_in().then_some((jar, chosen, generation))
    }

    /// yt-dlp said that the cookies of generation `id` stopped working. A signal from cookies
    /// older than the last refresh folds into it. Otherwise the session refreshes once, and the
    /// next signal within 10 minutes of that refresh signs out without another one. Returns
    /// whether the session may still work.
    pub fn expired(&self, id: u64) -> bool {
        let _serial = lock(&self.serial);
        let (current, recent) = {
            let state = self.lock();
            let recent = state
                .confirmed
                .is_some_and(|confirmed| age((self.now)(), confirmed) < SIGNAL_WINDOW);
            (state.generation, recent)
        };
        if id == current {
            if recent {
                self.apply(Verdict::SignedOut, Kind::Signal, false);
                logged(
                    Trigger::ExpirySignal,
                    Verdict::SignedOut,
                    false,
                    Instant::now(),
                );
            } else {
                self.refresh_serial(Kind::Signal, Trigger::ExpirySignal);
            }
        }
        usable(self.lock().status)
    }

    /// The sign-in window reached YouTube, acting as `active`. Signs in once the profile's
    /// session checks out, and replaces a session that is not signed in. `None` when a signed-in
    /// session already exists and nothing changed.
    pub fn finish_sign_in(&self, active: &Active) -> Option<Status> {
        let started = Instant::now();
        let _serial = lock(&self.serial);
        if !self.replaceable() {
            return None;
        }
        let Some(jar) = self.browser.cookies() else {
            return Some(Status::Unknown);
        };
        let page_id = match active {
            Active::Brand(id) => Some(id.as_str()),
            Active::Owner | Active::Unknown => None,
        };
        match check(&jar, page_id, &self.client) {
            Verdict::SignedIn => {}
            Verdict::SignedOut => return Some(Status::SignedOut),
            Verdict::Unknown => return Some(Status::Unknown),
        }
        // A page that did not say is adopted by the next refresh.
        let chosen = match active {
            Active::Unknown => None,
            Active::Owner | Active::Brand(_) => self.find(&jar, page_id),
        };
        if self
            .store
            .save(Some(&Source::Profile), chosen.as_ref())
            .is_err()
        {
            return Some(Status::Unknown);
        }
        let now = (self.now)();
        self.set(|state| {
            state.source = Some(Source::Profile);
            state.chosen = chosen;
            state.status = Status::SignedIn;
            state.page = Some(now);
            state.tried = Some(now);
        });
        logged(Trigger::SignIn, Verdict::SignedIn, true, started);
        Some(Status::SignedIn)
    }

    /// Stores a cookie file once its session checks out, and clears the profile, so nothing
    /// signed in is left behind. Refused while the session is signed in.
    pub fn import(&self, jar: Jar) -> Result<(), ImportError> {
        let started = Instant::now();
        let _serial = lock(&self.serial);
        if !self.replaceable() {
            return Err(ImportError::SignedIn);
        }
        match check(&jar, None, &self.client) {
            Verdict::SignedIn => {}
            Verdict::SignedOut => return Err(ImportError::NotSignedIn),
            Verdict::Unknown => return Err(ImportError::Unreachable),
        }
        if !self.browser.clear() {
            return Err(ImportError::Store(PROFILE_KEPT.into()));
        }
        let chosen = self.find(&jar, None);
        let source = Source::File(jar);
        self.store
            .save(Some(&source), chosen.as_ref())
            .map_err(ImportError::Store)?;
        self.set(|state| {
            state.source = Some(source);
            state.chosen = chosen;
            state.status = Status::SignedIn;
            state.page = None;
            state.tried = None;
        });
        logged(Trigger::Import, Verdict::SignedIn, false, started);
        Ok(())
    }

    /// Whether a sign-in or an import may take the place of the session: none is stored, or it
    /// is not confirmed signed in.
    pub fn replaceable(&self) -> bool {
        self.lock().status != Status::SignedIn
    }

    /// The channels the account can act as, with the chosen one marked as selected.
    pub fn channels(&self) -> Option<Vec<Channel>> {
        let _serial = lock(&self.serial);
        let (source, chosen) = {
            let state = self.lock();
            (state.source.clone()?, state.chosen.clone())
        };
        let jar = self.jar(source)?;
        let page_id = chosen.as_ref().and_then(|chosen| chosen.page_id.as_deref());
        let mut list = channels(&jar, page_id, &self.client)?;
        for channel in &mut list {
            channel.selected = channel.page_id.as_deref() == page_id;
        }
        Some(list)
    }

    /// Acts as the channel with `page_id`, or the account's own channel for `None`, from now on.
    /// A profile switches through the account switcher's path.
    pub fn choose(&self, page_id: Option<&str>) -> Result<(), String> {
        let _serial = lock(&self.serial);
        let source = self.lock().source.clone().ok_or("no one is signed in")?;
        let jar = self
            .jar(source.clone())
            .ok_or("the YouTube profile could not be read. Try again")?;
        let chosen = self
            .find(&jar, page_id)
            .ok_or("YouTube did not list that channel. Try again")?;
        if source == Source::Profile {
            // Even a switch we cannot confirm can change the profile's cookies.
            {
                let mut state = self.lock();
                state.page = None;
                state.tried = None;
            }
            let switched = self.switch(&chosen);
            if !switched.as_ref().is_some_and(|active| active.is(&chosen)) {
                return Err(if chosen.page_id.is_none() && matches!(switched, Some(Active::Brand(_))) {
                    "YouTube kept acting as the other channel. Sign out and sign in again to act as your own channel"
                } else {
                    "YouTube did not switch to that channel. Try again"
                }
                .into());
            }
        }
        self.store.save(Some(&source), Some(&chosen))?;
        let now = (self.now)();
        self.set(|state| {
            state.chosen = Some(chosen);
            if source == Source::Profile {
                state.page = Some(now);
                state.tried = Some(now);
            }
        });
        Ok(())
    }

    /// Forgets the session and clears the profile. Nothing changes when the profile still holds a
    /// sign-in.
    pub fn sign_out(&self) -> Result<(), String> {
        let started = Instant::now();
        let _serial = lock(&self.serial);
        if !self.browser.clear() {
            return Err(PROFILE_KEPT.into());
        }
        self.store.save(None, None)?;
        self.set(|state| {
            state.source = None;
            state.chosen = None;
            state.status = Status::SignedOut;
            state.page = None;
            state.tried = None;
        });
        logged(Trigger::SignOut, Verdict::SignedOut, false, started);
        Ok(())
    }

    fn refresh(&self, kind: Kind, trigger: Trigger) {
        let _serial = lock(&self.serial);
        self.refresh_serial(kind, trigger);
    }

    /// Loads a page in the profile when it holds the session, switches it back when it acts as
    /// another channel, then checks the account as the chosen channel. Leaves an expired session
    /// alone until the person signs in again.
    fn refresh_serial(&self, kind: Kind, trigger: Trigger) {
        let started = Instant::now();
        let now = (self.now)();
        let (source, chosen, page, tried) = {
            let state = self.lock();
            if matches!(state.status, Status::SignedOut | Status::Expired) {
                return;
            }
            (
                state.source.clone(),
                state.chosen.clone(),
                state.page,
                state.tried,
            )
        };
        let Some(source) = source else {
            return;
        };
        if let Kind::IfOlder(limit) = kind {
            let stale = match &source {
                Source::Profile => {
                    page.is_none_or(|page| age(now, page) >= limit)
                        && tried.is_none_or(|tried| age(now, tried) >= RETRY.min(limit))
                }
                // Nothing renews a file.
                Source::File(_) => false,
            };
            if !stale {
                return;
            }
        }
        let (jar, active) = match &source {
            Source::Profile => {
                self.lock().tried = Some(now);
                let mut active = self.browser.load(None);
                if let (Some(found), Some(chosen)) = (&active, &chosen)
                    && *found != Active::Unknown
                    && !found.is(chosen)
                {
                    self.lock().page = None;
                    active = self.switch(chosen);
                }
                if active
                    .as_ref()
                    .is_some_and(|found| chosen.as_ref().is_none_or(|choice| found.is(choice)))
                {
                    self.lock().page = Some((self.now)());
                }
                (self.browser.cookies(), active)
            }
            Source::File(jar) => (Some(jar.clone()), None),
        };
        let renewed = active.is_some();
        // A session stored without a channel acts as the one the profile acts as.
        let page_id = match (&chosen, &active) {
            (Some(chosen), _) => chosen.page_id.clone(),
            (None, Some(Active::Brand(id))) => Some(id.clone()),
            (None, _) => None,
        };
        let verdict = jar.as_ref().map_or(Verdict::Unknown, |jar| {
            check(jar, page_id.as_deref(), &self.client)
        });
        if let Some(jar) = &jar
            && chosen.is_none()
            && verdict == Verdict::SignedIn
            && matches!(active, Some(Active::Owner | Active::Brand(_)))
            && let Some(found) = self.find(jar, page_id.as_deref())
            && self.store.save(Some(&source), Some(&found)).is_ok()
        {
            self.lock().chosen = Some(found);
        }
        self.apply(verdict, kind, renewed);
        logged(trigger, verdict, renewed, started);
    }

    /// Switches the profile to `chosen` and returns the channel a page loaded after the switch
    /// acts as. The page the switcher lands on can still act as the channel before it.
    fn switch(&self, chosen: &Chosen) -> Option<Active> {
        self.browser.load(chosen.switch_path.as_deref())?;
        self.browser.load(None)
    }

    /// The channel with `page_id` in the account switcher's list.
    fn find(&self, jar: &Jar, page_id: Option<&str>) -> Option<Chosen> {
        channels(jar, page_id, &self.client)?
            .iter()
            .find(|channel| channel.page_id.as_deref() == page_id)
            .map(Chosen::from)
    }

    /// The cookies of `source`. Runs under `serial`, so the profile is never read mid-change.
    fn jar(&self, source: Source) -> Option<Jar> {
        match source {
            Source::File(jar) => Some(jar),
            Source::Profile => self.browser.cookies(),
        }
    }

    /// Applies a refresh's verdict. The generation grows only when the cookies were renewed or
    /// YouTube answered, so a signal never folds into a refresh that changed nothing.
    fn apply(&self, verdict: Verdict, kind: Kind, renewed: bool) {
        let now = (self.now)();
        let mut state = self.lock();
        if state.source.is_none() {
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
        if renewed || verdict != Verdict::Unknown {
            state.generation += 1;
        }
        self.notify(before, state);
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        let before = state.status;
        change(&mut state);
        state.generation += 1;
        state.sign_in += 1;
        state.confirmed = None;
        self.notify(before, state);
    }

    fn notify(&self, before: Status, state: MutexGuard<'_, State>) {
        let after = (state.status, state.source.as_ref().map(Source::kind));
        drop(state);
        if before != after.0 {
            (self.on_change)(after.0, after.1);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }
}

impl<B: Browser, C: Client + Send + Sync> Innertube for Owner<B, C> {
    fn signed_in(&self) -> bool {
        Self::signed_in(self)
    }

    fn browse(&self, body: serde_json::Value) -> Answer {
        Self::browse(self, body)
    }
}

/// Logs a refresh or a change the person made, without anything that names the account.
fn logged(trigger: Trigger, verdict: Verdict, renewed: bool, started: Instant) {
    emit(Event::Account(account_event(
        trigger,
        verdict,
        renewed,
        started.elapsed(),
    )));
}

fn account_event(
    trigger: Trigger,
    verdict: Verdict,
    renewed: bool,
    took: Duration,
) -> diagnostics::Account {
    diagnostics::Account {
        trigger,
        outcome: match verdict {
            Verdict::SignedIn => AccountOutcome::SignedIn,
            Verdict::SignedOut => AccountOutcome::SignedOut,
            Verdict::Unknown => AccountOutcome::Failed,
        },
        renewed,
        duration_ms: u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
    }
}

const PROFILE_KEPT: &str = "the YouTube profile still holds a sign-in. Try again";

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
