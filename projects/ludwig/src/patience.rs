//! How a command that waits outlasts a daemon that is down, or stuck for a while: it asks
//! again, and says so.

use std::thread;
use std::time::{Duration, Instant};

use ipc::ClientError;

pub const DOWN: &str = "Ludwig is down; waiting for it to come back";
pub const STUCK: &str = "Ludwig didn't reply in time; asking again";
pub const BACK: &str = "Ludwig is back";

/// The pause before the first retry, which doubles up to the last.
const FIRST_RETRY: Duration = Duration::from_millis(500);
const LAST_RETRY: Duration = Duration::from_secs(4);

/// How long a send is made again, in all, before it is given up: a session waits for it
/// in the foreground. No try begins after it.
pub const SEND_LIMIT: Duration = Duration::from_secs(120);

/// Waits through the time that the daemon is down, for as long as a command waits.
pub struct Patience<'a> {
    pause: Box<dyn FnMut(Duration) + 'a>,
    tell: Box<dyn FnMut(&str) + 'a>,
    /// The time since some moment, which only goes forward.
    clock: Box<dyn Fn() -> Duration + 'a>,
}

/// How long calls are made again, and what is said meanwhile.
#[derive(Clone, Copy)]
struct Lasting {
    /// In all, from the first call; none for a wait.
    limit: Option<Duration>,
    /// Whether each call again is told, or only a change of why.
    tell_each: bool,
}

/// What waits for its answer waits as long as it takes.
const WAIT: Lasting = Lasting {
    limit: None,
    tell_each: false,
};

const SEND: Lasting = Lasting {
    limit: Some(SEND_LIMIT),
    tell_each: true,
};

impl Patience<'static> {
    /// Sleeps, and tells on stderr. Ctrl-C ends a sleep like any other wait.
    pub fn real() -> Self {
        Self::new(thread::sleep, |line| eprintln!("{line}"))
    }
}

impl<'a> Patience<'a> {
    pub fn new(pause: impl FnMut(Duration) + 'a, tell: impl FnMut(&str) + 'a) -> Self {
        let start = Instant::now();
        Self {
            pause: Box::new(pause),
            tell: Box::new(tell),
            clock: Box::new(move || start.elapsed()),
        }
    }

    /// The same, but it goes by this clock.
    #[cfg(test)]
    pub fn with_clock(self, clock: impl Fn() -> Duration + 'a) -> Self {
        let clock = Box::new(clock);
        Self { clock, ..self }
    }

    pub fn pause(&mut self, length: Duration) {
        (self.pause)(length);
    }

    /// The first reply to `call` from a daemon that is there, whatever it is. The call
    /// must be one that may be made again: it may have reached a daemon that went away, or
    /// one that replied too late.
    pub fn call<T>(
        &mut self,
        call: impl FnMut() -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        let again = |error: &ClientError| match error {
            error if error.is_down() => Some(DOWN),
            ClientError::NoReply(_) => Some(STUCK),
            _ => None,
        };
        self.call_while(again, WAIT, call)
    }

    /// Like [`call`](Self::call), but only while the daemon is down: for a call that hands
    /// something out once, which a reply that came too late would have lost.
    pub fn call_while_down<T>(
        &mut self,
        call: impl FnMut() -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        self.call_while(|error| error.is_down().then_some(DOWN), WAIT, call)
    }

    /// Like [`call`](Self::call), but a daemon that isn't there for the first try isn't
    /// waited for. Once a try may have reached one, the call is made again until a daemon
    /// replies, saying so each time, for at most [`SEND_LIMIT`]: for a send whose key, the
    /// same in every try, has it recorded once. Then it is given up.
    pub fn send<T>(
        &mut self,
        call: impl FnMut() -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        let mut reached = false;
        let again = |error: &ClientError| {
            reached |= !matches!(error, ClientError::NotRunning);
            match error {
                _ if !reached => None,
                error if error.is_down() => Some(DOWN),
                ClientError::NoReply(_) => Some(STUCK),
                _ => None,
            }
        };
        self.call_while(again, SEND, call)
    }

