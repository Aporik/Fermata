use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use fermata_core::youtube::account::check::{Client, Request};
use fermata_core::youtube::account::{Channel, Cookie, Jar};

use super::*;

fn jar(login: &str) -> Jar {
    let cookie = |name: &str, value: &str| Cookie {
        domain: "youtube.com".into(),
        subdomains: true,
        path: "/".into(),
        secure: true,
        http_only: false,
        expires: 4_000_000_000,
        name: name.into(),
        value: value.into(),
    };
    Jar::new([cookie("LOGIN_INFO", login), cookie("SAPISID", "secret")])
}

#[derive(Default)]
struct Pages {
    /// The path of each load, `None` for the keep-alive page.
    loads: Vec<Option<String>>,
    /// The channel the profile acts as.
    active: Option<String>,
    signed_in: bool,
    /// Pages never finish loading, as when YouTube sends a captcha.
    failing: bool,
    unknown: bool,
    /// The own channel's switch path leaves the profile acting as a brand channel, as YouTube may.
    sticky_brand: bool,
    clears: usize,
}

#[derive(Clone, Default)]
struct FakeBrowser(Arc<Mutex<Pages>>);

impl Browser for FakeBrowser {
    fn load(&self, path: Option<&str>) -> Option<Active> {
        let mut pages = self.0.lock().unwrap();
        pages.loads.push(path.map(str::to_owned));
        if pages.failing {
            return None;
        }
        if let Some(path) = path {
            let target = path.strip_prefix("/switch/").map(str::to_owned);
            if target.is_some() || !pages.sticky_brand {
                pages.active = target;
            }
        }
        if pages.unknown {
            return Some(Active::Unknown);
        }
        Some(pages.active.clone().map_or(Active::Owner, Active::Brand))
    }

    fn cookies(&self) -> Option<Jar> {
        let pages = self.0.lock().unwrap();
        Some(if pages.signed_in {
            jar("profile")
        } else {
            Jar::default()
        })
    }

    fn clear(&self) -> bool {
        let mut pages = self.0.lock().unwrap();
        pages.signed_in = false;
        pages.clears += 1;
        true
    }
}

/// Answers every check with `signed_in`, or not at all while offline, and records the page ID
/// of each check.
#[derive(Clone)]
struct FakeYoutube(Arc<Mutex<Answers>>);

/// Whether checks pass, `None` while offline, and the page ID of each check.
type Answers = (Option<bool>, Vec<Option<String>>);

impl FakeYoutube {
    fn new() -> Self {
        Self(Arc::new(Mutex::new((Some(true), Vec::new()))))
    }

    fn accepts(&self, signed_in: bool) {
        self.0.lock().unwrap().0 = Some(signed_in);
    }

    fn offline(&self) {
        self.0.lock().unwrap().0 = None;
    }

    fn checks(&self) -> Vec<Option<String>> {
        self.0.lock().unwrap().1.clone()
    }
}

impl Client for FakeYoutube {
    fn send(&self, request: Request) -> Option<(u16, String)> {
        let page_id = request
            .headers
            .iter()
            .find(|(name, _)| *name == "X-Goog-PageId")
            .map(|(_, value)| value.clone());
        let mut state = self.0.lock().unwrap();
        if request.url.contains("accounts_list") {
            return Some((200, ACCOUNTS.to_owned()));
        }
        state.1.push(page_id);
        let signed_in = state.0?;
        let body = format!(
            r#"{{"responseContext":{{"mainAppWebResponseContext":{{"loggedOut":{}}}}}}}"#,
            !signed_in
        );
        Some((200, body))
    }
}

const ACCOUNTS: &str = r#"{"contents":[{"accountItem":{"accountName":{"simpleText":"Owner"},
    "supportedTokens":[{"datasyncIdToken":{"datasyncIdToken":"user||"}}]}},
    {"accountItem":{"accountName":{"simpleText":"Brand"},"supportedTokens":[
    {"pageIdToken":{"pageId":"brand"}},{"datasyncIdToken":{"datasyncIdToken":"brand||user"}},
    {"accountSigninToken":{"signinUrl":"/switch/brand"}}]}}]}"#;

/// Whether each save kept a session, and its channel.
type Saves = Vec<(bool, Option<Chosen>)>;

#[derive(Clone, Default)]
struct FakeStore(Arc<Mutex<Saves>>);

impl Store for FakeStore {
    fn save(&self, source: Option<&Source>, chosen: Option<&Chosen>) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .push((source.is_some(), chosen.cloned()));
        Ok(())
    }
}

