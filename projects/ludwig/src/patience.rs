//! How a command that waits outlasts a daemon that is down: it asks again, and says so.

use std::thread;
use std::time::Duration;

use ipc::ClientError;

pub const DOWN: &str = "Ludwig is down; waiting for it to come back";
pub const BACK: &str = "Ludwig is back";

/// The pause before the first retry, which doubles up to the last.
const FIRST_RETRY: Duration = Duration::from_millis(500);
const LAST_RETRY: Duration = Duration::from_secs(4);

/// Waits through the time that the daemon is down, for as long as a command waits.
pub struct Patience<'a> {
    pause: Box<dyn FnMut(Duration) + 'a>,
    tell: Box<dyn FnMut(&str) + 'a>,
}

impl Patience<'static> {
    /// Sleeps, and tells on stderr. Ctrl-C ends a sleep like any other wait.
    pub fn real() -> Self {
        Self::new(thread::sleep, |line| eprintln!("{line}"))
    }
}

impl<'a> Patience<'a> {
    pub fn new(pause: impl FnMut(Duration) + 'a, tell: impl FnMut(&str) + 'a) -> Self {
        Self {
            pause: Box::new(pause),
            tell: Box::new(tell),
        }
    }

    pub fn pause(&mut self, length: Duration) {
        (self.pause)(length);
    }

    /// The first result of `call` from a daemon that is there, whatever it is. The call
    /// must be one that may be made again: it may have reached a daemon that went away.
    pub fn call<T>(
        &mut self,
        call: impl FnMut() -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        self.call_while(ClientError::is_down, call)
    }

    /// Like [`call`](Self::call), but only while no daemon is reached: a call that one may
    /// have received, but not replied to, is not made again.
    pub fn reach<T>(
        &mut self,
        call: impl FnMut() -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        self.call_while(|error| matches!(error, ClientError::NotRunning), call)
    }

    fn call_while<T>(
        &mut self,
        again: impl Fn(&ClientError) -> bool,
        mut call: impl FnMut() -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        let mut retry = FIRST_RETRY;
        let mut down = false;
        loop {
            match call() {
                Err(error) if again(&error) => {
                    if !down {
                        (self.tell)(DOWN);
                        down = true;
                    }
                    self.pause(retry);
                    retry = (retry * 2).min(LAST_RETRY);
                }
                there => {
                    if down {
                        (self.tell)(BACK);
                    }
                    return there;
                }
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::RefCell;

    /// What a [`Patience`] did, in order: pauses and lines told.
    #[derive(Debug, Default)]
    pub struct Seen(RefCell<Vec<String>>);

    impl Seen {
        pub fn patience(&self) -> Patience<'_> {
            self.patience_and(|| {})
        }

        /// One that does `meanwhile` in each pause, after counting it.
        pub fn patience_and<'a>(&'a self, mut meanwhile: impl FnMut() + 'a) -> Patience<'a> {
            Patience::new(
                move |length| {
                    self.0.borrow_mut().push(format!("{length:?}"));
                    meanwhile();
                },
                |line| self.0.borrow_mut().push(line.to_owned()),
            )
        }

        pub fn take(&self) -> Vec<String> {
            self.0.take()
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
    fn a_daemon_that_is_there_is_not_waited_for() {
        let seen = Seen::default();
        let refused = seen
            .patience()
            .call(|| Err::<(), _>(ClientError::Refused("no".into())));
        assert_eq!(refused.unwrap_err().to_string(), "no");
        assert_eq!(seen.take(), Vec::<String>::new());
    }
}
