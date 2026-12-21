//! A model behind an API. It answers far slower than a model here but takes many lines at once.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use fermata_core::import::Cancel;
use fermata_core::language::Error;
use fermata_core::translation::{Answer, Request, Writer};

use super::{Engine, TranslationState, TranslationStop as Stop, Translator};
use crate::language::Result;
use crate::language::api::Session;
use crate::language::protocol::unanswered;
use crate::media::{Library, lock};

/// Lines of one request.
const LINES: usize = 20;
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
        std::thread::scope(|scope| {
            for _ in 1..IN_FLIGHT {
                scope.spawn(|| self.ask(library, engine, round, &service));
            }
            self.ask(library, engine, round, &service);
        });
        service
            .into_inner()
            .ok()
            .and_then(|service| service.stopped)
    }

    fn ask(&self, library: &Library, engine: &Engine, round: &Cancel, service: &Mutex<Service>) {
        while self.goes_on(Some(engine), round) && lock(service).stopped.is_none() {
            self.report(false);
            let seen = self.refresh(library, engine);
            let paused = lock(service).until > Instant::now();
            if paused || !self.waits() {
                self.rest(Some(seen));
                continue;
            }
            let start = Instant::now();
            let session = (self.choice.api).open_for_lines(self.choice.purpose(), round);
            // The connection of an answer has to be the one it is saved by.
            if !self.goes_on(Some(engine), round) {
                return;
            }
            let (result, retry_after) = match session {
                Err(error) => (Err(error), None),
                Ok(session) => {
                    let Some(work) = self.take(engine, LINES) else {
                        self.rest(Some(seen));
                        continue;
                    };
                    let mut writer = Lines {
                        translator: self,
                        session,
                        first: true,
                    };
                    let result = self.perform(library, engine, &mut writer, work);
                    (result, writer.session.retry_after)
                }
            };
            match result {
                Ok(()) => {
                    let mut service = lock(service);
                    service.failures = 0;
                    service.pause = self.pause;
                    self.show(TranslationState::Ready);
                }
                // The page went away in the middle of a batch.
                Err(Error::Cancelled) => {}
                Err(error) => self.failed(&mut lock(service), error, retry_after, start),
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

/// The requests of one batch.
struct Lines<'a> {
    translator: &'a Translator,
    session: Session,
    first: bool,
}

impl Writer for Lines<'_> {
    fn write(&mut self, request: &Request) -> Result<Answer> {
        let first = std::mem::take(&mut self.first);
        // A rejected batch is asked for line by line, which nobody may want any more.
        if !first && !self.translator.wanted() {
            return Err(Error::Cancelled);
        }
        match self.session.write(request) {
            // The service may only refuse this many lines. A line alone shows whether it does.
            Err(Error::InvalidInput) if first => Ok(unanswered()),
            result => result,
        }
    }
}