struct Harness {
    owner: Arc<Owner<FakeBrowser, FakeYoutube>>,
    browser: FakeBrowser,
    youtube: FakeYoutube,
    store: FakeStore,
    clock: Arc<Mutex<SystemTime>>,
    changes: Arc<Mutex<Vec<Status>>>,
}

impl Harness {
    fn new(stored: Option<(Source, Option<Chosen>)>) -> Self {
        let browser = FakeBrowser::default();
        browser.0.lock().unwrap().signed_in = stored.is_some();
        let youtube = FakeYoutube::new();
        let store = FakeStore::default();
        let clock = Arc::new(Mutex::new(
            SystemTime::UNIX_EPOCH + Duration::from_secs(1 << 30),
        ));
        let changes = Arc::new(Mutex::new(Vec::new()));
        let now = Arc::clone(&clock);
        let seen = Arc::clone(&changes);
        let owner = Owner::new(
            stored,
            browser.clone(),
            youtube.clone(),
            Box::new(store.clone()),
            Box::new(move || *now.lock().unwrap()),
            Box::new(move |status, _| seen.lock().unwrap().push(status)),
        );
        Self {
            owner: Arc::new(owner),
            browser,
            youtube,
            store,
            clock,
            changes,
        }
    }

    fn signed_in_profile() -> Self {
        let harness = Self::new(Some((Source::Profile, None)));
        harness.owner.start();
        harness.changes.lock().unwrap().clear();
        harness
    }

    fn pass(&self, time: Duration) {
        *self.clock.lock().unwrap() += time;
    }

    fn loads(&self) -> usize {
        self.browser.0.lock().unwrap().loads.len()
    }

    fn changes(&self) -> Vec<Status> {
        self.changes.lock().unwrap().clone()
    }

    fn status(&self) -> Status {
        self.owner.snapshot().0
    }

    /// Runs one tick that saw `elapsed` pass without the system sleeping.
    fn tick(&self, elapsed: Duration) {
        let since = *self.clock.lock().unwrap();
        self.pass(elapsed);
        self.owner.tick(since, elapsed);
    }
}

fn brand() -> Chosen {
    Chosen {
        page_id: Some("brand".into()),
        data_sync_id: Some("brand||user".into()),
        switch_path: Some("/switch/brand".into()),
    }
}

#[test]
fn a_save_after_launch_waits_for_the_resume_refresh() {
    let harness = Harness::new(Some((Source::Profile, None)));
    let owner = Arc::clone(&harness.owner);
    let save = thread::spawn(move || owner.session());
    harness.owner.start();
    let session = save.join().unwrap().expect("signed in");
    assert!(session.jar.signed_in());
    // The save used the cookies of the resume refresh instead of loading another page.
    assert_eq!(harness.loads(), 1);
    assert_eq!(harness.changes(), [Status::SignedIn]);
}

#[test]
fn a_wake_from_sleep_refreshes_without_reporting_an_expiry() {
    let harness = Harness::signed_in_profile();
    let since = *harness.clock.lock().unwrap();
    harness.pass(Duration::from_secs(8 * 60 * 60));
    harness.owner.tick(since, Duration::from_secs(30));
    assert_eq!(harness.loads(), 2);
    assert_eq!(harness.status(), Status::SignedIn);
    assert!(harness.changes().is_empty());
}

#[test]
fn keep_alive_loads_a_page_only_when_due() {
    let harness = Harness::signed_in_profile();
    let tick = Duration::from_secs(30);
    let since = *harness.clock.lock().unwrap();
    harness.pass(tick);
    harness.owner.tick(since, tick);
    assert_eq!(harness.loads(), 1);
    let since = *harness.clock.lock().unwrap();
    harness.pass(KEEP_ALIVE);
    harness.owner.tick(since, KEEP_ALIVE);
    assert_eq!(harness.loads(), 2);
}

#[test]
fn a_save_refreshes_a_profile_whose_page_is_too_old() {
    let harness = Harness::signed_in_profile();
    harness.owner.session().unwrap();
    assert_eq!(harness.loads(), 1);
    harness.pass(FRESH_FOR_SAVE);
    harness.owner.session().unwrap();
    assert_eq!(harness.loads(), 2);
}

#[test]
fn signals_from_cookies_older_than_the_last_refresh_fold_into_it() {
    let harness = Harness::signed_in_profile();
    let first = harness.owner.session().unwrap();
    let second = harness.owner.session().unwrap();
    assert_eq!(first.id, second.id);
    assert!(harness.owner.expired(first.id));
    assert!(harness.owner.expired(second.id));
    assert_eq!(harness.loads(), 2);
    assert!(harness.changes().is_empty());
}

