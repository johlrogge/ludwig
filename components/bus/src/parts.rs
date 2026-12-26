//! What a question asks, in one part or in several, and what the operator answered of it.
//! A question without parts is one part, without a text of its own: the question's.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use issue::IssueNumber;
use serde::{Deserialize, Serialize};

use crate::{Answer, BadOptions, MessageId, Options, Refusal, RepoName, State, Value};

/// The most parts a question may have.
pub const MOST_PARTS: usize = 8;

/// The most characters in the text of one part.
pub const LONGEST_PART: usize = 1000;

/// The most characters in the answer to one part, or its draft, through the page's form.
pub const LONGEST_ANSWER: usize = 1000;

/// A part of a question, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PartNo(u32);

impl PartNo {
    pub const FIRST: Self = Self(1);

    /// The part at this place in the list, which counts from 0.
    fn at(index: usize) -> Self {
        Self(u32::try_from(index).map_or(u32::MAX, |n| n.saturating_add(1)))
    }
}

impl fmt::Display for PartNo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for PartNo {
    type Err = std::num::ParseIntError;

    fn from_str(part: &str) -> Result<Self, Self::Err> {
        part.parse().map(Self)
    }
}

/// One part of a question in several, as the log has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub text: String,
    /// The answers it offers.
    #[serde(default, skip_serializing_if = "Options::is_empty")]
    pub options: Options,
}

/// What a question asks: one part, the question itself, with the answers it offers; or
/// from 2 to [`MOST_PARTS`] parts, each with a text and answers of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parts {
    One(Options),
    Many(Vec<Part>),
}

impl Default for Parts {
    fn default() -> Self {
        Self::One(Options::default())
    }
}

/// Why the parts of a question, or the answers to them, were not accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BadParts {
    #[error(
        "a question in parts has at least 2: ask a single part as the question itself, with its \
         options"
    )]
    TooFew,
    #[error("{0} parts are too many: a question has at most {MOST_PARTS}")]
    TooMany(usize),
    #[error("part {0} is empty")]
    Empty(PartNo),
    #[error("part {0} is longer than {LONGEST_PART} characters")]
    TooLong(PartNo),
    #[error("part {part}: {why}")]
    Options { part: PartNo, why: BadOptions },
    #[error(
        "an option before the first part belongs to no part: give each option right after the \
         part that it answers"
    )]
    Loose,
    #[error("parts are for questions to the operator: the repo {0} sees no answer boxes")]
    ToARepo(RepoName),
    #[error("no part is answered")]
    NoAnswer,
    #[error("part {0} is answered twice")]
    Twice(PartNo),
    #[error("the answer to part {0} is longer than {LONGEST_ANSWER} characters")]
    AnswerTooLong(PartNo),
    #[error("the draft of part {0} is longer than {LONGEST_ANSWER} characters")]
    DraftTooLong(PartNo),
}

impl Parts {
    /// As a session asks: options without any part are those of the question itself; with
    /// parts, each option belongs to one of them.
    pub fn new(loose: Vec<String>, parts: Vec<(String, Vec<String>)>) -> Result<Self, Refusal> {
        if parts.is_empty() {
            return Ok(Self::One(Options::new(loose)?));
        }
        if !loose.is_empty() {
            return Err(BadParts::Loose.into());
        }
        if parts.len() > MOST_PARTS {
            return Err(BadParts::TooMany(parts.len()).into());
        }
        if parts.len() < 2 {
            return Err(BadParts::TooFew.into());
        }
        let part = |(index, (text, options)): (usize, (String, Vec<String>))| {
            let part = PartNo::at(index);
            if text.trim().is_empty() {
                return Err(BadParts::Empty(part));
            }
            if text.chars().count() > LONGEST_PART {
                return Err(BadParts::TooLong(part));
            }
            let options = Options::new(options).map_err(|why| BadParts::Options { part, why })?;
            Ok(Part { text, options })
        };
        let parts = parts.into_iter().enumerate().map(part);
        Ok(Self::Many(parts.collect::<Result<_, _>>()?))
    }

