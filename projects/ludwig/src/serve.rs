use std::error::Error;
use std::net::Ipv4Addr;
use std::thread;
use std::time::Duration;

use bus::MessageId;
use chrono::{Local, Utc};
use fact_log::FileLog;
use file_store::{DirStorage, FileStore};
use hicli::{Arg, command};
use hub::{Hub, HubError};
use ipc::{Inbox, Reply, Request, Responder, Sent, Server, Stopping};
use repos::Repo;
use runner::{Programs, Runner, SystemdUnits};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;
use tokio::time::MissedTickBehavior;

use crate::Ctx;

const DEFAULT_PORT: u16 = 5839;

/// How long open connections may delay a shutdown.
const GRACE: Duration = Duration::from_secs(2);

/// How often the hub looks at what runs.
const LOOK_INTERVAL: Duration = Duration::from_secs(2);

/// The web page's port on 127.0.0.1, 5839 unless given
#[derive(Debug, Clone, Arg)]
#[arg(long = "port", metavar = "N")]
pub struct Port(Option<u16>);

/// Run the daemon: it keeps the log and the files, and serves the web page, until Ctrl-C
#[command]
pub fn serve(port: Port, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run(port.0.unwrap_or(DEFAULT_PORT), ctx))
}

async fn run(port: u16, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    // The log's lock comes first, so a second daemon stops here before touching anything.
    let data_dir = ctx.paths.data_dir()?;
    let log = FileLog::open(&data_dir)?;
    let files = FileStore::new(DirStorage::open(&data_dir)?);
    let hub = Hub::open(log, files, Utc::now, Local, runner(ctx))?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
    let port = listener.local_addr()?.port();
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let ipc = Server::listen(&ctx.paths.socket_address()?)?;

    let stop_ipc = ipc.stopper();
    // Dropped when the IPC side ends, also by a panic: a daemon without it must not go on.
    let (ipc_alive, ipc_ended) = oneshot::channel::<()>();
    let ipc = tokio::task::spawn_blocking({
        let hub = hub.clone();
        move || {
            let _alive = ipc_alive;
            ipc.run(|request, responder| respond(&hub, port, request, responder))
        }
    });

    let (stop_web, web_stopped) = oneshot::channel::<()>();
    let web = axum::serve(listener, web::router(hub.clone(), port));
    let web = web.with_graceful_shutdown(async {
        let _ = web_stopped.await;
    });
    let web = tokio::spawn(web.into_future());

    let looks = tokio::spawn(look_again_and_again(hub.clone()));

    println!("Ludwig is at http://127.0.0.1:{port}/");
    tokio::select! {
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
        _ = ipc_ended => {}
    }

    // Closing the hub ends the event streams, which would otherwise never finish. A
    // connection that is still open after the grace period is dropped.
    looks.abort();
    stop_ipc.stop();
    hub.close();
    drop(stop_web);
    if let Ok(ended) = tokio::time::timeout(GRACE, web).await {
        ended??;
    }
    Ok(ipc.await??)
}

/// What starts the sessions. Without it the rest works as ever, and the page says why.
fn runner(ctx: &Ctx) -> Runner {
    let repos = match list_of_repos(ctx) {
        Ok(repos) => repos,
        Err(e) => return Runner::without_list(e),
    };
    match units(ctx) {
        Ok(units) => Runner::new(repos, units),
        Err(e) => Runner::unavailable(repos, e),
    }
}

fn list_of_repos(ctx: &Ctx) -> Result<Vec<Repo>, Box<dyn Error>> {
    let file = ctx.paths.repos_file()?;
    let repos = repos::read(&file, ctx.paths.home());
    Ok(repos.map_err(|e| format!("{}: {e}", file.display()))?)
}

fn units(ctx: &Ctx) -> Result<SystemdUnits, Box<dyn Error>> {
    let programs = Programs::find(&std::env::var_os("PATH").unwrap_or_default())?;
    Ok(SystemdUnits::new(programs, ctx.paths.instance()?)?)
}

async fn look_again_and_again(hub: Hub) {
    let mut ticks = tokio::time::interval(LOOK_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let hub = hub.clone();
        // It fails only if a look panicked, and then the next one does too.
        if tokio::task::spawn_blocking(move || hub.refresh())
            .await
            .is_err()
        {
            return;
        }
    }
}

