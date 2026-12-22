use std::fmt;

use chrono::{DateTime, TimeDelta, Utc};
use subtle::ConstantTimeEq;

use crate::Random;

/// How long a code can be used.
pub const LIFETIME: TimeDelta = TimeDelta::minutes(5);

/// How many wrong codes kill the one that is open.
pub const TRIES: u8 = 5;

pub const CODE_LENGTH: usize = 8;

/// RFC 4648 base32: no 0, 1, 8 or 9 to mistake for O, I, B or g.
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// What the operator types on a new device: 8 base32 characters, 40 random bits.
#[derive(Clone, PartialEq, Eq)]
pub struct Code([u8; CODE_LENGTH]);

impl Code {
    fn new(random: &mut dyn Random) -> Self {
        let mut bytes = [0; 5];
        random.fill(&mut bytes);
        let bits = bytes.iter().fold(0u64, |bits, &b| bits << 8 | u64::from(b));
        let mut code = [0; CODE_LENGTH];
        for (i, c) in code.iter_mut().enumerate() {
            let index = (bits >> (5 * (CODE_LENGTH - 1 - i))) & 0x1f;
            *c = ALPHABET[index as usize];
        }
        Self(code)
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("base32 is ASCII")
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Doesn't show the code: it pairs a device.
impl fmt::Debug for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Code(…)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    #[error("that is not the code")]
    Wrong,
    #[error("the code has expired; ask for a new one on the computer")]
    Expired,
    #[error("the code was used, or tried too often; ask for a new one on the computer")]
    Spent,
}

#[derive(Debug)]
enum State {
    /// No code was ever given out.
    None,
    Open {
        code: Code,
        until: DateTime<Utc>,
        wrong: u8,
    },
    Expired,
    /// Used, or tried too often.
    Spent,
}

/// The one pairing code that can be used now, if any. In memory only: a restart ends it.
pub struct Pairing {
    random: Box<dyn Random>,
    state: State,
}

impl Pairing {
    pub fn new(random: impl Random + 'static) -> Self {
        Self {
            random: Box::new(random),
            state: State::None,
        }
    }

    /// A new code, for [`LIFETIME`] from `now`. The one before it is dead.
    pub fn issue(&mut self, now: DateTime<Utc>) -> Code {
        let code = Code::new(&mut *self.random);
        self.state = State::Open {
            code: code.clone(),
            until: now + LIFETIME,
            wrong: 0,
        };
        code
    }

    /// Spend the code, if `typed` is it. Case and spaces don't matter.
    pub fn redeem(&mut self, typed: &str, now: DateTime<Utc>) -> Result<(), PairError> {
        if let State::Open { until, .. } = self.state
            && now >= until
        {
            self.state = State::Expired;
        }
        match &mut self.state {
            State::None => Err(PairError::Wrong),
            State::Expired => Err(PairError::Expired),
            State::Spent => Err(PairError::Spent),
            State::Open { code, wrong, .. } => {
                let typed: Vec<u8> = typed
                    .bytes()
                    .filter(|b| !b.is_ascii_whitespace())
                    .map(|b| b.to_ascii_uppercase())
                    .collect();
                if bool::from(typed.as_slice().ct_eq(&code.0)) {
                    self.state = State::Spent;
                    return Ok(());
                }
                *wrong += 1;
                if *wrong >= TRIES {
                    self.state = State::Spent;
                }
                Err(PairError::Wrong)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Counting;

    fn at(minutes: i64) -> DateTime<Utc> {
        let start: DateTime<Utc> = "2026-12-22T10:00:00Z".parse().unwrap();
        start + TimeDelta::minutes(minutes)
    }

    #[test]
    fn a_code_is_eight_base32_characters_from_forty_random_bits() {
        let mut pairing = Pairing::new(Counting(0));
        // RFC 4648 base32 of 00 01 02 03 04.
        assert_eq!(pairing.issue(at(0)).as_str(), "AAAQEAYE");
        let next = pairing.issue(at(0));
        assert_eq!(next.as_str().len(), CODE_LENGTH);
        assert!(next.as_str().bytes().all(|b| ALPHABET.contains(&b)));
        assert_eq!(format!("{next:?}"), "Code(…)");
    }

    #[test]
    fn a_code_works_once() {
        let mut pairing = Pairing::new(Counting(0));
        assert_eq!(pairing.redeem("AAAQEAYE", at(0)), Err(PairError::Wrong));
        let code = pairing.issue(at(0)).to_string();
        let typed = format!(" {} ", code.to_lowercase());
        assert_eq!(pairing.redeem(&typed, at(4)), Ok(()));
        assert_eq!(pairing.redeem(&code, at(4)), Err(PairError::Spent));
    }

    #[test]
    fn a_code_expires_after_five_minutes() {
        let mut pairing = Pairing::new(Counting(0));
        let code = pairing.issue(at(0)).to_string();
        assert_eq!(pairing.redeem(&code, at(5)), Err(PairError::Expired));
        assert_eq!(pairing.redeem(&code, at(1)), Err(PairError::Expired));
        let code = pairing.issue(at(5)).to_string();
        assert_eq!(pairing.redeem(&code, at(9)), Ok(()));
    }

    #[test]
    fn five_wrong_tries_kill_a_code() {
        let mut pairing = Pairing::new(Counting(0));
        let code = pairing.issue(at(0)).to_string();
        for _ in 1..TRIES {
            assert_eq!(pairing.redeem("WRONGONE", at(0)), Err(PairError::Wrong));
        }
        assert_eq!(pairing.redeem("", at(0)), Err(PairError::Wrong));
        assert_eq!(pairing.redeem(&code, at(0)), Err(PairError::Spent));
    }

    #[test]
    fn a_new_code_ends_the_one_before() {
        let mut pairing = Pairing::new(Counting(0));
        let first = pairing.issue(at(0)).to_string();
        let second = pairing.issue(at(0)).to_string();
        assert_ne!(first, second);
        assert_eq!(pairing.redeem(&first, at(0)), Err(PairError::Wrong));
        assert_eq!(pairing.redeem(&second, at(0)), Ok(()));
    }
}