    /// As the log has it: `parts` if there are any, else the question itself with its
    /// `options`. Read as written, since the log holds nothing else.
    pub fn read(options: Options, parts: Vec<Part>) -> Self {
        if parts.is_empty() {
            Self::One(options)
        } else {
            Self::Many(parts)
        }
    }

    /// The other way of [`Parts::read`]: one of the two is always empty.
    pub fn written(self) -> (Options, Vec<Part>) {
        match self {
            Self::One(options) => (options, Vec::new()),
            Self::Many(parts) => (Options::default(), parts),
        }
    }

    /// Each part, with its text if it has one of its own, and the answers it offers.
    pub fn each(&self) -> impl Iterator<Item = (PartNo, Option<&str>, &Options)> {
        let (one, many) = match self {
            Self::One(options) => (Some((PartNo::FIRST, None, options)), &[][..]),
            Self::Many(parts) => (None, parts.as_slice()),
        };
        let many = many.iter().enumerate();
        let many =
            many.map(|(index, part)| (PartNo::at(index), Some(part.text.as_str()), &part.options));
        one.into_iter().chain(many)
    }

    /// Whether it has several parts, each with a text of its own.
    pub fn in_parts(&self) -> bool {
        matches!(self, Self::Many(_))
    }

    fn contains(&self, part: PartNo) -> bool {
        self.each().any(|(n, _, _)| n == part)
    }

    /// The fact that records answers to these parts, which [`Answers::check`] took.
    fn answered(&self, item: MessageId, filled: Filled) -> Value {
        let answers = filled.0.into_iter();
        match self {
            Self::One(_) => Value::Reply {
                item,
                text: answers.map(|(_, text)| text).collect(),
                key: None,
            },
            Self::Many(_) => Value::Answered {
                item,
                answers: answers
                    .map(|(part, text)| PartAnswer { part, text })
                    .collect(),
            },
        }
    }
}

/// The answer to one part, as the log has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartAnswer {
    pub part: PartNo,
    pub text: String,
}

/// What the operator answers at once: some parts of a question, each once, none blank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filled(Vec<(PartNo, String)>);

impl Filled {
    pub fn new(answers: Vec<(PartNo, String)>) -> Result<Self, Refusal> {
        if answers.is_empty() {
            return Err(BadParts::NoAnswer.into());
        }
        let mut seen = BTreeSet::new();
        for (part, text) in &answers {
            if text.trim().is_empty() {
                return Err(Refusal::EmptyText);
            }
            if !seen.insert(*part) {
                return Err(BadParts::Twice(*part).into());
            }
        }
        Ok(Self(answers))
    }

    /// The answer to a question in one part.
    pub fn one(text: String) -> Result<Self, Refusal> {
        Self::new(vec![(PartNo::FIRST, text)])
    }

    /// Refuses an answer longer than [`LONGEST_ANSWER`].
    pub(crate) fn bounded(self) -> Result<Self, Refusal> {
        match self
            .0
            .iter()
            .find(|(_, text)| text.chars().count() > LONGEST_ANSWER)
        {
            Some((part, _)) => Err(BadParts::AnswerTooLong(*part).into()),
            None => Ok(self),
        }
    }
}

/// A question as a session puts it, without its files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    /// The operator unless it names a repo.
    pub to: Option<RepoName>,
    pub text: String,
    /// An issue of the speaker's repo.
    pub issue: Option<IssueNumber>,
    pub parts: Parts,
}

impl Ask {
    /// In one part, without an issue or options.
    pub fn new(to: Option<RepoName>, text: impl Into<String>) -> Self {
        Self {
            to,
            text: text.into(),
            ..Self::default()
        }
    }

    /// Refuses options and parts on a question to a repo: only the page shows them.
    pub fn check(&self) -> Result<(), Refusal> {
        let Some(repo) = &self.to else {
            return Ok(());
        };
        match &self.parts {
            Parts::One(options) if options.is_empty() => Ok(()),
            Parts::One(_) => Err(BadOptions::ToARepo(repo.clone()).into()),
            Parts::Many(_) => Err(BadParts::ToARepo(repo.clone()).into()),
        }
    }
}