/// Every session's requests come through here, so what waits for systemd does that on a
/// thread of its own.
fn respond(hub: &Hub, port: u16, request: Request, responder: Responder) {
    match request {
        Request::Start { .. } | Request::Stop(_) | Request::Runs { .. } => {
            let hub = hub.clone();
            thread::spawn(move || responder.reply(&reply(&hub, port, request)));
        }
        _ => responder.reply(&reply(hub, port, request)),
    }
}

/// `port` is where the page and the files are.
fn reply(hub: &Hub, port: u16, request: Request) -> Reply {
    let inbox = |messages| Reply::Inbox(Inbox { port, messages });
    let reply = match request {
        Request::Say { sender, to, text } => {
            let to_repo = to.is_some();
            hub.say(&sender, to, text).map(|id| sent(hub, to_repo, id))
        }
        Request::Ask {
            sender,
            to,
            text,
            files,
        } => {
            let to_repo = to.is_some();
            let id = hub.ask(&sender, to, text, files);
            id.map(|id| sent(hub, to_repo, id))
        }
        Request::Show {
            sender,
            text,
            files,
        } => hub.show(&sender, text, files).map(Reply::Posted),
        Request::AnswerTo(item) => hub
            .answer_to(item)
            .map(Reply::Answer)
            .map_err(HubError::from),
        Request::Arrive(sender) => hub.arrive(&sender).map(|()| Reply::Done),
        Request::NextMessage(repo) => Ok(inbox(hub.next_message(&repo).into_iter().collect())),
        Request::Take { sender, message } => hub.take(&sender, message).map(|()| Reply::Done),
        Request::Unanswered(repo) => Ok(inbox(hub.unanswered(&repo))),
        Request::Reply { sender, item, text } => {
            hub.reply_from(&sender, item, text).map(|()| Reply::Done)
        }
        Request::Start { repo, conversation } => {
            hub.start(&repo, conversation).map(|()| Reply::Done)
        }
        Request::Stop(repo) => hub.stop_current(&repo).map(|(run, usage)| {
            Reply::Stopping(Stopping {
                run,
                processes: usage.processes,
                memory: usage.memory.rounded().to_string(),
            })
        }),
        Request::Runs { repo, run } => hub.runs(&repo, &run).map(Reply::Runs),
    };
    reply.unwrap_or_else(refused)
}

fn sent(hub: &Hub, to_repo: bool, id: MessageId) -> Reply {
    if to_repo {
        let known_repos = hub.repos();
        Reply::Sent(Sent { id, known_repos })
    } else {
        Reply::Posted(id)
    }
}