    /// Like [`call`](Self::call), but only while no daemon is reached: a call that one may
    /// have received, but not replied to, is not made again.
    pub fn reach<T>(
        &mut self,
        call: impl FnMut() -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        self.call_while(
            |error| matches!(error, ClientError::NotRunning).then_some(DOWN),
            WAIT,
            call,
        )
    }

    /// `again` tells why an error is followed by another call, if it is.
    fn call_while<T>(
        &mut self,
        mut again: impl FnMut(&ClientError) -> Option<&'static str>,
        lasting: Lasting,
        mut call: impl FnMut() -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        let began = (self.clock)();
        let mut retry = FIRST_RETRY;
        let mut told = None;
        loop {
            let result = call();
            let Some(why) = result.as_ref().err().and_then(&mut again) else {
                if told.is_some() {
                    (self.tell)(BACK);
                }
                return result;
            };
            let tried = (self.clock)().saturating_sub(began);
            let left = lasting.limit.map(|limit| limit.saturating_sub(tried));
            if left == Some(Duration::ZERO) {
                let last = Box::new(result.err().expect("an error calls again"));
                return Err(ClientError::GaveUp { tried, last });
            }
            if lasting.tell_each || told != Some(why) {
                (self.tell)(why);
                told = Some(why);
            }
            self.pause(left.map_or(retry, |left| retry.min(left)));
            retry = (retry * 2).min(LAST_RETRY);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// What a [`Patience`] did, in order: pauses and lines told. Its clock goes by the
    /// pauses, and by what the test [passes](Self::pass).
    #[derive(Debug, Default)]
    pub struct Seen {
        did: RefCell<Vec<String>>,
        now: Cell<Duration>,
    }

    impl Seen {
        pub fn patience(&self) -> Patience<'_> {
            self.patience_and(|| {})
        }

        /// One that does `meanwhile` in each pause, after counting it.
        pub fn patience_and<'a>(&'a self, mut meanwhile: impl FnMut() + 'a) -> Patience<'a> {
            Patience::new(
                move |length| {
                    self.did.borrow_mut().push(format!("{length:?}"));
                    self.pass(length);
                    meanwhile();
                },
                |line| self.did.borrow_mut().push(line.to_owned()),
            )
            .with_clock(|| self.now.get())
        }

        /// Time goes by, as in a call.
        pub fn pass(&self, length: Duration) {
            self.now.set(self.now.get() + length);
        }

        pub fn take(&self) -> Vec<String> {
            self.did.take()
        }
    }

    #[test]
    fn a_daemon_that_is_down_is_waited_for_and_told_once_each_way() {
        let downs = (0..7).map(|_| Err(ClientError::NotRunning));
        let mut replies = downs.chain([Ok(7)]);
        let seen = Seen::default();
        let got = seen.patience().call(|| replies.next().unwrap());
        assert_eq!(got.unwrap(), 7);
        let pauses = ["500ms", "1s", "2s", "4s", "4s", "4s", "4s"];
        let expected: Vec<_> = [DOWN].into_iter().chain(pauses).chain([BACK]).collect();
        assert_eq!(seen.take(), expected);
    }

    #[test]
    fn only_a_call_that_reached_no_daemon_is_made_again_when_reaching() {
        let lost = || Err(ClientError::Lost(nng::Error::ConnectionReset));
        let mut replies = [Err(ClientError::NotRunning), lost(), Ok(7)].into_iter();
        let seen = Seen::default();
        let got = seen.patience().reach(|| replies.next().unwrap());
        assert!(matches!(got, Err(ClientError::Lost(_))));
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);

        let mut replies = [lost(), Ok(7)].into_iter();
        let got = seen.patience().call(|| replies.next().unwrap());
        assert_eq!(got.unwrap(), 7);
    }

    #[test]
    fn a_daemon_that_does_not_reply_in_time_is_asked_again_but_not_reached_again() {
        let stuck = || Err(ClientError::NoReply(nng::Error::TimedOut));
        let down = || Err(ClientError::NotRunning);
        let mut replies = [stuck(), stuck(), down(), stuck(), Ok(7)].into_iter();
        let seen = Seen::default();
        let got = seen.patience().call(|| replies.next().unwrap());
        assert_eq!(got.unwrap(), 7);
        let told = [STUCK, "500ms", "1s", DOWN, "2s", STUCK, "4s", BACK];
        assert_eq!(seen.take(), told);

        let mut replies = [down(), stuck(), Ok(7)].into_iter();
        let got = seen.patience().reach(|| replies.next().unwrap());
        assert!(matches!(got, Err(ClientError::NoReply(_))));
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);

