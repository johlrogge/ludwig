//! Runs of listed commands with a secret: in memory, with a clock that the tests move and
//! jobs that run when the test says.

use std::time::Duration;

use super::*;
use ::sessions::MemorySessions;
use bus::{ErrandId, RunOutcome, RunResult, Source, Value};
use errand::{ErrandError, MemoryErrands, Ran, Scripted};
use fact_log::MemoryLog;
use file_store::MemoryStorage;
use issue::MemoryFiles;
use repos::{Arg, Bytes, Command, Repo, SlotKind};
use runner::MemoryUnits;
use secrets::{MemorySecrets, SecretId};

const SECRET: &[u8] = b"ghp_Xy7s3cr3tT0ken";
const GH: &str = "/nix/store/abc-gh/bin/gh";

fn name(name: &str) -> RepoName {
    name.parse().unwrap()
}

fn secret_id() -> SecretId {
    "be8e0ad8-d545-4017".parse().unwrap()
}

fn command(args: Vec<Arg>, standing: bool) -> Command {
    let env = "GH_TOKEN".parse().unwrap();
    Command::for_tests(
        GH,
        args,
        secret_id(),
        env,
        standing,
        Duration::from_secs(60),
    )
}

fn fixed(arg: &str) -> Arg {
    Arg::Fixed(arg.into())
}

/// mdma may run `ci <run>`, which waits for the operator, and `status`, which is standing;
/// utsikt may run nothing.
fn repos() -> Vec<Repo> {
    let repo = |of: &str| Repo {
        name: name(of),
        dir: format!("/projects/{of}").into(),
        read: vec![],
        memory: Bytes::gb(8),
        ssh: vec![],
        color: None,
        commands: Default::default(),
    };
    let mut mdma = repo("mdma");
    let slot = Arg::Slot {
        label: "run".into(),
        kind: SlotKind::Number,
    };
    let ci = command(vec![fixed("run"), fixed("view"), slot], false);
    let status = command(vec![fixed("auth"), fixed("status")], true);
    mdma.commands = [("ci", ci), ("status", status)]
        .into_iter()
        .map(|(name, command)| (name.parse().unwrap(), command))
        .collect();
    vec![mdma, repo("utsikt")]
}

/// Shares what it was asked with the test, and panics when the test says.
#[derive(Clone)]
struct Errands(Arc<MemoryErrands>, Arc<std::sync::atomic::AtomicBool>);

impl errand::Errands for Errands {
    fn run(
        &self,
        program: &std::path::Path,
        args: &[String],
        var: &str,
        secret: secrets::Secret,
        limit: Duration,
    ) -> Result<Ran, ErrandError> {
        if self.1.load(std::sync::atomic::Ordering::SeqCst) {
            panic!("a bug in what runs it");
        }
        self.0.run(program, args, var, secret, limit)
    }
}

struct Fixture {
    hub: Hub,
    log: MemoryLog,
    errands: Arc<MemoryErrands>,
    /// Whether what runs the commands panics.
    panics: Arc<std::sync::atomic::AtomicBool>,
    jobs: Arc<Mutex<Vec<Job>>>,
    clock: Arc<Mutex<DateTime<Utc>>>,
}

impl Fixture {
    /// The commands do as `script` says, one after the other, and mdma has its secret.
    fn new(script: Vec<Scripted>) -> Self {
        let secrets = MemorySecrets::default().with(&name("mdma"), &secret_id(), SECRET);
        Self::with(MemoryLog::default(), script, secrets)
    }

    fn with(log: MemoryLog, script: Vec<Scripted>, secrets: MemorySecrets) -> Self {
        Self::at(
            "2026-12-22T14:00:00Z".parse().unwrap(),
            log,
            script,
            secrets,
        )
    }

