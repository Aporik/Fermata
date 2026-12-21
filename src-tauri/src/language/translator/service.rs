//! A model behind an API. It answers far slower than a model here but takes many lines at once.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use fermata_core::import::Cancel;
use fermata_core::language::Error;
use fermata_core::translation::{API_LINES, Answer, Request, Writer};

use super::plan::Work;
use super::{Engine, TranslationState, TranslationStop as Stop, Translator};
use crate::language::Result;
use crate::language::api::Session;
use crate::media::{Library, lock};

const IN_FLIGHT: usize = 2;
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// A shorter pause passes without a word.
const NOTICED: Duration = Duration::from_secs(10);
/// A service that names a later time is asked again after this.
const PATIENCE: Duration = Duration::from_secs(24 * 3600);

/// What the requests in flight learn from each other's failures.
struct Service {
    /// In a row.
    failures: u32,
    failed: Instant,
    pause: Duration,
    /// Nothing is sent before this.
    until: Instant,
    stopped: Option<Stop>,
}

impl Translator {
    /// Returns why it stopped, or `None` when the round is over. Nothing here ever loads a model
    /// on this PC, which the person did not choose.
    pub(super) fn through_a_service(
        &self,
        library: &Library,
        engine: &Engine,
        round: &Cancel,
    ) -> Option<Stop> {
        let service = Mutex::new(Service {
            failures: 0,
            failed: Instant::now(),
            pause: self.pause,
            until: Instant::now(),
            stopped: None,
        });
        // A stop ends the request beside it too.
        let live = round.child();
        std::thread::scope(|scope| {
            for _ in 1..IN_FLIGHT {
                scope.spawn(|| self.ask(library, engine, &live, &service));
            }
            self.ask(library, engine, &live, &service);
        });
        service
            .into_inner()
            .ok()
            .and_then(|service| service.stopped)
    }

    fn ask(&self, library: &Library, engine: &Engine, live: &Cancel, service: &Mutex<Service>) {
        // Kept while it works, for its open connection.
        let mut session = None;
        while self.goes_on(Some(engine), live) {
            self.report(false);
            let seen = self.refresh(library, engine);
            let paused = lock(service).until > Instant::now();
            if paused || !self.waits() {
                self.rest(Some(seen));
                continue;
            }
            let start = Instant::now();
            let (result, retry_after) = match &mut session {
                None => match self.choice.open_for_lines(live) {
                    Ok(opened) => {
                        // It has to be the connection that its answers are saved by, which the
                        // next look at the round shows.
                        session = Some(opened);
                        continue;
                    }
                    Err(error) => (Err(error), None),
                },
                Some(session) => {
                    let Some(work) = self.take(engine, API_LINES) else {
                        self.rest(Some(seen));
                        continue;
                    };
                    let mut writer = Lines {
                        translator: self,
                        batch: matches!(&work, Work::Lines(jobs) if jobs.len() > 1),
                        session,
                    };
                    let result = self.perform(library, engine, &mut writer, work);
                    (result, session.retry_after)
                }
            };
            if result.is_err() {
                session = None;
            }
            match result {
                Ok(()) => {
                    let mut service = lock(service);
                    service.failures = 0;
                    service.pause = self.pause;
                    self.show(TranslationState::Ready);
                }
                // The page went away in the middle of a batch.
                Err(Error::Cancelled) => {}
                Err(error) => {
                    let mut service = lock(service);
                    self.failed(&mut service, error, retry_after, start);
                    if service.stopped.is_some() {
                        live.cancel();
                    }
                }
            }
        }
    }

    fn failed(
        &self,
        service: &mut Service,
        error: Error,
        retry_after: Option<Duration>,
        start: Instant,
    ) {
        let reason = Stop::Api {
            problem: error.into(),
        };
        let passes = matches!(
            error,
            Error::Busy | Error::Backend | Error::Unreachable | Error::Timeout | Error::Protocol
        );
        if !passes {
            service.stopped = Some(reason);
            return;
        }
        let now = Instant::now();
        // Requests that ran beside each other fail for one reason.
        if service.failures == 0 || start >= service.failed {
            service.failures += 1;
            service.until = now + service.pause;
            service.pause = (service.pause * 2).min(LONGEST_PAUSE);
        }
        service.failed = now;
        if let Some(wait) = retry_after {
            service.until = service.until.max(now + wait.min(PATIENCE));
        }
        if service.failures > 1 || service.until > now + NOTICED {
            self.show(TranslationState::Stopped { reason });
        }
    }
}

/// The requests of one job.
struct Lines<'a> {
    translator: &'a Translator,
    session: &'a mut Session,
    /// The next request holds more than one line.
    batch: bool,
}

impl Writer for Lines<'_> {
    fn write(&mut self, request: &Request) -> Result<Answer> {
        let batch = std::mem::take(&mut self.batch);
        // A rejected batch is asked for line by line, which nobody may want any more.
        if !batch && !self.translator.wanted() {
            return Err(Error::Cancelled);
        }
        match self.session.write(request) {
            // The service may only refuse this many lines. A line alone shows whether it does.
            Err(Error::InvalidInput) if batch => Ok(Answer::unanswered()),
            result => result,
        }
    }
}