        let mut replies = [down(), stuck(), Ok(7)].into_iter();
        let got = seen.patience().call_while_down(|| replies.next().unwrap());
        assert!(matches!(got, Err(ClientError::NoReply(_))));
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
    }

    #[test]
    fn a_send_is_made_again_only_once_a_try_may_have_reached_a_daemon() {
        let down = || Err(ClientError::NotRunning);
        let stuck = || Err(ClientError::NoReply(nng::Error::TimedOut));
        let lost = || Err(ClientError::Lost(nng::Error::ConnectionReset));
        let seen = Seen::default();
        let mut replies = [down(), Ok(7)].into_iter();
        let got = seen.patience().send(|| replies.next().unwrap());
        assert!(matches!(got, Err(ClientError::NotRunning)), "{got:?}");
        assert_eq!(seen.take(), Vec::<String>::new());

        let mut replies = [stuck(), down(), lost(), stuck(), Ok(7)].into_iter();
        let got = seen.patience().send(|| replies.next().unwrap());
        assert_eq!(got.unwrap(), 7);
        let told = [STUCK, "500ms", DOWN, "1s", DOWN, "2s", STUCK, "4s", BACK];
        assert_eq!(seen.take(), told);

        let refused = || Err(ClientError::Refused("no".into()));
        let mut replies = [lost(), refused(), Ok(7)].into_iter();
        let got = seen.patience().send(|| replies.next().unwrap());
        assert_eq!(got.unwrap_err().to_string(), "no");
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
    }

    #[test]
    fn a_send_is_given_up_after_its_limit_and_a_wait_is_not() {
        let stuck = || Err::<u8, _>(ClientError::NoReply(nng::Error::TimedOut));
        let seen = Seen::default();
        let mut calls = 0;
        // Each try takes as long as the client gives a reply.
        let got = seen.patience().send(|| {
            calls += 1;
            seen.pass(Duration::from_secs(5));
            stuck()
        });
        let did = seen.take();
        let Err(ClientError::GaveUp { tried, last }) = got else {
            panic!("{got:?}")
        };
        // No try begins after the limit; the last one takes its time.
        assert_eq!(tried, Duration::from_millis(122_500));
        assert!(matches!(*last, ClientError::NoReply(_)), "{last}");
        // 5s a try, and 0.5 + 1 + 2 + 4 + 4… between them.
        assert_eq!(calls, 15);
        assert_eq!(did.iter().filter(|line| *line == STUCK).count(), 14);
        assert_eq!(did[..4], [STUCK, "500ms", STUCK, "1s"]);
        assert_eq!(did[did.len() - 2..], [STUCK, "4s"]);
        let error = ClientError::GaveUp { tried, last }.to_string();
        for said in ["stuck", "may or may not be recorded", "may record it twice"] {
            assert!(error.contains(said), "{error}");
        }

        let got = seen.patience().send(stuck);
        let Err(ClientError::GaveUp { tried, .. }) = got else {
            panic!("{got:?}")
        };
        assert_eq!(tried, SEND_LIMIT, "tries that take no time");
        let did = seen.take();
        assert_eq!(
            did[did.len() - 2..],
            [STUCK, "500ms"],
            "the last pause is cut"
        );

        let mut replies = (0..40).map(|_| stuck()).chain([Ok(7)]);
        let got = seen.patience().call(|| {
            seen.pass(Duration::from_secs(5));
            replies.next().unwrap()
        });
        assert_eq!(got.unwrap(), 7, "a wait waits for good");
        let did = seen.take();
        assert_eq!(did.iter().filter(|line| *line == STUCK).count(), 1);
    }

    #[test]
    fn a_daemon_that_is_there_is_not_waited_for() {
        let seen = Seen::default();
        let refused = seen
            .patience()
            .call(|| Err::<(), _>(ClientError::Refused("no".into())));
        assert_eq!(refused.unwrap_err().to_string(), "no");
        assert_eq!(seen.take(), Vec::<String>::new());
    }
}