    fn at(
        start: DateTime<Utc>,
        log: MemoryLog,
        script: Vec<Scripted>,
        secrets: MemorySecrets,
    ) -> Self {
        let clock = Arc::new(Mutex::new(start));
        let read = clock.clone();
        let now = move || *read.lock().unwrap();
        let units = MemoryUnits::new(now.clone());
        let errands = script
            .into_iter()
            .fold(MemoryErrands::default(), MemoryErrands::then);
        let errands = Arc::new(errands);
        let panics = Arc::default();
        let jobs: Arc<Mutex<Vec<Job>>> = Arc::default();
        let held = jobs.clone();
        let hub = Hub::open(
            log.clone(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(repos(), units),
            Watch::new(MemorySessions::default(), |_| Ok(None)),
            MemoryFiles::default(),
            goals::MemoryFiles::default(),
            crate::MemoryDrafts::default(),
            vec![],
        )
        .unwrap()
        .with_errands(
            Errands(errands.clone(), Arc::clone(&panics)),
            secrets,
            move |job| {
                held.lock().unwrap().push(job);
            },
        );
        Self {
            hub,
            log,
            errands,
            panics,
            jobs,
            clock,
        }
    }

    /// The same log, as a daemon that starts again sees it.
    fn restart(self) -> Self {
        let (log, now) = (self.log.clone(), *self.clock.lock().unwrap());
        drop(self);
        Self::at(now, log, vec![], MemorySecrets::default())
    }

    fn tick(&self, by: TimeDelta) {
        *self.clock.lock().unwrap() += by;
    }

    /// Do the jobs that were begun, in order.
    fn work(&self) {
        let jobs = std::mem::take(&mut *self.jobs.lock().unwrap());
        jobs.into_iter().for_each(|job| job());
    }

    fn held(&self) -> usize {
        self.jobs.lock().unwrap().len()
    }

    /// A session of `repo`, through its own door or the shared socket.
    fn session(&self, repo: &str, door: &Door) -> Speaker {
        let claim = Sender {
            id: format!("session-{repo}").parse().unwrap(),
            dir: format!("/projects/{repo}"),
            repo: name(repo),
        };
        self.hub.admit(door, claim).unwrap()
    }

    fn mdma(&self) -> Speaker {
        self.session("mdma", &Door::Of(name("mdma")))
    }

    fn run(&self, command: &str, values: &[&str]) -> Result<ErrandId, HubError> {
        let values = values.iter().map(|&v| v.to_owned()).collect();
        self.hub.run(&self.mdma(), command, values)
    }

    fn result(&self, id: ErrandId) -> RunResult {
        self.hub.run_result(&self.mdma(), id).unwrap()
    }

    fn view(&self) -> Arc<View> {
        self.hub.subscribe().unwrap().borrow().clone()
    }

    /// The states of mdma's runs on its deck, newest first.
    fn deck(&self) -> Vec<RunState> {
        let view = self.view();
        let deck = view.decks.iter().find(|deck| deck.repo == name("mdma"));
        let runs = deck.unwrap().runs.iter().map(|line| line.stage.clone());
        runs.collect()
    }

    /// The run facts in the log: what and from whom.
    fn facts(&self) -> Vec<(Value, Source)> {
        let facts = self.log.read().unwrap().into_iter();
        let runs = facts.filter(|fact| {
            matches!(
                fact.value(),
                Value::RunAsked { .. } | Value::RunAnswered { .. } | Value::RunEnded { .. }
            )
        });
        runs.map(|fact| (fact.value().clone(), *fact.source()))
            .collect()
    }
}

fn id(n: &str) -> ErrandId {
    n.parse().unwrap()
}

fn done(exit: i32, output: &[u8]) -> RunResult {
    RunResult::Done {
        exit,
        output: output.to_vec(),
        truncated: false,
    }
}

fn failed(why: &str) -> RunResult {
    RunResult::Failed(why.into())
}

fn refusal(result: Result<impl std::fmt::Debug, HubError>) -> String {
    result.unwrap_err().to_string()
}

fn argv(args: &[&str]) -> Vec<String> {
    [GH].iter().chain(args).map(|&arg| arg.to_owned()).collect()
}

#[test]
fn a_standing_command_runs_at_once_and_its_output_is_given_once() {
    let fixture = Fixture::new(vec![Ok((0, b"Logged in\n".to_vec()))]);
    let run = fixture.run("status", &[]).unwrap();
    assert_eq!(run, id("1"));
    assert_eq!(
        fixture.view().runs,
        [],
        "nothing for the operator to answer"
    );
    assert_eq!(fixture.result(run), RunResult::Open);
    assert_eq!(fixture.deck(), [RunState::Running]);
    fixture.work();

    let asked = fixture.errands.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].program, std::path::Path::new(GH));
    assert_eq!(asked[0].args, ["auth", "status"]);
    assert_eq!(
        (asked[0].var.as_str(), asked[0].secret.bytes()),
        ("GH_TOKEN", SECRET)
    );
    assert_eq!(asked[0].limit, Duration::from_secs(60));
    assert_eq!(fixture.result(run), done(0, b"Logged in\n"));
    assert_eq!(
        fixture.result(run),
        failed("the output of run 1 is gone: it is given once, and kept for 10 minutes")
    );
    assert_eq!(fixture.deck(), [RunState::Exited { exit: 0 }]);
    assert_eq!(
        fixture.facts(),
        [
            (
                Value::RunAsked {
                    id: run,
                    repo: name("mdma"),
                    name: "status".into(),
                    argv: argv(&["auth", "status"]),
                    standing: true,
                },
                Source::Started
            ),
            (
                Value::RunEnded {
                    id: run,
                    outcome: RunOutcome::Exit(0)
                },
                Source::Ludwig
            ),
        ]
    );
    let line = fixture
        .log
        .read()
        .unwrap()
        .last()
        .unwrap()
        .to_line()
        .unwrap();
    assert!(
        !line.contains("Logged in"),
        "output is never a fact: {line}"
    );
}