/// How far a question to the operator has come: the answers to its parts, by part, each
/// with its time, the submit that gave it, and the texts it had before it was amended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answers {
    parts: Parts,
    given: BTreeMap<PartNo, Given>,
    /// How many facts gave answers.
    submits: u32,
    /// Whether the operator put it off.
    later: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Given {
    pub(crate) text: String,
    pub(crate) at: DateTime<Utc>,
    /// The first submit is 1.
    pub(crate) submit: u32,
    /// The texts it had before, oldest first; none unless it was amended.
    pub(crate) was: Vec<Earlier>,
    /// The latest amendment, if there was one.
    pub(crate) amended: Option<Amendment>,
}

/// A text that an answer had before it was amended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Earlier {
    pub(crate) text: String,
    /// When it was given: answered or amended.
    pub(crate) at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Amendment {
    pub(crate) at: DateTime<Utc>,
    /// The operator's message that told the repo of it.
    pub(crate) notice: MessageId,
}

impl Given {
    /// When it got the text it has now.
    fn since(&self) -> DateTime<Utc> {
        self.amended.map_or(self.at, |amended| amended.at)
    }
}

impl Answers {
    pub(crate) fn new(parts: Parts) -> Self {
        Self {
            parts,
            given: BTreeMap::new(),
            submits: 0,
            later: false,
        }
    }

    pub(crate) fn parts(&self) -> &Parts {
        &self.parts
    }

    pub(crate) fn given(&self, part: PartNo) -> Option<&Given> {
        self.given.get(&part)
    }

    fn open(&self) -> impl Iterator<Item = (PartNo, Option<&str>)> {
        let open = self
            .parts
            .each()
            .filter(|(n, _, _)| !self.given.contains_key(n));
        open.map(|(n, text, _)| (n, text))
    }

    /// Open until every part is answered; closed when the last of them was.
    pub(crate) fn state(&self) -> State<()> {
        let last = self.given.values().map(|given| given.at).max();
        match (self.open().next(), last) {
            (None, Some(at)) => State::Closed { at, reply: () },
            _ => State::Open { later: self.later },
        }
    }

    /// Does nothing to a closed question.
    pub(crate) fn put_off(&mut self, later: bool) {
        if matches!(self.state(), State::Open { .. }) {
            self.later = later;
        }
    }

    /// Folds in one fact's answers; parts that aren't there or were answered are skipped.
    /// Whether that closed the question.
    pub(crate) fn give(
        &mut self,
        answers: impl IntoIterator<Item = (PartNo, String)>,
        at: DateTime<Utc>,
    ) -> bool {
        if matches!(self.state(), State::Closed { .. }) {
            return false;
        }
        let submit = self.submits + 1;
        for (part, text) in answers {
            if self.parts.contains(part) && !self.given.contains_key(&part) {
                let given = Given {
                    text,
                    at,
                    submit,
                    was: Vec::new(),
                    amended: None,
                };
                self.given.insert(part, given);
                self.submits = submit;
            }
        }
        matches!(self.state(), State::Closed { .. })
    }

    /// Folds in an amendment of an answer; a part without one is skipped. The submits and
    /// the time it closed stay as they were: it is the same answer, in other words.
    pub(crate) fn amend(
        &mut self,
        part: PartNo,
        text: String,
        at: DateTime<Utc>,
        notice: MessageId,
    ) {
        if let Some(given) = self.given.get_mut(&part) {
            let earlier = Earlier {
                at: given.since(),
                text: std::mem::replace(&mut given.text, text),
            };
            given.was.push(earlier);
            given.amended = Some(Amendment { at, notice });
        }
    }

    /// The answer that `text` would amend: refuses a part that the question doesn't have,
    /// that has no answer, or whose answer is that text already.
    pub(crate) fn amendable(
        &self,
        item: MessageId,
        part: PartNo,
        text: &str,
    ) -> Result<&Given, Refusal> {
        if !self.parts.contains(part) {
            return Err(Refusal::UnknownPart { item, part });
        }
        let given = self
            .given
            .get(&part)
            .ok_or(Refusal::NotAnswered { item, part })?;
        if given.text == text {
            return Err(Refusal::SameAnswer { item, part });
        }
        Ok(given)
    }

