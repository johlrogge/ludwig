//! A send that is made again, after its reply was lost, is recorded once. The sender gives
//! each send a key, and keeps it for every try; the fact that records the send keeps the
//! key, so that a daemon that restarted in between knows it too.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{Bus, Fact, MessageId, Refusal, SessionId, Speaker, Value};

/// How many random bytes a key is made of.
pub const KEY_BYTES: usize = 16;

/// What a session gives one send, and every try of it: [`KEY_BYTES`] random bytes, in
/// lowercase hex. A request is [checked](Self::check) for that; the log is read as it is
/// written, so that no line is refused for its key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SendKey(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("a send key is {digits} lowercase hex digits, not {0:?}", digits = KEY_BYTES * 2)]
pub struct BadSendKey(String);

impl SendKey {
    pub fn from_bytes(bytes: [u8; KEY_BYTES]) -> Self {
        Self(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
    }

    /// Whether it has the shape of a key that a session made.
    pub fn check(&self) -> Result<(), BadSendKey> {
        let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
        if self.0.len() != KEY_BYTES * 2 || !self.0.chars().all(hex) {
            return Err(BadSendKey(self.0.clone()));
        }
        Ok(())
    }
}

impl FromStr for SendKey {
    type Err = BadSendKey;

    fn from_str(key: &str) -> Result<Self, BadSendKey> {
        let key = Self(key.to_owned());
        key.check()?;
        Ok(key)
    }
}

impl From<SendKey> for String {
    fn from(key: SendKey) -> Self {
        key.0
    }
}

impl fmt::Display for SendKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// What a send with a key recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    /// A status, a question or a document, by its number.
    Message(MessageId),
    /// A reply, a block or its end.
    Done,
}

impl Recorded {
    /// The message that a send of one recorded; another kind of send had the key first.
    pub fn message(self) -> Result<MessageId, Refusal> {
        match self {
            Self::Message(id) => Ok(id),
            Self::Done => Err(Refusal::KeyUsed),
        }
    }

    /// That a send of no message was recorded; a message had the key first.
    pub fn done(self) -> Result<(), Refusal> {
        match self {
            Self::Done => Ok(()),
            Self::Message(_) => Err(Refusal::KeyUsed),
        }
    }
}

/// What a send comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Once<T> {
    /// Its first try: what it decided, and the facts to record, with its key.
    New(T, Vec<Fact>),
    /// A try after one that was recorded: nothing more is.
    Before(Recorded),
}

impl Value {
    /// Where a send of a session keeps its key; nothing else has one.
    fn key_mut(&mut self) -> Option<&mut Option<SendKey>> {
        match self {
            Self::Status { key, .. }
            | Self::Question { key, .. }
            | Self::Document { key, .. }
            | Self::Reply { key, .. }
            | Self::Blocked { key, .. }
            | Self::Unblocked { key, .. } => Some(key),
            _ => None,
        }
    }

    /// The key of a send, and what it recorded.
    fn sent(&self) -> Option<(&SendKey, Recorded)> {
        match self {
            Self::Status { key, id, .. }
            | Self::Question { key, id, .. }
            | Self::Document { key, id, .. } => Some((key.as_ref()?, Recorded::Message(*id))),
            Self::Reply { key, .. } | Self::Blocked { key, .. } | Self::Unblocked { key, .. } => {
                Some((key.as_ref()?, Recorded::Done))
            }
            _ => None,
        }
    }
}

impl Bus {
    /// What a send of the speaker's decides, unless the speaker made it before with the
    /// same key: then what that recorded. Without a key, a send is always new. The key goes
    /// in the first fact that records a send: the block, not the coordinator's message
    /// about it; the reply, not the take before it.
    pub fn once<T>(
        &self,
        speaker: &Speaker,
        key: Option<&SendKey>,
        decide: impl FnOnce() -> Result<(T, Vec<Fact>), Refusal>,
    ) -> Result<Once<T>, Refusal> {
        let Some(key) = key else {
            let (decided, facts) = decide()?;
            return Ok(Once::New(decided, facts));
        };
        if let Some(recorded) = self.sent.get(&(speaker.session().clone(), key.clone())) {
            return Ok(Once::Before(*recorded));
        }
        let (decided, facts) = decide()?;
        let mut keyed = false;
        let facts = facts.into_iter().map(|fact| {
            let (subject, mut value, at, source, operation) = fact.into_parts();
            if let Some(slot) = value.key_mut().filter(|_| !keyed) {
                *slot = Some(key.clone());
                keyed = true;
            }
            Fact::new(subject, value, at, source, operation)
        });
        let facts = facts.collect();
        Ok(Once::New(decided, facts))
    }

