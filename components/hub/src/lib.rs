//! The one owner of the [`Bus`] and its log. A change is stored first, then folded
//! in, then shown to every subscriber.

use std::sync::{Arc, Mutex, MutexGuard};

use bus::view::View;
use bus::{Bus, Fact, MessageId, Refusal, Sender};
use chrono::{DateTime, TimeZone, Utc};
use fact_log::{Log, LogError};
use tokio::sync::watch;

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error(transparent)]
    Log(#[from] LogError),
}

/// A handle; clones share the same state. Recording writes to disk, so async code
/// calls those methods on a blocking thread.
#[derive(Clone)]
pub struct Hub(Arc<Mutex<Owner>>);

struct Owner {
    bus: Bus,
    log: Box<dyn Log>,
    now: Box<dyn Fn() -> DateTime<Utc> + Send>,
    show: Box<dyn Fn(&Bus) -> View + Send>,
    /// `None` once closed.
    views: Option<watch::Sender<Arc<View>>>,
}

impl Hub {
    /// Pick up where `log` left off. `now` is the clock; the view shows times in `zone`.
    pub fn open<Z>(
        log: impl Log + 'static,
        now: impl Fn() -> DateTime<Utc> + Send + 'static,
        zone: Z,
    ) -> Result<Self, LogError>
    where
        Z: TimeZone + Send + 'static,
        Z::Offset: std::fmt::Display,
    {
        let bus = Bus::replay(log.read()?);
        let views = watch::Sender::new(Arc::new(bus.view(&zone)));
        Ok(Self(Arc::new(Mutex::new(Owner {
            bus,
            log: Box::new(log),
            now: Box::new(now),
            show: Box::new(move |bus| bus.view(&zone)),
            views: Some(views),
        }))))
    }

    pub fn say(&self, sender: &Sender, text: String) -> Result<MessageId, HubError> {
        self.owner().record(|bus, now| bus.say(sender, text, now))
    }

    pub fn ask(&self, sender: &Sender, text: String) -> Result<MessageId, HubError> {
        self.owner().record(|bus, now| bus.ask(sender, text, now))
    }

    pub fn answer(&self, question: MessageId, text: String) -> Result<(), HubError> {
        self.owner()
            .record(|bus, now| Ok(((), bus.answer(question, text, now)?)))
    }

    /// The answer to a question, or `None` while it is open.
    pub fn answer_to(&self, question: MessageId) -> Result<Option<String>, Refusal> {
        let owner = self.owner();
        Ok(owner.bus.answer_to(question)?.map(str::to_owned))
    }

    /// The current view and every later one. `None` once the hub is closed.
    pub fn subscribe(&self) -> Option<watch::Receiver<Arc<View>>> {
        self.owner().views.as_ref().map(watch::Sender::subscribe)
    }

    /// End every subscription, so that nothing waits for a next view.
    pub fn close(&self) {
        self.owner().views = None;
    }

    fn owner(&self) -> MutexGuard<'_, Owner> {
        self.0.lock().expect("a change to the bus panicked")
    }
}

impl Owner {
    fn record<T>(
        &mut self,
        decide: impl FnOnce(&Bus, DateTime<Utc>) -> Result<(T, Vec<Fact>), Refusal>,
    ) -> Result<T, HubError> {
        let (outcome, facts) = decide(&self.bus, (self.now)())?;
        self.log.append(&facts)?;
        self.bus.apply(facts);
        if let Some(views) = &self.views {
            views.send_replace(Arc::new((self.show)(&self.bus)));
        }
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fact_log::MemoryLog;

    fn now() -> DateTime<Utc> {
        "2026-12-21T11:03:00Z".parse().unwrap()
    }

    fn open(log: impl Log + 'static) -> Hub {
        Hub::open(log, now, Utc).unwrap()
    }

    fn sender() -> Sender {
        Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
        }
    }

    /// Reads like an empty log, but is full.
    struct FullLog;

    impl Log for FullLog {
        fn read(&self) -> Result<Vec<Fact>, LogError> {
            Ok(Vec::new())
        }

        fn append(&mut self, _: &[Fact]) -> Result<(), LogError> {
            Err(LogError::Broken)
        }
    }

    #[test]
    fn questions_and_answers_survive_a_restart() {
        let log = MemoryLog::default();
        let hub = open(log.clone());
        let answered = hub.ask(&sender(), "Which port?".into()).unwrap();
        hub.answer(answered, "5839".into()).unwrap();
        let open_one = hub.ask(&sender(), "Merge?".into()).unwrap();
        let before = hub.subscribe().unwrap().borrow().clone();
        drop(hub);

        let hub = open(log);
        assert_eq!(*hub.subscribe().unwrap().borrow(), before);
        assert_eq!(hub.answer_to(answered), Ok(Some("5839".into())));
        assert_eq!(hub.answer_to(open_one), Ok(None));
        let next = hub.say(&sender(), "Back".into()).unwrap();
        assert!(next > open_one, "ids continue: {next}");
    }

    #[test]
    fn every_change_reaches_a_subscriber() {
        let hub = open(MemoryLog::default());
        let mut views = hub.subscribe().unwrap();
        let mut changed = || {
            let changed = views.has_changed().unwrap();
            views.mark_unchanged();
            changed
        };
        assert!(!changed());
        hub.say(&sender(), "Building".into()).unwrap();
        assert!(changed());
        let question = hub.ask(&sender(), "Merge?".into()).unwrap();
        assert!(changed());
        hub.answer(question, "Yes".into()).unwrap();
        assert!(changed());
        assert!(hub.answer(question, "No".into()).is_err());
        assert!(!changed(), "a refusal changes nothing");
    }

    #[test]
    fn a_failed_write_is_an_error_and_changes_nothing() {
        let hub = open(FullLog);
        let views = hub.subscribe().unwrap();
        let result = hub.ask(&sender(), "Merge?".into());
        assert!(matches!(result, Err(HubError::Log(LogError::Broken))));
        assert!(!views.has_changed().unwrap());
        assert!(views.borrow().questions.is_empty());
        assert!(hub.answer_to("1".parse().unwrap()).is_err());
    }

    #[test]
    fn closing_ends_the_subscriptions() {
        let hub = open(MemoryLog::default());
        let views = hub.subscribe().unwrap();
        hub.close();
        assert!(views.has_changed().is_err());
        assert!(hub.subscribe().is_none());
    }
}
