//! A session runs one of its repo's listed commands with a secret, and gets what it printed
//! and its exit code; never the secret.

use std::io::{self, Write};

use bus::{ErrandId, RunResult, Sender, SessionId};
use hicli::bpaf::{Parser, any};
use hicli::{Arg, Success, command};
use ipc::{Client, ClientError, Listed, ListedArg};

use crate::Ctx;
use crate::patience::Patience;
use crate::talk::{POLL_INTERVAL, client, sender_of};

/// The exit code of every failure on Ludwig's side, as `env` and `nohup` have it: the
/// command's own are the others.
pub const LUDWIG_FAILED: u8 = 125;

/// The session that runs it; Claude Code sets the variable
#[derive(Debug, Clone, Arg)]
#[arg(long = "session", metavar = "ID", env = "CLAUDE_CODE_SESSION_ID")]
pub struct RunSession(Option<SessionId>);

/// The command's name on the operator's list, then a value for each of its slots, in
/// order. Taken as they are, even those that look like flags, which the command refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    name: Option<String>,
    values: Vec<String>,
}

impl Arg for Invocation {
    const OPTIONAL: bool = true;

    fn parser() -> impl Parser<Self> {
        // All but a call for help, which no slot takes anyway.
        let word = |word: String| (word != "--help" && word != "-h").then_some(word);
        let words = any::<String, _, _>("NAME, VALUE", word);
        let words = words.help("The command's name, then a value for each of its slots");
        let words = words.many();
        words.map(|words| {
            let mut words = words.into_iter();
            Invocation {
                name: words.next(),
                values: words.collect(),
            }
        })
    }
}

/// Run a command of this repo's that needs a secret, or list them
///
/// Only the commands that the operator's list gives this repo run, each with the values
/// that its slots take, and nothing else. It runs outside the sandbox, in a box of its own,
/// with the secret in its environment: the session never sees it. One that runs on a
/// branch's files gets them as they are committed there, never the working tree. A command
/// that isn't standing waits for the operator to say yes on the page, for up to 30
/// minutes, and so does a standing one whose files changed since he last said yes. What it
/// printed, its errors too, goes to stdout as it is, unless it holds the secret: then none
/// of it is given. The exit code is the command's own; 125 means that Ludwig refused or
/// failed, and stderr says why. Without a name, it lists the commands.
#[command]
pub fn run(session: RunSession, invocation: Invocation, ctx: &Ctx) -> Success {
    let carried = carry(session, invocation, ctx);
    Success::code(carried.unwrap_or_else(|why| {
        eprintln!("ludwig: {why}");
        LUDWIG_FAILED
    }))
}

fn carry(session: RunSession, invocation: Invocation, ctx: &Ctx) -> Result<u8, String> {
    let Some(session) = session.0 else {
        return Err("not a session of Ludwig's: CLAUDE_CODE_SESSION_ID isn't set".into());
    };
    let sender = sender_of(session).map_err(|e| e.to_string())?;
    let client = client(ctx).map_err(|e| e.to_string())?;
    let Invocation { name, values } = invocation;
    let Some(name) = name else {
        let listed = client.commands(sender).map_err(|e| e.to_string())?;
        print!("{}", list(&listed));
        if listed.is_empty() {
            eprintln!("the operator's list gives this repo no commands");
        }
        return Ok(0);
    };
    let mut patience = Patience::real();
    let id = ask(&client, &sender, name, values, &mut patience)?;
    eprintln!(
        "run {id}; a command that isn't standing, or whose files changed since the operator \
         last approved them, waits for his yes on the page, for up to {} minutes",
        hub::ANSWER_WITHIN.num_minutes()
    );
    let result = wait(&client, &sender, id, &mut patience)?;
    let mut stdout = io::stdout().lock();
    finish(result, &mut stdout).map_err(|e| e.to_string())?
}

/// Ask for the run, once: a daemon that may have got it is never asked again.
fn ask(
    client: &Client,
    sender: &Sender,
    name: String,
    values: Vec<String>,
    patience: &mut Patience,
) -> Result<ErrandId, String> {
    let asked = patience.reach(|| client.run_command(sender.clone(), name.clone(), values.clone()));
    asked.map_err(|error| match error {
        maybe @ (ClientError::Lost(_) | ClientError::NoReply(_)) => format!(
            "the run was asked for, but no reply came, so Ludwig may or may not run it; it \
             was not asked again: look on the page before asking again. {maybe}"
        ),
        other => other.to_string(),
    })
}

/// Until the run has ended. A daemon that is down is waited for.
fn wait(
    client: &Client,
    sender: &Sender,
    id: ErrandId,
    patience: &mut Patience,
) -> Result<RunResult, String> {
    loop {
        // What it printed is handed out once, and a late reply would lose it.
        match patience.call_while_down(|| client.run_result(sender.clone(), id)) {
            Ok(RunResult::Open) => patience.pause(POLL_INTERVAL),
            Ok(ended) => return Ok(ended),
            Err(error) => return Err(error.to_string()),
        }
    }
}