#[test]
fn a_second_signal_soon_after_a_refresh_signs_out_without_a_page() {
    let harness = Harness::signed_in_profile();
    let session = harness.owner.session().unwrap();
    assert!(harness.owner.expired(session.id));
    let session = harness.owner.session().unwrap();
    let loads = harness.loads();
    assert!(!harness.owner.expired(session.id));
    assert_eq!(harness.loads(), loads);
    assert_eq!(harness.status(), Status::Expired);
    assert_eq!(harness.changes(), [Status::Expired]);
    assert!(harness.owner.session().is_none());
}

#[test]
fn a_signal_after_the_window_refreshes_again() {
    let harness = Harness::signed_in_profile();
    let session = harness.owner.session().unwrap();
    assert!(harness.owner.expired(session.id));
    harness.pass(SIGNAL_WINDOW);
    let session = harness.owner.session().unwrap();
    assert!(harness.owner.expired(session.id));
    assert_eq!(harness.status(), Status::SignedIn);
}

#[test]
fn a_rejected_refresh_reports_the_expiry_once() {
    let harness = Harness::signed_in_profile();
    let session = harness.owner.session().unwrap();
    harness.youtube.accepts(false);
    assert!(!harness.owner.expired(session.id));
    assert!(!harness.owner.expired(session.id));
    assert_eq!(harness.changes(), [Status::Expired]);
}

#[test]
fn a_signal_after_sign_out_changes_nothing() {
    let harness = Harness::signed_in_profile();
    let session = harness.owner.session().unwrap();
    harness.owner.sign_out().unwrap();
    let loads = harness.loads();
    assert!(!harness.owner.expired(session.id));
    assert_eq!(harness.loads(), loads);
    assert_eq!(harness.status(), Status::SignedOut);
    assert_eq!(harness.changes(), [Status::SignedOut]);
    assert_eq!(harness.store.0.lock().unwrap().last(), Some(&(false, None)));
}

#[test]
fn concurrent_signals_refresh_once() {
    let harness = Harness::signed_in_profile();
    let id = harness.owner.session().unwrap().id;
    let signals: Vec<_> = (0..4)
        .map(|_| {
            let owner = Arc::clone(&harness.owner);
            thread::spawn(move || owner.expired(id))
        })
        .collect();
    for signal in signals {
        assert!(signal.join().unwrap());
    }
    assert_eq!(harness.loads(), 2);
    assert_eq!(harness.status(), Status::SignedIn);
}

#[test]
fn a_refresh_switches_a_drifted_profile_back_to_the_chosen_channel() {
    let harness = Harness::new(Some((Source::Profile, Some(brand()))));
    harness.owner.start();
    assert_eq!(
        harness.browser.0.lock().unwrap().loads,
        [None, Some("/switch/brand".to_owned()), None]
    );
    assert_eq!(harness.youtube.checks(), [Some("brand".to_owned())]);
    let session = harness.owner.session().unwrap();
    assert_eq!(session.data_sync_id.as_deref(), Some("brand||user"));
}

#[test]
fn choosing_a_channel_switches_the_profile_and_stores_it() {
    let harness = Harness::signed_in_profile();
    let channels = harness.owner.channels().unwrap();
    let brand_channel: &Channel = channels
        .iter()
        .find(|channel| channel.page_id.is_some())
        .unwrap();
    harness
        .owner
        .choose(brand_channel.page_id.as_deref())
        .unwrap();
    assert_eq!(
        harness.browser.0.lock().unwrap().active.as_deref(),
        Some("brand")
    );
    assert_eq!(
        harness.store.0.lock().unwrap().last(),
        Some(&(true, Some(brand())))
    );
    let listed = harness.owner.channels().unwrap();
    assert!(
        listed
            .iter()
            .any(|channel| channel.selected && channel.page_id.as_deref() == Some("brand"))
    );
}

#[test]
fn switching_back_to_owner_survives_keep_alive_and_relaunch() {
    let harness = Harness::new(Some((Source::Profile, Some(brand()))));
    harness.owner.start();
    harness.owner.choose(None).unwrap();
    harness.tick(KEEP_ALIVE);
    assert_eq!(harness.browser.0.lock().unwrap().active, None);
    assert_eq!(harness.youtube.checks().last(), Some(&None));
    let (_, saved) = harness.store.0.lock().unwrap().pop().unwrap();
    let saved = saved.unwrap();
    assert_eq!(saved.page_id, None);
    let relaunched = Harness::new(Some((Source::Profile, Some(saved))));
    relaunched.owner.start();
    assert_eq!(relaunched.youtube.checks(), [None]);
    assert_eq!(
        relaunched.owner.session().unwrap().data_sync_id.as_deref(),
        Some("user||")
    );
}