#[test]
fn a_run_waits_for_the_operator_and_runs_what_was_asked() {
    let fixture = Fixture::new(vec![Ok((1, b"failed: lint\n".to_vec()))]);
    let run = fixture.run("ci", &["4021"]).unwrap();
    assert_eq!(
        fixture.held(),
        0,
        "nothing runs before the operator says so"
    );
    let cards = &fixture.view().runs;
    assert_eq!(
        *cards,
        [RunCard {
            id: run,
            repo: name("mdma"),
            name: "ci".into(),
            argv: argv(&["run", "view", "4021"]),
            at: "22 Dec 14:00".into(),
            until: "22 Dec 14:30".into(),
            color: Some(palette::Color::Sky),
        }]
    );
    assert_eq!(fixture.deck(), [RunState::Waiting]);
    assert_eq!(fixture.result(run), RunResult::Open);

    fixture.hub.answer_run(run, true).unwrap();
    assert_eq!(fixture.view().runs, []);
    assert_eq!(
        refusal(fixture.hub.answer_run(run, false)),
        "run 1 doesn't wait for an answer"
    );
    fixture.work();
    assert_eq!(fixture.errands.asked()[0].args, ["run", "view", "4021"]);
    assert_eq!(fixture.result(run), done(1, b"failed: lint\n"));
    assert_eq!(fixture.deck(), [RunState::Exited { exit: 1 }]);
    let answered = (Value::RunAnswered { id: run, run: true }, Source::Operator);
    assert_eq!(fixture.facts()[1], answered);
}

#[test]
fn a_refused_run_never_runs() {
    let fixture = Fixture::new(vec![Ok((0, vec![]))]);
    let run = fixture.run("ci", &["7"]).unwrap();
    fixture.hub.answer_run(run, false).unwrap();
    fixture.work();
    assert_eq!(fixture.errands.asked().len(), 0);
    assert_eq!(
        fixture.result(run),
        failed("the operator refused to run it")
    );
    assert_eq!(fixture.deck(), [RunState::Refused]);
    assert_eq!(fixture.view().runs, []);
    assert_eq!(
        refusal(fixture.hub.answer_run(run, true)),
        "run 1 doesn't wait for an answer"
    );
    assert_eq!(
        refusal(fixture.hub.answer_run(id("9"), true)),
        "there is no run 9"
    );
}