    /// The fact that records these answers, if the question takes them.
    pub(crate) fn answer(&self, item: MessageId, filled: Filled) -> Result<Value, Refusal> {
        self.open_parts(item, filled.0.iter().map(|(part, _)| *part))?;
        Ok(self.parts.answered(item, filled))
    }

    /// Refuses a part that the question doesn't have, or that is answered.
    pub(crate) fn open_parts(
        &self,
        item: MessageId,
        parts: impl IntoIterator<Item = PartNo>,
    ) -> Result<(), Refusal> {
        for part in parts {
            if !self.parts.contains(part) {
                return Err(Refusal::UnknownPart { item, part });
            }
            if self.given.contains_key(&part) {
                return Err(Refusal::PartAnswered { item, part });
            }
        }
        Ok(())
    }

    /// Where it stands, for the session that asked.
    pub(crate) fn answer_to(&self) -> Answer {
        if self.submits == 0 {
            return Answer::Open { later: self.later };
        }
        match &self.parts {
            Parts::One(_) => {
                let given = self.given.values().next();
                Answer::Closed {
                    reply: given.map(|given| given.text.clone()),
                    amended: given.is_some_and(|given| given.amended.is_some()),
                }
            }
            Parts::Many(_) => Answer::Parts {
                given: self
                    .parts
                    .each()
                    .filter_map(|(part, text, _)| {
                        let given = self.given.get(&part)?;
                        Some(GivenPart {
                            part,
                            text: text.unwrap_or_default().to_owned(),
                            answer: given.text.clone(),
                            submit: given.submit,
                            amended: given.amended.is_some(),
                        })
                    })
                    .collect(),
                open: self
                    .open()
                    .map(|(part, text)| OpenPart {
                        part,
                        text: text.unwrap_or_default().to_owned(),
                    })
                    .collect(),
                later: self.later,
            },
        }
    }
}

/// An answered part, for the session that asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GivenPart {
    pub part: PartNo,
    /// What the part asks.
    pub text: String,
    pub answer: String,
    /// Which of the operator's submits gave it; the first is 1. An amendment is none.
    pub submit: u32,
    /// Whether the operator amended it: `answer` is the latest text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub amended: bool,
}