#[test]
fn an_unconfirmed_switch_neither_changes_the_choice_nor_requests_sign_out() {
    for failing in [true, false] {
        let harness = Harness::new(Some((Source::Profile, Some(brand()))));
        harness.owner.start();
        let saves = harness.store.0.lock().unwrap().len();
        {
            let mut pages = harness.browser.0.lock().unwrap();
            pages.failing = failing;
            pages.unknown = !failing;
        }
        let error = harness.owner.choose(None).unwrap_err();
        assert!(!error.contains("sign in again"));
        assert_eq!(harness.store.0.lock().unwrap().len(), saves);
        {
            let mut pages = harness.browser.0.lock().unwrap();
            pages.failing = false;
            pages.unknown = false;
        }
        let session = harness.owner.session().unwrap();
        assert_eq!(session.data_sync_id.as_deref(), Some("brand||user"));
        assert_eq!(
            harness.browser.0.lock().unwrap().active.as_deref(),
            Some("brand")
        );
    }
}

#[test]
fn a_save_waits_for_confirmation_after_an_unreadable_switch() {
    let harness = Harness::new(Some((Source::Profile, Some(brand()))));
    harness.owner.start();
    harness.browser.0.lock().unwrap().unknown = true;
    harness.owner.choose(None).unwrap_err();
    assert!(harness.owner.session().is_none());
}

#[test]
fn a_profile_stuck_on_a_brand_channel_keeps_the_choice_and_asks_for_a_new_sign_in() {
    let harness = Harness::new(Some((Source::Profile, Some(brand()))));
    harness.owner.start();
    let saves = harness.store.0.lock().unwrap().len();
    harness.browser.0.lock().unwrap().sticky_brand = true;
    let error = harness.owner.choose(None).unwrap_err();
    assert!(error.contains("sign in again"));
    assert_eq!(harness.store.0.lock().unwrap().len(), saves);
    let session = harness.owner.session().unwrap();
    assert_eq!(session.data_sync_id.as_deref(), Some("brand||user"));
}

#[test]
fn an_imported_file_never_loads_a_page() {
    let harness = Harness::new(None);
    harness.owner.import(jar("file")).unwrap();
    assert_eq!(
        harness.owner.import(jar("file")),
        Err(ImportError::SignedIn)
    );
    let session = harness.owner.session().unwrap();
    assert_eq!(session.jar, jar("file"));
    harness.owner.check_now();
    harness.owner.sign_out().unwrap();
    assert_eq!(harness.loads(), 0);
    assert_eq!(harness.changes(), [Status::SignedIn, Status::SignedOut]);
}

#[test]
fn sign_in_takes_the_channel_the_page_acts_as() {
    let harness = Harness::new(None);
    harness.browser.0.lock().unwrap().signed_in = true;
    let status = harness.owner.finish_sign_in(&Active::Brand("brand".into()));
    assert_eq!(status, Some(Status::SignedIn));
    // The window of a second sign-in stays open, since that one changed nothing.
    assert_eq!(harness.owner.finish_sign_in(&Active::Owner), None);
    assert_eq!(
        harness.store.0.lock().unwrap().last(),
        Some(&(true, Some(brand())))
    );
}

#[test]
fn an_expired_session_can_be_replaced() {
    let harness = Harness::signed_in_profile();
    harness.owner.check_now();
    let sign_in = harness.owner.sign_in().unwrap();
    // Only the person's change, never a refresh, counts as a new sign-in.
    harness.owner.check_now();
    assert_eq!(harness.owner.sign_in(), Some(sign_in));
    harness.youtube.accepts(false);
    harness.owner.check_now();
    assert_eq!(harness.status(), Status::Expired);
    assert_eq!(harness.owner.sign_in(), None);
    harness.youtube.accepts(true);
    harness.owner.import(jar("file")).unwrap();
    assert_eq!(harness.owner.sign_in(), Some(sign_in + 1));
    assert_eq!(harness.owner.snapshot().1, Some(SourceKind::File));
    assert!(!harness.browser.0.lock().unwrap().signed_in);
    assert_eq!(harness.changes(), [Status::Expired, Status::SignedIn]);
}