#[test]
fn an_answer_after_30_minutes_is_too_late() {
    let fixture = Fixture::new(vec![Ok((0, b"ok".to_vec()))]);
    let first = fixture.run("ci", &["1"]).unwrap();
    fixture.tick(ANSWER_WITHIN - TimeDelta::seconds(1));
    fixture.hub.answer_run(first, true).unwrap();
    fixture.work();
    assert_eq!(fixture.result(first), done(0, b"ok"));

    let late = fixture.run("ci", &["2"]).unwrap();
    fixture.tick(ANSWER_WITHIN);
    assert_eq!(fixture.view().runs, [], "an expired run is no question");
    assert_eq!(
        refusal(fixture.hub.answer_run(late, true)),
        "run 2 expired: it was asked 30 minutes ago or more, and nothing ran"
    );
    assert_eq!(fixture.held(), 0);
    assert_eq!(
        fixture.result(late),
        failed("the operator did not answer within 30 minutes, so it did not run")
    );
    assert_eq!(fixture.deck()[0], RunState::Expired);
    assert!(
        fixture.run("ci", &["3"]).is_ok(),
        "an expired run is not going"
    );
}

#[test]
fn a_restart_cuts_a_run_off_or_leaves_it_unanswered() {
    let fixture = Fixture::new(vec![]);
    let running = fixture.run("ci", &["1"]).unwrap();
    fixture.hub.answer_run(running, true).unwrap();
    assert_eq!(fixture.held(), 1, "it runs, and the daemon ends");
    let fixture = fixture.restart();
    let unknown = failed("ended unknown: Ludwig restarted");
    assert_eq!(fixture.result(running), unknown);
    assert_eq!(fixture.deck(), [RunState::Unknown]);

    let waiting = fixture.run("ci", &["2"]).unwrap();
    assert_eq!(waiting, id("2"), "ids go on");
    let fixture = fixture.restart();
    let unanswered = failed("not run: Ludwig restarted before it was answered");
    assert_eq!(fixture.result(waiting), unanswered);
    assert_eq!(fixture.deck(), [RunState::Unanswered, RunState::Unknown]);
    assert_eq!(fixture.view().runs, []);
    assert_eq!(
        refusal(fixture.hub.answer_run(waiting, true)),
        "run 2 doesn't wait for an answer"
    );
    assert_eq!(fixture.held(), 0);
    assert!(fixture.run("ci", &["3"]).is_ok());
}

#[test]
fn a_repo_runs_one_at_a_time() {
    let fixture = Fixture::new(vec![Ok((0, vec![])), Ok((0, vec![]))]);
    let waiting = fixture.run("ci", &["1"]).unwrap();
    let going = "another run is going for mdma: run 1; one runs at a time";
    assert_eq!(refusal(fixture.run("status", &[])), going);
    fixture.hub.answer_run(waiting, true).unwrap();
    assert_eq!(refusal(fixture.run("status", &[])), going, "it runs");
    fixture.work();
    let next = fixture.run("status", &[]).unwrap();
    assert_eq!(next, id("2"));
}