    /// Fold in the key of a session's send, if it has one: the first send with it counts.
    pub(crate) fn fold_sent(&mut self, session: &SessionId, value: &Value) {
        if let Some((key, recorded)) = value.sent() {
            let sent = (session.clone(), key.clone());
            self.sent.entry(sent).or_insert(recorded);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ask, Door, RepoName, Sender, WaitsOn};
    use chrono::{DateTime, TimeZone, Utc};

    fn at(minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 26, 11, minute, 0).unwrap()
    }

    fn key(n: u8) -> SendKey {
        SendKey::from_bytes([n; KEY_BYTES])
    }

    fn of(name: &str) -> Speaker {
        let claim = Sender {
            id: format!("session-{name}").parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: name.parse().unwrap(),
        };
        Door::Shared.admit(claim, &Bus::default()).unwrap()
    }

    /// Say `text` with `key`, as a try of the send would, and record what it decides.
    fn say(bus: &mut Bus, speaker: &Speaker, key: &SendKey, text: &str) -> Once<MessageId> {
        let once = bus.once(speaker, Some(key), || {
            bus.say(speaker, None, text.into(), None, at(0))
        });
        let once = once.unwrap();
        if let Once::New(_, facts) = &once {
            bus.apply(facts.clone());
        }
        once
    }

    fn new_id<T: Copy>(once: &Once<T>) -> T {
        match once {
            Once::New(id, _) => *id,
            Once::Before(recorded) => panic!("recorded before: {recorded:?}"),
        }
    }