fn refused(why: impl ToString) -> Reply {
    Reply::Refused(why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use attachment::{File, LIMIT};
    use bus::{Answer, Sender};
    use fact_log::MemoryLog;
    use file_store::MemoryStorage;
    use repos::Bytes;
    use runner::{Conversation, MemoryUnits, Usage};

    #[test]
    fn requests_reach_the_hub() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
        )
        .unwrap();
        let sender = Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        };
        let say = |text: &str| Request::Say {
            sender: sender.clone(),
            to: None,
            text: text.into(),
        };
        let ask = Request::Ask {
            sender: sender.clone(),
            to: None,
            text: "Merge?".into(),
            files: vec![],
        };
        let show = |contents: Vec<u8>| Request::Show {
            sender: sender.clone(),
            text: String::new(),
            files: vec![File {
                name: "a.md".into(),
                contents,
            }],
        };
        let [first, second, third] = ["1", "2", "3"].map(|id| id.parse().unwrap());

        assert_eq!(reply(&hub, 6000, say("Building")), Reply::Posted(first));
        assert_eq!(reply(&hub, 6000, say("")), refused("the text is empty"));
        assert_eq!(reply(&hub, 6000, ask), Reply::Posted(second));
        assert_eq!(
            reply(&hub, 6000, Request::AnswerTo(second)),
            Reply::Answer(Answer::Open { later: false })
        );
        hub.reply(second, "Yes".into()).unwrap();
        assert_eq!(
            reply(&hub, 6000, Request::AnswerTo(second)),
            Reply::Answer(Answer::Closed {
                reply: Some("Yes".into())
            })
        );
        assert_eq!(
            reply(&hub, 6000, Request::AnswerTo(first)),
            refused("there is no question or document 1")
        );

        assert_eq!(
            reply(&hub, 6000, show(b"text".into())),
            Reply::Posted(third)
        );
        assert_eq!(
            reply(&hub, 6000, show(vec![b'a'; LIMIT + 1])),
            refused("the files of one message may be at most 5 MB together")
        );
    }

    #[test]
    fn repos_talk_through_the_hub() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
        )
        .unwrap();
        let [a, b] = ["a", "b"].map(|name| Sender {
            id: name.parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: name.parse().unwrap(),
        });
        let [one, two] = ["1", "2"].map(|id| id.parse().unwrap());
        let send = |request| reply(&hub, 6000, request);
        let inbox = |request| match send(request) {
            Reply::Inbox(Inbox { port, messages }) => {
                assert_eq!(port, 6000);
                messages.iter().map(|m| m.id).collect::<Vec<_>>()
            }
            other => panic!("{other:?}"),
        };

        let ask = send(Request::Ask {
            sender: a.clone(),
            to: Some(b.repo.clone()),
            text: "Which port?".into(),
            files: vec![],
        });
        let known_repos = vec![a.repo.clone()];
        assert_eq!(
            ask,
            Reply::Sent(Sent {
                id: one,
                known_repos
            })
        );
        assert_eq!(send(Request::Arrive(b.clone())), Reply::Done);
        let say = send(Request::Say {
            sender: a.clone(),
            to: Some(b.repo.clone()),
            text: "Hi".into(),
        });
        let known_repos = vec![a.repo.clone(), b.repo.clone()];
        assert_eq!(
            say,
            Reply::Sent(Sent {
                id: two,
                known_repos
            })
        );

        assert_eq!(inbox(Request::NextMessage(b.repo.clone())), [one]);
        let take = Request::Take {
            sender: b.clone(),
            message: one,
        };
        assert_eq!(send(take), Reply::Done);
        assert_eq!(inbox(Request::Unanswered(b.repo.clone())), [one]);
        let answer = |sender: &Sender| {
            send(Request::Reply {
                sender: sender.clone(),
                item: one,
                text: "5839".into(),
            })
        };
        assert_eq!(answer(&a), refused("1 is not for a"));
        assert_eq!(answer(&b), Reply::Done);
        assert_eq!(inbox(Request::Unanswered(b.repo.clone())), []);
        assert_eq!(
            send(Request::AnswerTo(one)),
            Reply::Answer(Answer::Answered {
                by: b.repo.clone(),
                reply: "5839".into()
            })
        );
    }

    #[test]
    fn sessions_are_started_and_stopped_through_the_hub() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let units = MemoryUnits::new(now);
        let name: bus::RepoName = "utsikt".parse().unwrap();
        let repo = Repo {
            name: name.clone(),
            dir: "/projects/utsikt".into(),
            memory: Bytes::gb(8),
        };
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(vec![repo], units.clone()),
        )
        .unwrap();
        let send = |request| reply(&hub, 6000, request);
        let start = || {
            send(Request::Start {
                repo: name.clone(),
                conversation: Conversation::Latest,
            })
        };
        assert_eq!(start(), Reply::Done);
        assert_eq!(start(), refused("a session of utsikt runs already"));
        assert_eq!(units.started(), [(name.clone(), Conversation::Latest)]);
        let usage = Usage {
            memory: Bytes(323 << 20),
            processes: 14,
        };
        units.uses(&name, usage);
        let Reply::Stopping(stopping) = send(Request::Stop(name.clone())) else {
            panic!("it didn't stop");
        };
        assert_eq!((stopping.processes, &*stopping.memory), (14, "320 MB"));
        let runs = Request::Runs {
            repo: name.clone(),
            run: stopping.run,
        };
        assert_eq!(send(runs), Reply::Runs(false));
        assert_eq!(
            send(Request::Stop(name.clone())),
            refused("nothing runs for utsikt")
        );
    }
}