#[test]
fn a_session_without_a_channel_adopts_the_one_the_profile_acts_as() {
    let harness = Harness::new(Some((Source::Profile, None)));
    harness.browser.0.lock().unwrap().active = Some("brand".into());
    harness.owner.start();
    assert_eq!(harness.youtube.checks(), [Some("brand".to_owned())]);
    assert_eq!(
        harness.store.0.lock().unwrap().last(),
        Some(&(true, Some(brand())))
    );
    let session = harness.owner.session().unwrap();
    assert_eq!(session.data_sync_id.as_deref(), Some("brand||user"));
}

#[test]
fn failed_pages_back_off_and_never_fold_signals() {
    let harness = Harness::new(Some((Source::Profile, None)));
    harness.browser.0.lock().unwrap().failing = true;
    harness.youtube.offline();
    harness.owner.start();
    assert_eq!(harness.loads(), 1);
    harness.tick(Duration::from_secs(30));
    let session = harness
        .owner
        .session()
        .expect("an unchecked session may still work");
    assert_eq!(harness.loads(), 1);
    // A refresh that renewed nothing does not absorb the signal, and says nothing about it.
    assert!(harness.owner.expired(session.id));
    assert_eq!(harness.loads(), 2);
    assert_eq!(harness.owner.session().unwrap().id, session.id);
    harness.tick(RETRY);
    assert_eq!(harness.loads(), 3);
    assert!(harness.changes().is_empty());
}

#[test]
fn an_expired_session_loads_no_more_pages() {
    let harness = Harness::signed_in_profile();
    harness.youtube.accepts(false);
    harness.owner.check_now();
    let loads = harness.loads();
    harness.tick(KEEP_ALIVE);
    harness.owner.check_now();
    assert!(harness.owner.session().is_none());
    assert_eq!(harness.loads(), loads);
}

#[test]
fn sign_out_clears_the_profile_for_every_source() {
    let harness = Harness::new(None);
    harness.owner.import(jar("file")).unwrap();
    harness.owner.sign_out().unwrap();
    assert_eq!(harness.browser.0.lock().unwrap().clears, 2);
}

#[test]
fn refreshes_log_their_trigger_and_outcome_and_nothing_of_the_session() {
    let harness = Harness::new(Some((Source::Profile, Some(brand()))));
    let events = crate::diagnostics::capture(|| {
        harness.owner.start();
        harness.tick(KEEP_ALIVE);
        let since = *harness.clock.lock().unwrap();
        harness.pass(Duration::from_secs(8 * 60 * 60));
        harness.owner.tick(since, Duration::from_secs(30));
        harness.owner.check_now();
        harness.pass(Duration::from_secs(6 * 60));
        assert!(harness.owner.session().is_some());
        harness.youtube.accepts(false);
        let generation = harness.owner.generation();
        assert!(!harness.owner.expired(generation));
    });
    let logged: Vec<_> = events
        .iter()
        .map(|event| match event {
            Event::Account(account) => (account.trigger, account.outcome, account.renewed),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    use AccountOutcome::{SignedIn, SignedOut};
    assert_eq!(
        logged,
        [
            (Trigger::Launch, SignedIn, true),
            (Trigger::KeepAlive, SignedIn, true),
            (Trigger::Resume, SignedIn, true),
            (Trigger::CheckNow, SignedIn, true),
            (Trigger::BeforeSave, SignedIn, true),
            (Trigger::ExpirySignal, SignedOut, true),
        ]
    );
    let text = serde_json::to_string(&events).unwrap();
    for secret in [
        "brand",
        "user",
        "secret",
        "profile",
        "LOGIN_INFO",
        "SAPISID",
        "switch",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[test]
fn a_signed_in_request_acts_as_the_chosen_channel_and_none_is_sent_signed_out() {
    for (chosen, page_id) in [(Some(brand()), Some("brand".to_owned())), (None, None)] {
        let harness = Harness::new(Some((Source::Profile, chosen)));
        harness.owner.start();
        assert!(harness.owner.signed_in());
        let (checks, loads) = (harness.youtube.checks().len(), harness.loads());
        let answer = harness
            .owner
            .browse(serde_json::json!({ "browseId": "VLUUMOchannel" }));
        assert!(matches!(answer, Answer::Http(200, _)));
        assert_eq!(harness.youtube.checks()[checks..], [page_id]);

        harness.owner.sign_out().unwrap();
        assert!(!harness.owner.signed_in());
        let answer = harness.owner.browse(serde_json::json!({}));
        assert!(matches!(answer, Answer::SignedOut));
        assert_eq!(harness.youtube.checks().len(), checks + 1);
        // A page loaded at launch is fresh enough.
        assert_eq!(harness.loads(), loads);
    }
}