    #[test]
    fn a_key_is_lowercase_hex_of_sixteen_bytes() {
        let made = SendKey::from_bytes([0xab; KEY_BYTES]);
        assert_eq!(made.to_string(), "ab".repeat(KEY_BYTES));
        assert_eq!(made.to_string().parse::<SendKey>().unwrap(), made);
        for bad in ["", "ab", &"AB".repeat(KEY_BYTES), &"zz".repeat(KEY_BYTES)] {
            assert!(bad.parse::<SendKey>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_send_tried_again_with_its_key_is_recorded_once() {
        let (mut bus, mdma) = (Bus::default(), of("mdma"));
        let first = say(&mut bus, &mdma, &key(1), "Building");
        let id = new_id(&first);
        let Once::New(_, facts) = &first else {
            unreachable!()
        };
        let keyed: Vec<_> = facts.iter().filter_map(|f| f.value().sent()).collect();
        assert_eq!(keyed, [(&key(1), Recorded::Message(id))]);

        let again = say(&mut bus, &mdma, &key(1), "Building");
        assert_eq!(again, Once::Before(Recorded::Message(id)));
        assert_eq!(bus.history.len(), 1);

        let other = new_id(&say(&mut bus, &mdma, &key(2), "Building"));
        assert_ne!(other, id);
        assert_eq!(bus.history.len(), 2);
    }

    #[test]
    fn a_key_is_known_after_a_replay_and_only_to_its_session() {
        let (bus, mdma) = (Bus::default(), of("mdma"));
        let Once::New(id, facts) = bus
            .once(&mdma, Some(&key(1)), || {
                bus.say(&mdma, None, "Up".into(), None, at(0))
            })
            .unwrap()
        else {
            panic!("new")
        };
        let lines: Vec<_> = facts.iter().map(|f| f.to_line().unwrap()).collect();
        let read = lines.iter().map(|line| Fact::from_line(line).unwrap());
        let mut replayed = Bus::replay(read);
        let again = say(&mut replayed, &mdma, &key(1), "Up");
        assert_eq!(again, Once::Before(Recorded::Message(id)));

        let utsikt = of("utsikt");
        assert_ne!(new_id(&say(&mut replayed, &utsikt, &key(1), "Up")), id);
    }

    #[test]
    fn a_reply_a_block_and_its_end_tried_again_are_done_once() {
        let (mut bus, mdma, ludwig) = (Bus::default(), of("mdma"), of("ludwig"));
        let coordinator: RepoName = "ludwig".parse().unwrap();
        let ask = Ask::new(Some("mdma".parse().unwrap()), "Which?");
        let (item, facts) = bus.ask(&ludwig, ask, vec![], at(0)).unwrap();
        bus.apply(facts);

        for _ in 0..2 {
            let reply = bus.once(&mdma, Some(&key(1)), || {
                bus.reply_from(&mdma, item, "That".into(), at(1))
                    .map(|facts| ((), facts))
            });
            match reply.unwrap() {
                Once::New((), facts) => bus.apply(facts),
                Once::Before(recorded) => assert_eq!(recorded.done(), Ok(())),
            }
        }
        let blocked = |bus: &Bus| {
            bus.once(&mdma, Some(&key(2)), || {
                let facts = bus.blocked(
                    &mdma,
                    "Stuck".into(),
                    None,
                    WaitsOn::Something,
                    &coordinator,
                    at(2),
                );
                facts.map(|facts| ((), facts))
            })
        };
        let Once::New((), facts) = blocked(&bus).unwrap() else {
            panic!("new")
        };
        // The key is the block's, not the coordinator's message about it.
        let keyed: Vec<_> = facts.iter().filter_map(|f| f.value().sent()).collect();
        assert_eq!(keyed, [(&key(2), Recorded::Done)]);
        bus.apply(facts);
        assert_eq!(blocked(&bus).unwrap(), Once::Before(Recorded::Done));
        assert_eq!(bus.untaken(&ludwig).count(), 1);

        let refused = say(&mut bus, &mdma, &key(2), "Up");
        let Once::Before(recorded) = refused else {
            panic!("new")
        };
        assert_eq!(recorded.message(), Err(Refusal::KeyUsed));
    }

    #[test]
    fn a_send_without_a_key_is_always_new() {
        let (mut bus, mdma) = (Bus::default(), of("mdma"));
        for _ in 0..2 {
            let once = bus.once(&mdma, None, || {
                bus.say(&mdma, None, "Up".into(), None, at(0))
            });
            let Once::New(_, facts) = once.unwrap() else {
                panic!("new")
            };
            assert!(facts.iter().all(|f| f.value().sent().is_none()));
            bus.apply(facts);
        }
        assert_eq!(bus.history.len(), 2);
    }

    #[test]
    fn a_send_is_read_with_its_key_and_lines_from_before_keys_still_read() {
        let key = "0123456789abcdef0123456789abcdef";
        for line in [
            format!(
                r#"["s",{{"t":"Status","v":{{"id":1,"text":"Up","key":"{key}"}}}},"2026-12-26T11:00:00Z","session","Assert"]"#
            ),
            format!(
                r#"["s",{{"t":"Question","v":{{"id":2,"text":"?","files":[],"key":"{key}"}}}},"2026-12-26T11:00:00Z","session","Assert"]"#
            ),
            format!(
                r#"["s",{{"t":"Reply","v":{{"item":2,"text":"Yes","key":"{key}"}}}},"2026-12-26T11:00:00Z","session","Assert"]"#
            ),
            format!(
                r#"["s",{{"t":"Unblocked","v":{{"key":"{key}"}}}},"2026-12-26T11:00:00Z","session","Assert"]"#
            ),
            r#"["s",{"t":"Status","v":{"id":1,"text":"Up"}},"2026-12-26T11:00:00Z","session","Assert"]"#.into(),
        ] {
            let fact = Fact::from_line(&line).unwrap();
            assert_eq!(fact.to_line().unwrap(), line);
        }
        let odd = r#"["s",{"t":"Status","v":{"id":1,"text":"Up","key":"x"}},"2026-12-26T11:00:00Z","session","Assert"]"#;
        let fact = Fact::from_line(odd).unwrap();
        assert_eq!(
            fact.to_line().unwrap(),
            odd,
            "a key of any shape still loads"
        );
        let (recorded, _) = Bus::replay([fact]).sent.into_iter().next().unwrap();
        assert_eq!(recorded.1.to_string(), "x");
        let old = include_str!("../tests/old.jsonl");
        let facts = old.lines().map(|line| Fact::from_line(line).unwrap());
        assert!(Bus::replay(facts).sent.is_empty());
    }
}