#[test]
fn only_the_repos_own_door_runs_its_own_commands() {
    let fixture = Fixture::new(vec![Ok((0, b"mdma's".to_vec()))]);
    let shared = fixture.session("mdma", &Door::Shared);
    let not_own = "only a session that Ludwig started runs commands, through the socket that \
        only its repo has";
    assert_eq!(refusal(fixture.hub.run(&shared, "status", vec![])), not_own);
    let utsikt = fixture.session("utsikt", &Door::Of(name("utsikt")));
    assert_eq!(
        refusal(fixture.hub.run(&utsikt, "status", vec![])),
        "the operator's list gives utsikt no command status"
    );
    assert_eq!(
        refusal(fixture.run("deploy", &[])),
        "the operator's list gives mdma no command deploy"
    );
    assert_eq!(
        refusal(fixture.run("../status", &[])),
        "the operator's list gives mdma no command ../status"
    );
    assert_eq!(fixture.facts(), [], "nothing was asked");

    let run = fixture.run("status", &[]).unwrap();
    fixture.work();
    assert_eq!(
        refusal(fixture.hub.run_result(&utsikt, run)),
        "run 1 is not of utsikt"
    );
    assert_eq!(refusal(fixture.hub.run_result(&shared, run)), not_own);
    assert_eq!(
        fixture.result(run),
        done(0, b"mdma's"),
        "still there for mdma"
    );
}

#[test]
fn values_that_dont_fit_the_slots_run_nothing() {
    let fixture = Fixture::new(vec![]);
    for (values, why) in [
        (
            &["-1"][..],
            "the value for run, a number, starts with -, as a flag would",
        ),
        (
            &["12a"],
            "the value for run, a number, is not 1 to 19 digits",
        ),
        (&["1", "2"], "the command takes 1 values, not 2"),
        (&[], "the command takes 1 values, not 0"),
    ] {
        assert_eq!(refusal(fixture.run("ci", values)), why);
    }
    assert_eq!(fixture.facts(), []);
    assert_eq!(fixture.view().runs, []);
}

#[test]
fn a_secret_that_cant_be_fetched_runs_nothing_and_isnt_named() {
    let fixture = Fixture::with(MemoryLog::default(), vec![], MemorySecrets::default());
    let run = fixture.run("status", &[]).unwrap();
    fixture.work();
    assert_eq!(fixture.errands.asked().len(), 0);
    let why = "Secrets Manager did not give the secret of mdma: it has no such secret";
    assert_eq!(
        fixture.result(run),
        failed(&format!("the command did not run: {why}"))
    );
    assert_eq!(fixture.deck(), [RunState::NotRun { why: why.into() }]);
    let lines = fixture
        .log
        .read()
        .unwrap()
        .iter()
        .map(|f| f.to_line().unwrap())
        .collect::<Vec<_>>();
    assert!(
        lines.iter().all(|line| !line.contains("be8e0ad8")),
        "{lines:?}"
    );
}

#[test]
fn output_that_holds_the_secret_is_withheld() {
    let printed = [b"token: ".as_slice(), SECRET].concat();
    let fixture = Fixture::new(vec![Ok((0, printed))]);
    let run = fixture.run("status", &[]).unwrap();
    fixture.work();
    let why = "the command printed its secret, so its output is withheld";
    assert_eq!(fixture.result(run), failed(why));
    assert_eq!(fixture.deck(), [RunState::Withheld]);
    let ended = (
        Value::RunEnded {
            id: run,
            outcome: RunOutcome::Withheld,
        },
        Source::Ludwig,
    );
    assert_eq!(fixture.facts()[1], ended);
}

#[test]
fn a_run_that_takes_too_long_is_said_so() {
    let fixture = Fixture::new(vec![Err(ErrandError::TimedOut)]);
    let run = fixture.run("status", &[]).unwrap();
    fixture.work();
    let why = "the command did not end within its time limit, and was stopped";
    assert_eq!(fixture.result(run), failed(why));
    assert_eq!(fixture.deck(), [RunState::TimedOut]);
}

#[test]
fn output_is_dropped_after_10_minutes() {
    let fixture = Fixture::new(vec![Ok((0, b"one".to_vec())), Ok((0, b"two".to_vec()))]);
    let first = fixture.run("status", &[]).unwrap();
    fixture.work();
    fixture.tick(KEEP_OUTPUT - TimeDelta::seconds(1));
    let second = fixture.run("status", &[]).unwrap();
    fixture.work();
    assert_eq!(fixture.result(second), done(0, b"two"));
    fixture.tick(TimeDelta::seconds(1));
    let gone = "the output of run 1 is gone: it is given once, and kept for 10 minutes";
    assert_eq!(fixture.result(first), failed(gone));
    assert_eq!(fixture.deck(), vec![RunState::Exited { exit: 0 }; 2]);
}