/// A part that still waits for its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenPart {
    pub part: PartNo,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn many(texts: &[&str]) -> Result<Parts, Refusal> {
        let parts = texts.iter().map(|&t| (t.to_owned(), vec![])).collect();
        Parts::new(vec![], parts)
    }

    fn at(minute: u32) -> DateTime<Utc> {
        use chrono::TimeZone;
        Utc.with_ymd_and_hms(2026, 12, 21, 11, minute, 0).unwrap()
    }

    fn no(n: u32) -> PartNo {
        PartNo(n)
    }

    #[test]
    fn options_without_parts_are_the_questions_own() {
        let parts = Parts::new(vec!["Yes".into()], vec![]).unwrap();
        let yes = Options::new(vec!["Yes".into()]).unwrap();
        assert_eq!(parts, Parts::One(yes.clone()));
        let each: Vec<_> = parts.each().collect();
        assert_eq!(each, [(PartNo::FIRST, None, &yes)]);
    }

    #[test]
    fn from_two_to_eight_parts_of_up_to_1000_characters_are_taken() {
        let long = "é".repeat(LONGEST_PART);
        let parts = many(&["Who?", &long]).unwrap();
        let texts: Vec<_> = parts.each().map(|(n, text, _)| (n.0, text)).collect();
        assert_eq!(texts, [(1, Some("Who?")), (2, Some(long.as_str()))]);
        assert!(many(&["1", "2", "3", "4", "5", "6", "7", "8"]).is_ok());
    }

    #[test]
    fn other_parts_are_refused_each_with_its_reason() {
        let refused = |parts: Result<Parts, Refusal>| parts.unwrap_err().to_string();
        let nine = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        assert_eq!(
            refused(many(&nine)),
            "9 parts are too many: a question has at most 8"
        );
        assert!(refused(many(&["Who?"])).contains("at least 2"));
        assert_eq!(refused(many(&["Who?", " "])), "part 2 is empty");
        let long = "a".repeat(LONGEST_PART + 1);
        assert_eq!(
            refused(many(&[&long, "Port?"])),
            "part 1 is longer than 1000 characters"
        );
        let parts = vec![("Who?".into(), vec![]), ("Port?".into(), vec!["".into()])];
        assert_eq!(
            refused(Parts::new(vec![], parts.clone())),
            "part 2: an option is empty"
        );
        let loose = Parts::new(vec!["Yes".into()], parts);
        assert_eq!(loose, Err(BadParts::Loose.into()));
    }

    #[test]
    fn only_a_question_to_the_operator_offers_options_or_parts() {
        let utsikt: RepoName = "utsikt".parse().unwrap();
        let asking = |to: Option<RepoName>, parts| Ask {
            parts,
            ..Ask::new(to, "Merge?")
        };
        let offered = Parts::One(Options::new(vec!["Yes".into()]).unwrap());
        let in_parts = many(&["Who?", "Port?"]).unwrap();
        for parts in [Parts::default(), offered.clone(), in_parts.clone()] {
            assert_eq!(asking(None, parts).check(), Ok(()));
        }
        assert_eq!(Ask::new(Some(utsikt.clone()), "Port?").check(), Ok(()));
        let refused = asking(Some(utsikt.clone()), offered).check();
        assert_eq!(refused, Err(BadOptions::ToARepo(utsikt.clone()).into()));
        assert_eq!(
            refused.unwrap_err().to_string(),
            "options are for questions to the operator: the repo utsikt sees no buttons"
        );
        let refused = asking(Some(utsikt.clone()), in_parts).check();
        assert_eq!(refused, Err(BadParts::ToARepo(utsikt).into()));
    }

    #[test]
    fn an_answer_names_each_part_once_and_none_blank() {
        assert_eq!(Filled::new(vec![]), Err(BadParts::NoAnswer.into()));
        let blank = Filled::new(vec![(no(1), "x".into()), (no(2), " ".into())]);
        assert_eq!(blank, Err(Refusal::EmptyText));
        let twice = Filled::new(vec![(no(2), "x".into()), (no(2), "y".into())]);
        assert_eq!(twice, Err(BadParts::Twice(no(2)).into()));
    }

    #[test]
    fn a_question_in_parts_closes_when_its_last_part_is_answered() {
        let mut asked = Answers::new(many(&["Who?", "Port?", "Name?"]).unwrap());
        let item = "7".parse().unwrap();
        assert_eq!(asked.answer_to(), Answer::Open { later: false });
        assert!(!asked.give([(no(2), "8080".into())], at(1)));
        asked.put_off(true);
        let given = |part, text: &str, answer: &str, submit| GivenPart {
            part: no(part),
            text: text.into(),
            answer: answer.into(),
            submit,
            amended: false,
        };
        let open = |part, text: &str| OpenPart {
            part: no(part),
            text: text.into(),
        };
        assert_eq!(
            asked.answer_to(),
            Answer::Parts {
                given: vec![given(2, "Port?", "8080", 1)],
                open: vec![open(1, "Who?"), open(3, "Name?")],
                later: true,
            }
        );
        let again = Filled::new(vec![(no(2), "80".into())]).unwrap();
        let refused = Err(Refusal::PartAnswered { item, part: no(2) });
        assert_eq!(asked.answer(item, again), refused);
        let unknown = Filled::new(vec![(no(4), "x".into())]).unwrap();
        let refused = Err(Refusal::UnknownPart { item, part: no(4) });
        assert_eq!(asked.answer(item, unknown), refused);

        assert!(!asked.give([(no(2), "80".into()), (no(9), "x".into())], at(2)));
        assert_eq!(asked.state(), State::Open { later: true });
        let rest = [(no(3), "Ludwig".into()), (no(1), "Joakim".into())];
        assert!(asked.give(rest, at(3)));
        assert_eq!(
            asked.answer_to(),
            Answer::Parts {
                given: vec![
                    given(1, "Who?", "Joakim", 2),
                    given(2, "Port?", "8080", 1),
                    given(3, "Name?", "Ludwig", 2)
                ],
                open: vec![],
                later: true,
            }
        );
        assert_eq!(
            asked.state(),
            State::Closed {
                at: at(3),
                reply: ()
            }
        );
        assert!(!asked.give([(no(1), "Late".into())], at(4)));
    }
}