/// What the run printed goes to `out` as it is; the exit code is the command's own, or why
/// there is none.
fn finish(result: RunResult, out: &mut impl Write) -> io::Result<Result<u8, String>> {
    let (exit, output, truncated) = match result {
        RunResult::Done {
            exit,
            output,
            truncated,
        } => (exit, output, truncated),
        RunResult::Failed(why) => return Ok(Err(why)),
        RunResult::Open => return Ok(Err("the run has not ended".into())),
    };
    out.write_all(&output)?;
    out.flush()?;
    if truncated {
        eprintln!("ludwig: the command printed more than 1 MiB; the rest was dropped");
    }
    Ok(u8::try_from(exit).map_err(|_| format!("the command ended with {exit}, no exit code")))
}

/// A line for each command: its name, what runs with the slots shown, and whether the
/// operator says yes to each run.
fn list(listed: &[Listed]) -> String {
    let arg = |arg: &ListedArg| match arg {
        ListedArg::Fixed(fixed) => fixed.clone(),
        ListedArg::Number(label) => format!("<{label}: a number>"),
        ListedArg::Choice(choices) => format!("<{}>", choices.join("|")),
    };
    let line = |command: &Listed| {
        let words = [command.program.clone()]
            .into_iter()
            .chain(command.args.iter().map(arg));
        let words: Vec<_> = words.collect();
        let asks = match (&command.checkout, command.standing) {
            (None, true) => "standing".to_owned(),
            (_, false) => "waits for the operator's yes".to_owned(),
            (Some(_), true) => {
                "standing while its files are the tree that the operator last approved for it"
                    .to_owned()
            }
        };
        let on = match &command.checkout {
            None => String::new(),
            Some((branch, paths)) => {
                format!("; runs on {} of {branch} as committed", paths.join(", "))
            }
        };
        format!("{}: {} ({asks}{on})\n", command.name, words.join(" "))
    };
    listed.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app;
    use crate::patience::tests::Seen;
    use crate::patience::{BACK, DOWN};
    use crate::test_daemon::sender;
    use hicli::cli;
    use ipc::{Call, Reply, Request, Server};
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[test]
    fn values_are_taken_as_they_are_even_like_flags() {
        let parsed = |args| match app().parse(args) {
            Ok(_) => Ok(()),
            Err(stop) => Err(format!("{stop:?}")),
        };
        assert_eq!(parsed(cli! { run --session a ci "--jq" ".x" }), Ok(()));
        assert_eq!(parsed(cli! { run --session a }), Ok(()));
        assert_eq!(parsed(cli! { run }), Ok(()));
        assert_eq!(parsed(cli! { run --session a ci "-1" "a=b" }), Ok(()));
        let help = parsed(cli! { run "--help" }).unwrap_err();
        assert!(help.contains("Run a command of this repo's"), "{help}");
        let words = Invocation::parser()
            .to_options()
            .run_inner(&["ci", "--jq", "-1"][..])
            .unwrap();
        let values = ["--jq", "-1"].map(str::to_owned).to_vec();
        let name = Some("ci".to_owned());
        assert_eq!(words, Invocation { name, values });
    }

    #[test]
    fn the_output_goes_out_as_it_is_with_the_commands_exit_code() {
        let mut out = Vec::new();
        let done = RunResult::Done {
            exit: 3,
            output: b"\xffraw\n".to_vec(),
            truncated: false,
        };
        assert_eq!(finish(done, &mut out).unwrap(), Ok(3));
        assert_eq!(out, b"\xffraw\n");
        let signalled = RunResult::Done {
            exit: 300,
            output: vec![],
            truncated: false,
        };
        let why = finish(signalled, &mut Vec::new()).unwrap().unwrap_err();
        assert_eq!(why, "the command ended with 300, no exit code");
        let failed = RunResult::Failed("the command printed its secret".into());
        let mut out = Vec::new();
        let why = finish(failed, &mut out).unwrap().unwrap_err();
        assert_eq!(why, "the command printed its secret");
        assert!(out.is_empty());
    }

    #[test]
    fn the_commands_are_listed_with_their_slots_and_never_a_secret() {
        let listed = [
            Listed {
                name: "ci".into(),
                program: "/nix/store/abc-gh/bin/gh".into(),
                args: vec![
                    ListedArg::Fixed("run".into()),
                    ListedArg::Number("run".into()),
                    ListedArg::Choice(vec!["json".into(), "text".into()]),
                ],
                standing: false,
                checkout: None,
            },
            Listed {
                name: "status".into(),
                program: "/nix/store/abc-gh/bin/gh".into(),
                args: vec![ListedArg::Fixed("status".into())],
                standing: true,
                checkout: None,
            },
            Listed {
                name: "infra-plan".into(),
                program: "/nix/store/abc-just/bin/just".into(),
                args: vec![ListedArg::Fixed("infra-plan".into())],
                standing: true,
                checkout: Some(("develop".into(), vec!["justfile".into(), "infra".into()])),
            },
        ];
        assert_eq!(
            list(&listed),
            "ci: /nix/store/abc-gh/bin/gh run <run: a number> <json|text> \
             (waits for the operator's yes)\n\
             status: /nix/store/abc-gh/bin/gh status (standing)\n\
             infra-plan: /nix/store/abc-just/bin/just infra-plan (standing while its files \
             are the tree that the operator last approved for it; runs on justfile, infra of \
             develop as committed)\n"
        );
    }

    /// A daemon that starts run 4 and says it is open until the last of `results`.
    fn daemon(address: &str, results: Vec<Reply>) -> (ipc::Stopper, thread::JoinHandle<()>) {
        let server = Server::listen(address).unwrap();
        let stopper = server.stopper();
        let results = Arc::new(Mutex::new(results.into_iter()));
        let serving = thread::spawn(move || {
            server
                .run(|call, responder| {
                    let Call::Session { what, .. } = call else {
                        panic!("{call:?}")
                    };
                    responder.reply(&match what {
                        Request::Run { name, .. } if name == "ci" => {
                            Reply::RunStarted("4".parse().unwrap())
                        }
                        Request::Run { name, .. } => {
                            Reply::Refused(format!("the operator's list gives ludwig no {name}"))
                        }
                        Request::RunResult(_) => results.lock().unwrap().next().unwrap(),
                        other => panic!("{other:?}"),
                    })
                })
                .unwrap();
        });
        (stopper, serving)
    }

    #[test]
    fn a_run_is_asked_once_and_waited_for_until_it_ends() {
        let address = "inproc://run-waits";
        let open = || Reply::RunResult(RunResult::Open);
        let done = Reply::RunResult(RunResult::Done {
            exit: 0,
            output: b"green".to_vec(),
            truncated: false,
        });
        let (stopper, serving) = daemon(address, vec![open(), open(), done]);
        let client = Client::new(address);
        let seen = Seen::default();
        let mut patience = seen.patience();
        let id = ask(&client, &sender(), "ci".into(), vec![], &mut patience).unwrap();
        assert_eq!(id, "4".parse().unwrap());
        let refused = ask(&client, &sender(), "deploy".into(), vec![], &mut patience);
        assert_eq!(
            refused.unwrap_err(),
            "the operator's list gives ludwig no deploy"
        );
        let ended = wait(&client, &sender(), id, &mut patience).unwrap();
        let mut out = Vec::new();
        assert_eq!(finish(ended, &mut out).unwrap(), Ok(0));
        assert_eq!(out, b"green");
        drop(patience);
        assert_eq!(seen.take(), ["1s", "1s"]);
        stopper.stop();
        serving.join().unwrap();
    }

    #[test]
    fn a_wait_outlasts_a_daemon_that_is_down() {
        let address = "inproc://run-down";
        let failed = Reply::RunResult(RunResult::Failed("ended unknown: Ludwig restarted".into()));
        let mut running = None;
        let seen = Seen::default();
        let mut failed = Some(failed);
        let mut patience = seen.patience_and(|| {
            if let Some(failed) = failed.take() {
                running = Some(daemon(address, vec![failed]));
            }
        });
        let client = Client::new(address);
        let id = "4".parse().unwrap();
        let ended = wait(&client, &sender(), id, &mut patience).unwrap();
        drop(patience);
        let why = finish(ended, &mut Vec::new()).unwrap().unwrap_err();
        assert_eq!(why, "ended unknown: Ludwig restarted");
        assert_eq!(seen.take(), [DOWN, "500ms", BACK]);
        let (stopper, serving) = running.take().unwrap();
        stopper.stop();
        serving.join().unwrap();
    }

    #[test]
    fn outside_a_session_of_ludwigs_it_fails_as_ludwig() {
        let ctx = Ctx {
            issues_dir: std::path::PathBuf::new(),
            paths: crate::paths::Paths::from_env(|_| None),
        };
        let invocation = Invocation {
            name: Some("ci".into()),
            values: vec![],
        };
        let why = carry(RunSession(None), invocation.clone(), &ctx).unwrap_err();
        assert!(why.contains("CLAUDE_CODE_SESSION_ID"), "{why}");
        let session = RunSession(Some("a".parse().unwrap()));
        let why = carry(session, invocation, &ctx).unwrap_err();
        assert!(why.contains("XDG_RUNTIME_DIR"), "{why}");
        assert_eq!(
            run(RunSession(None), Invocation::default_for_tests(), &ctx),
            Success::code(LUDWIG_FAILED)
        );
    }

    impl Invocation {
        fn default_for_tests() -> Self {
            Self {
                name: None,
                values: vec![],
            }
        }
    }
}