#[test]
fn a_repo_lists_its_own_commands_through_its_own_door() {
    let fixture = Fixture::new(vec![]);
    let names = |speaker: &Speaker| -> Vec<String> {
        let listed = fixture.hub.commands_of(speaker).unwrap();
        listed.iter().map(|(name, _)| name.to_string()).collect()
    };
    assert_eq!(names(&fixture.mdma()), ["ci", "status"]);
    let utsikt = fixture.session("utsikt", &Door::Of(name("utsikt")));
    assert_eq!(names(&utsikt), Vec::<String>::new());
    let shared = fixture.session("mdma", &Door::Shared);
    assert_eq!(
        refusal(fixture.hub.commands_of(&shared)),
        "only a session that Ludwig started runs commands, through the socket that only its \
         repo has"
    );
}

#[test]
fn unfetched_output_is_dropped_by_the_first_view_after_10_minutes() {
    let fixture = Fixture::new(vec![Ok((0, b"one".to_vec()))]);
    fixture.run("status", &[]).unwrap();
    fixture.work();
    assert_eq!(fixture.hub.owner().errands.kept(), 1);
    fixture.tick(KEEP_OUTPUT);
    assert_eq!(
        fixture.hub.owner().errands.kept(),
        1,
        "until a view is shown"
    );
    fixture.view();
    assert_eq!(fixture.hub.owner().errands.kept(), 0);
}

#[test]
fn a_run_that_ludwig_fails_at_ends_and_says_so() {
    let fixture = Fixture::new(vec![Ok((0, b"never".to_vec()))]);
    fixture
        .panics
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let run = fixture.run("status", &[]).unwrap();
    fixture.work();
    let why = "the command did not run: Ludwig failed while running it";
    assert_eq!(fixture.result(run), failed(why));
    let why = "Ludwig failed while running it".to_owned();
    assert_eq!(fixture.deck(), [RunState::NotRun { why }]);
    fixture
        .panics
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(fixture.run("status", &[]).is_ok(), "the next one runs");
}

#[test]
fn a_run_that_expired_before_a_restart_stays_expired() {
    let fixture = Fixture::new(vec![]);
    let late = fixture.run("ci", &["1"]).unwrap();
    fixture.tick(ANSWER_WITHIN);
    let expired = failed("the operator did not answer within 30 minutes, so it did not run");
    assert_eq!(fixture.result(late), expired);
    let fixture = fixture.restart();
    assert_eq!(fixture.result(late), expired);
    assert_eq!(fixture.deck(), [RunState::Expired]);

    let waiting = fixture.run("ci", &["2"]).unwrap();
    fixture.tick(ANSWER_WITHIN - TimeDelta::seconds(1));
    let fixture = fixture.restart();
    fixture.tick(TimeDelta::seconds(1));
    let unanswered = failed("not run: Ludwig restarted before it was answered");
    assert_eq!(
        fixture.result(waiting),
        unanswered,
        "its wait ended with the restart"
    );
}

#[test]
fn cut_output_that_cant_be_checked_is_withheld_as_such() {
    let long = vec![b'k'; errand::MARGIN];
    let secrets = MemorySecrets::default().with(&name("mdma"), &secret_id(), &long);
    let printed = vec![b'a'; errand::CAP + 1];
    let fixture = Fixture::with(MemoryLog::default(), vec![Ok((0, printed))], secrets);
    let run = fixture.run("status", &[]).unwrap();
    fixture.work();
    let why = "its output passed 1 MiB, and the secret is too long to check across the cut, \
               so the output is withheld";
    assert_eq!(fixture.result(run), failed(why));
    assert_eq!(fixture.deck(), [RunState::Unchecked]);
}
