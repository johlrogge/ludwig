use std::error::Error;
use std::ffi::OsStr;
use std::net::Ipv4Addr;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use bus::{Ask, Door, MessageId, Parts, Refusal, RepoName, SendKey, Speaker};
use checkouts::{GitBox, GitCheckouts};
use chrono::{Local, Utc};
use errand::BoxedErrands;
use fact_log::FileLog;
use file_store::{DirStorage, FileStore};
use hicli::{Arg, command};
use hub::{Hub, HubError};
use ipc::{Call, Command, Listed, ListedArg, Reply, Request, Responder, RunNow, Sent, Server};
use program::Program;
use pushes::GitRefs;
use repos::{NameError, Private};
use runner::{Programs, Run, Runner, RunnerError, SystemdUnits};
use sandbox::{Sandboxes, Tools};
use secrets::Bws;
use sessions::{ClaudeCode, Watch};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinError, JoinHandle};
use tokio::time::MissedTickBehavior;

use crate::Ctx;
use crate::doors::Doors;
use crate::guide;
use crate::kept::KeptFile;
use crate::lan;

const DEFAULT_PORT: u16 = 5839;

/// How long open connections may delay a shutdown.
const GRACE: Duration = Duration::from_secs(2);

/// How often the hub looks at what it runs, and at what every session does. The second
/// costs a tenth of a second of processor time.
const LOOK_INTERVAL: Duration = Duration::from_secs(2);
const SESSIONS_INTERVAL: Duration = Duration::from_secs(5);

/// How often the hub checks that the sessions it started still hear it.
const CHECK_INTERVAL: Duration = Duration::from_secs(60);

/// How often the network door's certificate is looked at.
const CERTIFICATE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// How often the hub reads the issues of the listed repos, while the page is open.
const ISSUES_INTERVAL: Duration = Duration::from_secs(5);

/// How often the hub reads what the listed repos have to push, while the page is open.
const PUSHES_INTERVAL: Duration = Duration::from_secs(10);

/// How often the hub looks at the free space on the disks, whether or not the page is open:
/// the coordinator hears of a disk that becomes low.
const SPACE_INTERVAL: Duration = Duration::from_secs(60);

/// How often the hub measures what each listed repo takes, which walks every file in it:
/// first a while after the start, so that the start isn't slowed, and how long that may
/// take.
const SIZES_FIRST: Duration = Duration::from_secs(2 * 60);
const SIZES_INTERVAL: Duration = Duration::from_secs(30 * 60);
const SIZES_LIMIT: Duration = Duration::from_secs(10 * 60);

/// Where Nix keeps what it builds, on this computer's root disk or one of its own.
const NIX_STORE: &str = "/nix";

/// How long a look may take before the page says that nothing is known. The programs it asks
/// have limits of their own, but a disk that doesn't answer has none.
const OVERDUE: Duration = Duration::from_secs(12);

/// A request that takes this long to be served is told in the daemon's output.
const SLOW: Duration = Duration::from_secs(1);

/// The web page's port on 127.0.0.1, 5839 unless given
#[derive(Debug, Clone, Arg)]
#[arg(long = "port", metavar = "N")]
pub struct Port(Option<u16>);

/// Run the daemon: it keeps the log and the files, and serves the web page, until Ctrl-C
#[command]
pub fn serve(port: Port, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let ended = runtime.block_on(run(port.0.unwrap_or(DEFAULT_PORT), ctx));
    // A thread that waits for systemd or Claude Code has nothing left to do here.
    runtime.shutdown_background();
    ended
}

async fn run(port: u16, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    // The log's lock comes first, so a second daemon stops here before touching anything.
    let data_dir = ctx.paths.data_dir()?;
    let log = FileLog::open(&data_dir)?;
    let files = FileStore::new(DirStorage::open(&data_dir)?);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let (runner, mut problems, settings) = runner(ctx, &path)?;
    let lan = lan::open(&ctx.paths.page_file()?, &data_dir.join("tls")).await;
    let lan = lan.unwrap_or_else(|problem| {
        problems.push(problem);
        None
    });
    problems.extend(lan.as_ref().and_then(|lan| lan.notice.clone()));
    // Also in the log: the page may be what failed, and the probe reads only this.
    for problem in &problems {
        eprintln!("{problem}");
    }
    let watch = Watch::new(ClaudeCode::find(&path), repo_in);
    // Only the directories on the operator's list are read, never one that a session names:
    // their issues, and the goals in their tests.
    let hub = Hub::open(
        log,
        files,
        Utc::now,
        Local,
        runner,
        watch,
        hub::Files::on_disk(),
        hub::Stores {
            drafts: Box::new(KeptFile::in_dir(&data_dir, "drafts.json")),
            colors: Box::new(KeptFile::in_dir(&data_dir, "colors.json")),
        },
        problems,
    )?;
    // The commands that sessions ask for run in a box of their own, never in theirs.
    let errands = BoxedErrands::new(Tools::find(&path));
    let hub = hub.with_errands(errands, secrets(ctx, &path)?, hub::on_a_thread);
    // The files that they run on come from the repo's .git, never its working tree, and
    // what they keep from one run to the next is in Ludwig's data, which no session sees.
    let checkouts = checkouts(&path, data_dir.join("trees"));
    let hub = hub.with_checkouts(checkouts, data_dir.join("state"));
    // The disks of the listed repos, their sessions' homes, Ludwig's data and the Nix store.
    let nix = Path::new(NIX_STORE);
    let watched = hub::Watched {
        data: data_dir.clone(),
        nix: nix.exists().then(|| nix.to_owned()),
        warn: settings.warn,
        instance: ctx.paths.instance()?,
    };
    let hub = hub.with_disks(disk::OsDisks, watched);
    // What the listed repos have to push, from their own .git, by a git in a box of its
    // own: never fetched.
    let hub = hub.with_pushes(GitRefs::new(GitBox::new(boxer(&path))));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
    let port = listener.local_addr()?.port();
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let ipc = Server::listen(&ctx.paths.socket_address()?)?;
    // The doors of the listed repos are open before any session can be started. The others
    // follow at the first look at what runs.
    let mut doors = Doors::new(hub.clone(), ctx.paths.instance()?);
    doors.keep();

    let stop_ipc = ipc.stopper();
    // Dropped when the IPC side ends, also by a panic: a daemon without it must not go on.
    let (ipc_alive, ipc_ended) = oneshot::channel::<()>();
    let ipc = tokio::task::spawn_blocking({
        let hub = hub.clone();
        move || {
            let _alive = ipc_alive;
            ipc.run(|call, responder| respond(&hub, &Door::Shared, call, responder))
        }
    });

    let (stop_web, web_stopped) = watch::channel(());
    let stopped = move || {
        let mut stopped = web_stopped.clone();
        async move {
            let _ = stopped.changed().await;
        }
    };
    let network = lan.as_ref().map(|lan| lan.network.clone());
    let door = web::Door::Local { port, network };
    let web = axum::serve(listener, web::router(hub.clone(), door));
    let mut webs = vec![tokio::spawn(
        web.with_graceful_shutdown(stopped()).into_future(),
    )];
    let lan_url = lan.as_ref().map(|lan| lan.url.clone());
    let mut looks = vec![
        tokio::spawn(look_at_runs(hub.clone(), doors)),
        tokio::spawn(look_at_sessions(hub.clone())),
        tokio::spawn(look_at_issues(hub.clone())),
        tokio::spawn(look_at_pushes(hub.clone())),
        tokio::spawn(check_sessions(hub.clone())),
        tokio::spawn(look_at_space(hub.clone())),
        tokio::spawn(measure_sizes(hub.clone())),
    ];
    if let Some(lan) = lan {
        let web = axum::serve(lan.listener, web::router(hub.clone(), lan.door));
        webs.push(tokio::spawn(
            web.with_graceful_shutdown(stopped()).into_future(),
        ));
        let keeping = keep_certificate(hub.clone(), lan.certificate);
        looks.push(tokio::spawn(watched_over(hub.clone(), keeping)));
    }

    println!("Ludwig is at http://127.0.0.1:{port}/");
    if let Some(url) = lan_url {
        println!("and, for paired devices, on the network at {url}");
    }
    tokio::select! {
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
        _ = ipc_ended => {}
    }

    // Closing the hub ends the event streams, which would otherwise never finish. A
    // connection that is still open after the grace period is dropped.
    looks.iter().for_each(JoinHandle::abort);
    for look in looks {
        // It was aborted, and with it the doors are closed.
        let _ = look.await;
    }
    stop_ipc.stop();
    hub.close();
    drop(stop_web);
    let webs = all_ended(webs);
    if let Ok(ended) = tokio::time::timeout(GRACE, webs).await {
        for web in ended {
            web??;
        }
    }
    Ok(ipc.await??)
}

/// Every one of them, once all have ended.
async fn all_ended<T>(handles: Vec<JoinHandle<T>>) -> Vec<Result<T, JoinError>> {
    let mut ended = Vec::with_capacity(handles.len());
    for handle in handles {
        ended.push(handle.await);
    }
    ended
}

/// What starts the sessions, and what stands in its way, and how the disks are watched, as
/// the operator's list says. The rest works without it.
fn runner(
    ctx: &Ctx,
    path: &OsStr,
) -> Result<(Runner, Vec<String>, repos::DiskSettings), Box<dyn Error>> {
    let file = ctx.paths.repos_file()?;
    let in_file = |why: String| format!("{}: {why}", file.display());
    let home = ctx.paths.home();
    // What a session may never get: Ludwig's data, with the homes in it, and its settings.
    let settings = file.parent().unwrap_or(&file).to_owned();
    let data = ctx.paths.data_dir()?;
    let own = [data.clone(), settings.clone(), ctx.paths.runtime_dir()?];
    let private = Private::new(home, own);
    let (repos, mut problems, disk) = match repos::read(&file, home, &private, path, &data) {
        Ok(list) => {
            let problems = list.problems.iter().map(|bad| in_file(bad.to_string()));
            (list.repos, problems.collect(), list.disk)
        }
        Err(e) => (Vec::new(), vec![in_file(e.to_string())], Default::default()),
    };
    let ludwig = std::env::current_exe()?;
    let beside = ludwig.parent().unwrap_or(Path::new("/")).to_owned();
    let home = home.map(Path::to_owned);
    let sandboxes = Sandboxes::new(Tools::find(path), private, home, beside);
    let instance = ctx.paths.instance()?;
    let secrets = Box::new(secrets(ctx, path)?);
    let units = SystemdUnits::new(Programs::find(path), instance, sandboxes, secrets)?;
    if !repos.is_empty() {
        problems.extend(units.problem());
    }
    let runner = Runner::new(repos, units).joined_with(ludwig);
    Ok((runner, problems, disk))
}

/// The files that errands run on, read by a git in a box of its own, and kept in `store`.
fn checkouts(path: &OsStr, store: std::path::PathBuf) -> GitCheckouts {
    let git = Program::find("git", path);
    GitCheckouts::new(git, GitBox::new(boxer(path)), store)
}

/// git in a box of its own, for one repo's `.git` at a time.
fn boxer(path: &OsStr) -> checkouts::Boxer {
    let tools = Tools::find(path);
    let found = ["git", "sh", "stat"].map(|name| Program::find(name, path));
    Box::new(move |git_dir| {
        let programs = found
            .iter()
            .map(|program| program.path().map_err(|e| e.to_string()));
        let programs = programs.collect::<Result<Vec<_>, _>>()?;
        let boxed = sandbox::git_box(&tools, &programs, git_dir).map_err(|e| e.to_string())?;
        let [git, sh, stat] = <[_; 3]>::try_from(boxed.programs).map_err(|_| "three programs")?;
        Ok(checkouts::Boxed {
            line: boxed.line,
            git_dir: boxed.git_dir,
            git,
            sh,
            stat,
        })
    })
}

/// Where the repos' secrets come from: each repo's token is read by the daemon alone, and
/// never by a session.
fn secrets(ctx: &Ctx, path: &OsStr) -> Result<Bws, Box<dyn Error>> {
    let file = ctx.paths.repos_file()?;
    let tokens = file.parent().unwrap_or(&file).join("tokens");
    Ok(Bws::find(path, tokens, ctx.paths.instance()?.bws()))
}

/// The doors go by what runs, and close when this ends.
async fn look_at_runs(hub: Hub, mut doors: Doors) {
    let mut ticks = tokio::time::interval(LOOK_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let given_up = Hub::give_up_refresh;
        if look(&hub, OVERDUE, Hub::refresh, given_up).await.is_err() {
            return;
        }
        doors.keep();
    }
}

/// Whether the sessions that Ludwig started still hear it; a restart that this asks for is
/// done before the next check. What fails is said in the daemon's output, and tried again
/// at the next.
async fn check_sessions(hub: Hub) {
    let mut ticks = tokio::time::interval(CHECK_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let checking = hub.clone();
        let checked = tokio::task::spawn_blocking(move || checking.check_sessions()).await;
        match checked {
            Ok(Ok(())) => {}
            Ok(Err(error)) => eprintln!("ludwig: cannot check the sessions: {error}"),
            // It panicked, and so would the next.
            Err(_) => return,
        }
    }
}

/// Renew the network door's certificate when it is due, and say so on the page when that
/// fails or it is close to expiring.
async fn keep_certificate(hub: Hub, certificate: tls::Certificate) {
    let mut ticks = tokio::time::interval(CERTIFICATE_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let certificate = certificate.clone();
        let renewing = move || lan::renew(&certificate, time::OffsetDateTime::now_utc());
        // A panic here ends this, which `watched_over` tells.
        let problem = tokio::task::spawn_blocking(renewing).await;
        hub.network_has(problem.expect("renewing the certificate panicked"));
    }
}

/// Runs what keeps the network door's certificate, which never ends by itself: if it ends,
/// or panics, the page says so. Ending this ends it.
async fn watched_over(hub: Hub, keeping: impl Future<Output = ()> + Send + 'static) {
    struct Aborted(JoinHandle<()>);
    impl Drop for Aborted {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let mut keeping = Aborted(tokio::spawn(keeping));
    let how = match (&mut keeping.0).await {
        Err(e) if e.is_panic() => "failed",
        _ => "ended",
    };
    hub.network_has(Some(format!(
        "what renews the network door's certificate {how}; restart Ludwig to start it again"
    )));
}

/// Whether or not somebody has the page open: a disk that becomes low is told.
async fn look_at_space(hub: Hub) {
    let mut ticks = tokio::time::interval(SPACE_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let (at, given_up) = (Hub::look_at_space, Hub::give_up_space);
        if look(&hub, OVERDUE, at, given_up).await.is_err() {
            return;
        }
    }
}

/// The same for what the repos take, which the coordinator is told with a low disk. A
/// measuring that is given up still ends before the next begins: never two walks at once.
async fn measure_sizes(hub: Hub) {
    tokio::time::sleep(SIZES_FIRST).await;
    loop {
        let (at, given_up) = (Hub::measure_sizes, Hub::give_up_sizes);
        if look(&hub, SIZES_LIMIT, at, given_up).await.is_err() {
            return;
        }
        tokio::time::sleep(SIZES_INTERVAL).await;
    }
}

/// Only while somebody has the page open: nothing else needs it.
async fn look_at_sessions(hub: Hub) {
    let given_up = Hub::give_up_refresh_sessions;
    look_while_watched(hub, Hub::refresh_sessions, given_up, SESSIONS_INTERVAL).await;
}

/// The same for the issues.
async fn look_at_issues(hub: Hub) {
    let given_up = Hub::give_up_refresh_issues;
    look_while_watched(hub, Hub::refresh_issues, given_up, ISSUES_INTERVAL).await;
}

/// The same for what the repos have to push.
async fn look_at_pushes(hub: Hub) {
    let given_up = Hub::give_up_refresh_pushes;
    look_while_watched(hub, Hub::refresh_pushes, given_up, PUSHES_INTERVAL).await;
}

async fn look_while_watched(hub: Hub, at: fn(&Hub), give_up: fn(&Hub), interval: Duration) {
    loop {
        hub.watched().await;
        if look(&hub, OVERDUE, at, give_up).await.is_err() {
            return;
        }
        tokio::time::sleep(interval).await;
    }
}

/// One look, which is given up when it takes longer than the limit, whatever it waits for.
/// There is no next one until it has ended: that would wait for the same. An error means
/// that it panicked, and then the next one does too.
async fn look(
    hub: &Hub,
    limit: Duration,
    look: fn(&Hub),
    give_up: fn(&Hub),
) -> Result<(), JoinError> {
    let mut looking = tokio::task::spawn_blocking({
        let hub = hub.clone();
        move || look(&hub)
    });
    match tokio::time::timeout(limit, &mut looking).await {
        Ok(looked) => looked,
        Err(_) => {
            give_up(hub);
            looking.await
        }
    }
}

/// `None` if the directory has no name that can be a repo's.
fn repo_in(dir: &Path) -> Result<Option<RepoName>, String> {
    match repos::repo_of(dir) {
        Ok(name) => Ok(Some(name)),
        Err(NameError::NoName(_)) => Ok(None),
        Err(error) => {
            // The page shows one problem a line.
            let error = error.to_string();
            Err(error.lines().next().unwrap_or_default().to_owned())
        }
    }
}

/// All calls through one door come through here. Each is served on a thread of its own, so
/// that one that waits, for systemd, git or the disk, never holds up the next. One that
/// fails is refused: a client that got no reply would ask again, for good.
pub fn respond(hub: &Hub, door: &Door, call: Call, responder: Responder) {
    let (hub, door) = (hub.clone(), door.clone());
    thread::spawn(move || {
        let (kind, began) = (call.kind(), Instant::now());
        let served = panic::catch_unwind(AssertUnwindSafe(|| reply(&hub, &door, call)));
        let reply = served.unwrap_or_else(|_| {
            Reply::Refused(format!("the ludwig daemon failed while serving {kind}"))
        });
        if let Some(slow) = slow(kind, &door, began.elapsed()) {
            eprintln!("{slow}");
        }
        responder.reply(&reply);
    });
}

/// What the daemon's output says of a request that took long enough to be served to hold up
/// whoever waited for it. A lock that held it up says so too, just before.
fn slow(kind: &str, door: &Door, took: Duration) -> Option<String> {
    let through = match door {
        Door::Shared => "the shared socket".to_owned(),
        Door::Of(repo) => format!("the socket of {repo}"),
    };
    (took >= SLOW).then(|| format!("ludwig: a {kind} request through {through} took {took:.1?}"))
}

/// The door decides first who speaks, whatever is asked.
fn reply(hub: &Hub, door: &Door, call: Call) -> Reply {
    let reply = match call {
        Call::Session { from, what } => hub
            .admit(door, from)
            .and_then(|speaker| answer(hub, &speaker, what)),
        Call::Operator(command) => door
            .admit_operator()
            .map_err(HubError::from)
            .and_then(|()| obey(hub, command)),
    };
    reply.unwrap_or_else(refused)
}

fn answer(hub: &Hub, speaker: &Speaker, request: Request) -> Result<Reply, HubError> {
    // The log takes any key, as it was written; a new one has the shape that sessions make.
    let key = request.key().map(SendKey::check).transpose();
    key.map_err(Refusal::from)?;
    Ok(match request {
        Request::Say {
            to,
            text,
            issue,
            key,
        } => {
            let to_repo = to.is_some();
            sent(hub, to_repo, hub.say(speaker, to, text, issue, key)?)
        }
        Request::Ask {
            to,
            text,
            files,
            issue,
            options,
            parts,
            key,
        } => {
            let to_repo = to.is_some();
            let parts = parts.into_iter().map(|part| (part.text, part.options));
            let parts = Parts::new(options, parts.collect())?;
            let ask = Ask {
                to,
                text,
                issue,
                parts,
            };
            ask.check()?;
            sent(hub, to_repo, hub.ask(speaker, ask, files, key)?)
        }
        Request::Show {
            text,
            files,
            issue,
            key,
        } => Reply::Posted(hub.show(speaker, text, files, issue, key)?),
        Request::Blocked {
            reason,
            issue,
            on,
            key,
        } => done(hub.blocked(speaker, reason, issue, on, key)?),
        Request::Unblocked { issue, key } => Reply::Unblocked {
            ended: hub.unblocked(speaker, issue, key)?,
        },
        Request::AnswerTo(item) => Reply::Answer(hub.answer_to(speaker, item)?),
        Request::Arrive => done(hub.arrive(speaker)?),
        Request::NextMessage => Reply::Inbox(hub.next_message(speaker).into_iter().collect()),
        Request::Take(message) => done(hub.take(speaker, message)?),
        Request::Unanswered => Reply::Inbox(hub.unanswered(speaker)),
        Request::Reply { item, text, key } => done(hub.reply_from(speaker, item, text, key)?),
        Request::Files(item) => Reply::Files(hub.files(speaker, item)?),
        Request::Guide => Reply::Guide(guide::served()),
        Request::Doing(text) => done(hub.doing(speaker, text)?),
        Request::OnIssue { issue, agent, text } => done(hub.on_issue(speaker, agent, issue, text)?),
        Request::Told {
            reported,
            sequence,
            missed,
        } => done(hub.told(speaker, reported, sequence, missed)?),
        Request::Listening => Reply::Listening(hub.listening(speaker)?),
        Request::Run { name, values } => Reply::RunStarted(hub.run(speaker, &name, values)?),
        Request::RunResult(id) => Reply::RunResult(hub.run_result(speaker, id)?),
        Request::Commands => Reply::Commands(listed(hub.commands_of(speaker)?)),
    })
}

/// The commands as a session sees them: never their secrets, nor where they go.
fn listed(commands: Vec<(repos::CommandName, repos::Command)>) -> Vec<Listed> {
    let arg = |arg: &repos::Arg| match arg {
        repos::Arg::Fixed(fixed) => ListedArg::Fixed(fixed.clone()),
        repos::Arg::Slot {
            label,
            kind: repos::SlotKind::Number,
        } => ListedArg::Number(label.clone()),
        repos::Arg::Slot {
            kind: repos::SlotKind::Choice(choices),
            ..
        } => ListedArg::Choice(choices.clone()),
    };
    let listed = |(name, command): (repos::CommandName, repos::Command)| Listed {
        name: name.to_string(),
        program: command.program().display().to_string(),
        args: command.args().iter().map(arg).collect(),
        standing: command.standing(),
        checkout: command.checkout().map(|checkout| {
            let paths = checkout.paths().iter().map(|path| path.to_string());
            (checkout.branch().to_string(), paths.collect())
        }),
    };
    commands.into_iter().map(listed).collect()
}

fn obey(hub: &Hub, command: Command) -> Result<Reply, HubError> {
    Ok(match command {
        Command::Start { repo, conversation } => done(hub.start(&repo, conversation)?),
        Command::Stop { repo, run } => done(hub.stop(&repo, &run)?),
        Command::Run(repo) => Reply::Run(run_now(hub.run_of(&repo))?),
        Command::RunAnswer { id, run } => done(hub.answer_run(id, run)?),
    })
}

fn done((): ()) -> Reply {
    Reply::Done
}

fn run_now(run: Result<Run, HubError>) -> Result<RunNow, HubError> {
    Ok(match run {
        Ok(Run::Running { id, usage, .. }) => RunNow::Running {
            run: id,
            processes: usage.processes,
            memory: usage.memory.rounded().to_string(),
        },
        Ok(Run::LeftBehind { processes }) => RunNow::LeftBehind { processes },
        // One that isn't on the list is only known for as long as it has a process.
        Ok(Run::Stopped | Run::Failed { .. })
        | Err(HubError::Runner(RunnerError::NotManaged(_))) => RunNow::Nothing,
        Err(error) => return Err(error),
    })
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
    use crate::patience::tests::Seen;
    use crate::patience::{BACK, STUCK};
    use crate::talk::{send_key, tried_once};
    use attachment::{File, LIMIT};
    use bus::{Answer, Sender};
    use fact_log::Log;
    use fact_log::MemoryLog;
    use file_store::MemoryStorage;
    use ipc::Client;
    use issue::MemoryFiles;
    use repos::{Bytes, Repo};
    use runner::{Conversation, Found, MemoryUnits, RunId, Units, UnitsError, Usage};
    use sessions::MemorySessions;
    use std::sync::Mutex;
    use std::sync::mpsc::{self, Receiver, channel};

    fn call(from: &Sender, what: Request) -> Call {
        let from = from.clone();
        Call::Session { from, what }
    }

    fn no_sessions() -> Watch {
        Watch::new(MemorySessions::default(), |_| Ok(None))
    }

    #[test]
    fn requests_reach_the_hub() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let sender = Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        };
        let say = |text: &str| Request::Say {
            to: None,
            text: text.into(),
            issue: None,
            key: None,
        };
        let ask = Request::Ask {
            to: None,
            text: "Merge?".into(),
            files: vec![],
            issue: Some("13".parse().unwrap()),
            options: vec!["Yes".into()],
            parts: vec![],
            key: None,
        };
        let show = |contents: Vec<u8>| Request::Show {
            text: String::new(),
            files: vec![File {
                name: "a.md".into(),
                contents,
            }],
            issue: None,
            key: None,
        };
        let send = |request| reply(&hub, &Door::Shared, call(&sender, request));
        let [first, second, third] = ["1", "2", "3"].map(|id| id.parse().unwrap());

        let odd = Request::Say {
            to: None,
            text: "Building".into(),
            issue: None,
            key: Some(serde_json::from_str(r#""x""#).unwrap()),
        };
        let why = r#"a send key is 32 lowercase hex digits, not "x""#;
        assert_eq!(send(odd), refused(why));
        assert_eq!(send(say("Building")), Reply::Posted(first));
        assert_eq!(send(say("")), refused("the text is empty"));
        assert_eq!(send(ask), Reply::Posted(second));
        assert_eq!(
            send(Request::AnswerTo(second)),
            Reply::Answer(Answer::Open { later: false })
        );
        hub.reply(second, "Yes".into()).unwrap();
        assert_eq!(
            send(Request::AnswerTo(second)),
            Reply::Answer(Answer::Closed {
                reply: Some("Yes".into()),
                amended: false,
            })
        );
        assert_eq!(
            send(Request::AnswerTo(first)),
            refused("there is no question or document 1")
        );

        assert_eq!(send(show(b"text".into())), Reply::Posted(third));
        assert_eq!(
            send(show(vec![b'a'; LIMIT + 1])),
            refused("the files of one message may be at most 5 MB together")
        );
        let offering = |options: &[&str]| Request::Ask {
            to: None,
            text: "Merge?".into(),
            files: vec![],
            issue: None,
            options: options.iter().map(|&o| o.to_owned()).collect(),
            parts: vec![],
            key: None,
        };
        assert_eq!(
            send(offering(&["Yes", "No\nor yes"])),
            refused("the option \"No\\nor yes\" is more than one line")
        );
        assert_eq!(
            send(offering(&["1", "2", "3", "4", "5", "6", "7"])),
            refused("7 options are too many: a question offers at most 6")
        );
        let to_a_repo = Request::Ask {
            to: Some("utsikt".parse().unwrap()),
            text: "Port?".into(),
            files: vec![],
            issue: None,
            options: vec!["8080".into()],
            parts: vec![],
            key: None,
        };
        assert_eq!(
            send(to_a_repo),
            refused("options are for questions to the operator: the repo utsikt sees no buttons")
        );
        let part = |text: &str, options: &[&str]| ipc::PartRequest {
            text: text.into(),
            options: options.iter().map(|&o| o.to_owned()).collect(),
        };
        let asking = |to: Option<&str>, options: &[&str], parts| Request::Ask {
            to: to.map(|to| to.parse().unwrap()),
            text: "Vision".into(),
            files: vec![],
            issue: None,
            options: options.iter().map(|&o| o.to_owned()).collect(),
            parts,
            key: None,
        };
        let in_parts = |to, options| {
            let parts = vec![part("Who?", &[]), part("Port?", &["8080"])];
            asking(to, options, parts)
        };
        assert!(
            matches!(send(in_parts(None, &["Yes"])), Reply::Refused(why) if why.contains("before the first part"))
        );
        assert_eq!(
            send(in_parts(Some("utsikt"), &[])),
            refused(
                "parts are for questions to the operator: the repo utsikt sees no answer boxes"
            )
        );
        let one_part = asking(None, &[], vec![part("Who?", &[])]);
        assert!(matches!(send(one_part), Reply::Refused(why) if why.contains("at least 2")));
        assert_eq!(hub.subscribe().unwrap().borrow().bus.waiting.len(), 1);

        let blocked = |reason: &str| Request::Blocked {
            reason: reason.into(),
            issue: Some("13".parse().unwrap()),
            on: bus::WaitsOn::Something,
            key: None,
        };
        let unblocked = |issue: &str| Request::Unblocked {
            issue: Some(issue.parse().unwrap()),
            key: None,
        };
        assert_eq!(send(blocked(" ")), refused("the text is empty"));
        assert_eq!(send(blocked("No network")), Reply::Done);
        assert_eq!(
            send(unblocked("14")),
            refused(
                "the repo ludwig is not blocked on #14; `ludwig unblocked` without --issue ends \
                 its block"
            )
        );
        assert_eq!(send(unblocked("13")), Reply::Unblocked { ended: true });
        let nothing = Reply::Unblocked { ended: false };
        assert_eq!(send(unblocked("14")), nothing, "nothing to refuse");

        assert_eq!(send(Request::Guide), Reply::Guide(guide::served()));
        let doing = |text: &str| Request::Doing(text.into());
        assert_eq!(
            send(doing("Writing\nthe guide")),
            refused(
                "the text must be one line, without control or format characters: \"Writing\\nthe guide\""
            )
        );
        assert_eq!(send(doing("Writing the guide")), Reply::Done);
        let view = hub.subscribe().unwrap().borrow().clone();
        let doing = view.decks[0].doing.as_ref().map(|now| now.text.as_str());
        assert_eq!(doing, Some("Writing the guide"));

        let told = || Request::Told {
            reported: sessions::Reported::Doing(sessions::Doing::Working),
            sequence: 1,
            missed: None,
        };
        let Reply::Refused(why) = send(told()) else {
            panic!("a report through the shared socket was taken");
        };
        assert!(why.contains("its repo's own door"), "{why}");
        let door = Door::Of(sender.repo.clone());
        assert_eq!(reply(&hub, &door, call(&sender, told())), Reply::Done);
        let Reply::Refused(why) = send(Request::Listening) else {
            panic!("the shared socket was told who listens");
        };
        assert!(why.contains("its repo's own door"), "{why}");
        let Reply::Refused(why) = reply(&hub, &door, call(&sender, Request::Listening)) else {
            panic!("a session outside a run that Ludwig started was told who listens");
        };
        assert!(why.starts_with("Ludwig can't tell"), "{why}");
    }

    #[test]
    fn a_repo_runs_its_commands_through_its_own_door_and_only_the_operator_answers() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let name: bus::RepoName = "mdma".parse().unwrap();
        let (secret, env) = ("key-1".parse().unwrap(), "GH_TOKEN".parse().unwrap());
        let limit = Duration::from_secs(60);
        let args = vec![repos::Arg::Fixed("status".into())];
        let ci = repos::Command::for_tests("/usr/bin/gh", args, secret, env, false, limit);
        let repo = Repo {
            name: name.clone(),
            dir: "/projects/mdma".into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: [("ci".parse().unwrap(), ci)].into(),
        };
        let secrets = secrets::MemorySecrets::default().with(
            &name,
            &"key-1".parse().unwrap(),
            b"s3cr3t-token",
        );
        let errands = errand::MemoryErrands::default().then(Ok((0, b"green".to_vec())));
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(vec![repo], MemoryUnits::new(now)),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap()
        .with_errands(errands, secrets, |job| job());
        let sender = Sender {
            id: "session-m".parse().unwrap(),
            dir: "/projects/mdma".into(),
            repo: name.clone(),
        };
        let own = Door::Of(name.clone());
        let run = || Request::Run {
            name: "ci".into(),
            values: vec![],
        };
        let id = "1".parse().unwrap();
        let Reply::Refused(why) = reply(&hub, &Door::Shared, call(&sender, run())) else {
            panic!("a run through the shared socket was taken");
        };
        assert!(why.contains("only its repo has"), "{why}");
        assert_eq!(
            reply(&hub, &own, call(&sender, run())),
            Reply::RunStarted(id)
        );
        let result = || reply(&hub, &own, call(&sender, Request::RunResult(id)));
        assert_eq!(result(), Reply::RunResult(bus::RunResult::Open));
        let listed = Listed {
            name: "ci".into(),
            program: "/usr/bin/gh".into(),
            args: vec![ListedArg::Fixed("status".into())],
            standing: false,
            checkout: None,
        };
        let commands = reply(&hub, &own, call(&sender, Request::Commands));
        assert_eq!(commands, Reply::Commands(vec![listed]));
        let Reply::Refused(why) = reply(&hub, &Door::Shared, call(&sender, Request::Commands))
        else {
            panic!("the commands were listed through the shared socket");
        };
        assert!(why.contains("only its repo has"), "{why}");

        let answer = Call::Operator(Command::RunAnswer { id, run: true });
        assert_eq!(
            reply(&hub, &own, answer.clone()),
            refused(
                "only the operator starts, stops and looks at sessions, so the repo mdma can't"
            )
        );
        assert_eq!(result(), Reply::RunResult(bus::RunResult::Open));
        assert_eq!(reply(&hub, &Door::Shared, answer), Reply::Done);
        let done = bus::RunResult::Done {
            exit: 0,
            output: b"green".to_vec(),
            truncated: false,
        };
        assert_eq!(result(), Reply::RunResult(done));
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
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let [a, b] = ["a", "b"].map(|name| Sender {
            id: name.parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: name.parse().unwrap(),
        });
        let [one, two] = ["1", "2"].map(|id| id.parse().unwrap());
        let send = |from: &Sender, request| reply(&hub, &Door::Shared, call(from, request));
        let inbox = |request| match send(&b, request) {
            Reply::Inbox(messages) => messages.iter().map(|m| m.id).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };

        let ask = Request::Ask {
            to: Some(b.repo.clone()),
            text: "Which port?".into(),
            files: vec![],
            issue: None,
            options: vec![],
            parts: vec![],
            key: None,
        };
        let known_repos = vec![a.repo.clone()];
        assert_eq!(
            send(&a, ask),
            Reply::Sent(Sent {
                id: one,
                known_repos
            })
        );
        assert_eq!(send(&b, Request::Arrive), Reply::Done);
        let say = Request::Say {
            to: Some(b.repo.clone()),
            text: "Hi".into(),
            issue: None,
            key: None,
        };
        let known_repos = vec![a.repo.clone(), b.repo.clone()];
        assert_eq!(
            send(&a, say),
            Reply::Sent(Sent {
                id: two,
                known_repos
            })
        );

        assert_eq!(inbox(Request::NextMessage), [one]);
        assert_eq!(send(&b, Request::Take(one)), Reply::Done);
        assert_eq!(inbox(Request::Unanswered), [one]);
        let answer = |sender: &Sender| {
            let text = "5839".into();
            send(
                sender,
                Request::Reply {
                    item: one,
                    text,
                    key: None,
                },
            )
        };
        assert_eq!(answer(&a), refused("1 is not for a"));
        assert_eq!(answer(&b), Reply::Done);
        assert_eq!(inbox(Request::Unanswered), []);
        assert_eq!(
            send(&a, Request::AnswerTo(one)),
            Reply::Answer(Answer::Answered {
                by: b.repo.clone(),
                proven: false,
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
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(vec![repo], units.clone()),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let send = |command| reply(&hub, &Door::Shared, Call::Operator(command));
        let start = || {
            send(Command::Start {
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
            ..Usage::default()
        };
        units.uses(&name, usage);
        let now = || send(Command::Run(name.clone()));
        let run = RunId("run-1".into());
        let running = RunNow::Running {
            run: run.clone(),
            processes: 14,
            memory: "320 MB".into(),
        };
        assert_eq!(now(), Reply::Run(running));
        let stop = |run: &RunId| {
            send(Command::Stop {
                repo: name.clone(),
                run: run.clone(),
            })
        };
        let another = "that session of utsikt has ended; the one that runs now is another";
        assert_eq!(stop(&RunId("run-0".into())), refused(another));
        assert_eq!(stop(&run), Reply::Done);
        assert_eq!(now(), Reply::Run(RunNow::Nothing));
        assert_eq!(stop(&run), refused("nothing runs for utsikt"));
        units.becomes(&name, Run::LeftBehind { processes: 2 });
        assert_eq!(now(), Reply::Run(RunNow::LeftBehind { processes: 2 }));
        let unknown = send(Command::Run("mdma".parse().unwrap()));
        assert_eq!(unknown, Reply::Run(RunNow::Nothing));
        units.fail(Some(UnitsError("no systemd".into())));
        assert_eq!(now(), refused("no systemd"));
    }

    /// Its first list takes until the test lets it, and says when it is asked.
    struct SlowOnce(Mutex<Option<(mpsc::Sender<()>, Receiver<()>)>>);

    impl sessions::Sessions for SlowOnce {
        fn list(&self) -> Result<sessions::Listed, sessions::SessionsError> {
            if let Some((asked, go_on)) = self.0.lock().unwrap().take() {
                asked.send(()).unwrap();
                go_on.recv().unwrap();
            }
            Ok(sessions::Listed::default())
        }
    }

    #[tokio::test]
    async fn an_overdue_look_is_given_up_and_the_next_one_counts() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let ((asked, was_asked), (go_on, wait)) = (channel(), channel());
        let slow = SlowOnce(Mutex::new(Some((asked, wait))));
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
            Watch::new(slow, |_| Ok(None)),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let mut views = hub.subscribe().unwrap();
        let give_up = Hub::give_up_refresh_sessions;
        let looking = tokio::spawn({
            let hub = hub.clone();
            async move { look(&hub, Duration::ZERO, Hub::refresh_sessions, give_up).await }
        });
        views.changed().await.unwrap();
        let problem = |hub: &Hub| hub.subscribe().unwrap().borrow().problem.clone();
        assert!(problem(&hub).unwrap().contains("too long"));
        was_asked.recv().unwrap();
        go_on.send(()).unwrap();
        looking.await.unwrap().unwrap();
        assert!(problem(&hub).is_some(), "what it found is too old");
        let long = Duration::from_secs(600);
        look(&hub, long, Hub::refresh_sessions, give_up)
            .await
            .unwrap();
        assert_eq!(problem(&hub), None);
    }

    #[tokio::test]
    async fn the_page_says_when_the_certificate_is_no_longer_kept() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let problem = |hub: &Hub| hub.subscribe().unwrap().borrow().problem.clone();
        watched_over(hub.clone(), async { panic!("disk") }).await;
        assert!(
            problem(&hub)
                .unwrap()
                .contains("certificate failed; restart Ludwig")
        );
        watched_over(hub.clone(), async {}).await;
        assert!(problem(&hub).unwrap().contains("certificate ended"));

        // Ending the watch ends what it watches.
        let (alive, gone) = oneshot::channel::<()>();
        let watching = tokio::spawn(watched_over(hub.clone(), async move {
            let _alive = alive;
            std::future::pending::<()>().await;
        }));
        tokio::task::yield_now().await;
        watching.abort();
        assert!(gone.await.is_err(), "dropped with it");
    }

    #[tokio::test]
    async fn the_sessions_wait_for_somebody_to_look() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let is_watched = async || {
            let watched = tokio::time::timeout(Duration::ZERO, hub.watched());
            watched.await.is_ok()
        };
        assert!(!is_watched().await);
        let page = hub.subscribe();
        assert!(is_watched().await);
        drop(page);
        assert!(!is_watched().await);
    }

    #[tokio::test]
    async fn every_look_goes_on_when_somebody_looks() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let waiting = [(); 3].map(|()| {
            let hub = hub.clone();
            tokio::spawn(async move { hub.watched().await })
        });
        tokio::task::yield_now().await;
        assert!(waiting.iter().all(|look| !look.is_finished()));
        let _page = hub.subscribe();
        for look in waiting {
            let went_on = tokio::time::timeout(Duration::from_secs(5), look).await;
            went_on.expect("a look still waits").unwrap();
        }
    }

    /// A start takes until the test lets it.
    struct SlowStart(MemoryUnits, Mutex<Receiver<()>>);

    impl Units for SlowStart {
        fn start(&self, repo: &Repo, conversation: Conversation) -> Result<(), UnitsError> {
            self.1.lock().unwrap().recv().unwrap();
            self.0.start(repo, conversation)
        }

        fn stop(&self, repo: &bus::RepoName) -> Result<(), UnitsError> {
            self.0.stop(repo)
        }

        fn list(&self, repos: &[Repo]) -> Result<Vec<Found>, UnitsError> {
            self.0.list(repos)
        }
    }

    #[test]
    fn a_slow_start_holds_up_no_other_session() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let sender = Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/utsikt".into(),
            repo: "utsikt".parse().unwrap(),
        };
        let repo = Repo {
            name: sender.repo.clone(),
            dir: "/projects/utsikt".into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color: None,
            commands: Default::default(),
        };
        let (go_on, wait) = channel();
        let units = SlowStart(MemoryUnits::new(now), Mutex::new(wait));
        let hub = Hub::open(
            MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(vec![repo], units),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let server = Server::listen("inproc://slow-start").unwrap();
        let stop = server.stopper();
        let client = || Client::new("inproc://slow-start");
        thread::scope(|scope| {
            let serving = scope.spawn(|| {
                server.run(|call, responder| respond(&hub, &Door::Shared, call, responder))
            });
            let start = || client().start(sender.repo.clone(), Conversation::New);
            let (one, two) = (scope.spawn(start), scope.spawn(start));
            let ask = client().ask(sender.clone(), Ask::new(None, "Merge?"), vec![], send_key());
            let question = ask.unwrap().id;
            let open = Answer::Open { later: false };
            assert_eq!(client().answer_to(sender.clone(), question).unwrap(), open);
            assert_eq!(client().next_message(sender.clone()).unwrap(), None);
            assert!(!one.is_finished() && !two.is_finished());
            go_on.send(()).unwrap();
            let started = [one, two].map(|start| start.join().unwrap().is_ok());
            assert_ne!(started[0], started[1]);
            stop.stop();
            serving.join().unwrap().unwrap();
        });
    }

    /// Stores what it is given once the test lets it, and says when it is asked.
    struct SlowLog {
        log: MemoryLog,
        asked: mpsc::Sender<()>,
        go_on: Receiver<()>,
    }

    impl fact_log::Log for SlowLog {
        fn read(&self) -> Result<Vec<bus::Fact>, fact_log::LogError> {
            self.log.read()
        }

        fn append(&mut self, facts: &[bus::Fact]) -> Result<(), fact_log::LogError> {
            self.asked.send(()).unwrap();
            self.go_on.recv().unwrap();
            self.log.append(facts)
        }
    }

    #[test]
    fn a_slow_disk_holds_up_no_wait_through_the_same_door() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let ((asked, was_asked), (go_on, wait)) = (channel(), channel());
        let slow = SlowLog {
            log: MemoryLog::default(),
            asked,
            go_on: wait,
        };
        let hub = Hub::open(
            slow,
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let [a, b] = ["a", "b"].map(|name| Sender {
            id: format!("session-{name}").parse().unwrap(),
            dir: format!("/projects/{name}"),
            repo: name.parse().unwrap(),
        });
        let server = Server::listen("inproc://slow-disk").unwrap();
        let stop = server.stopper();
        let client = || Client::new("inproc://slow-disk");
        thread::scope(|scope| {
            // Dropped by a failure, which then ends the store, and the test.
            let go_on = go_on;
            let serving = scope.spawn(|| {
                server.run(|call, responder| respond(&hub, &Door::Shared, call, responder))
            });
            let asking = scope
                .spawn(|| client().ask(a.clone(), Ask::new(None, "Merge?"), vec![], send_key()));
            was_asked.recv().unwrap();
            assert_eq!(client().next_message(b.clone()).unwrap(), None);
            let refused = client().answer_to(a.clone(), "1".parse().unwrap());
            assert!(refused.is_err(), "not stored yet");
            assert!(!asking.is_finished());
            go_on.send(()).unwrap();
            assert_eq!(asking.join().unwrap().unwrap().id, "1".parse().unwrap());
            stop.stop();
            serving.join().unwrap().unwrap();
        });
    }

    /// Fails to store anything.
    struct BrokenLog;

    impl fact_log::Log for BrokenLog {
        fn read(&self) -> Result<Vec<bus::Fact>, fact_log::LogError> {
            Ok(Vec::new())
        }

        fn append(&mut self, _: &[bus::Fact]) -> Result<(), fact_log::LogError> {
            panic!("a bug in the log");
        }
    }

    #[test]
    fn a_request_that_fails_in_the_daemon_is_refused() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let hub = Hub::open(
            BrokenLog,
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(Vec::new(), MemoryUnits::new(now)),
            no_sessions(),
            hub::Files::memory(MemoryFiles::default()),
            hub::Stores::in_memory(),
            vec![],
        )
        .unwrap();
        let sender = Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        };
        let server = Server::listen("inproc://failing").unwrap();
        let stop = server.stopper();
        let client = Client::new("inproc://failing");
        thread::scope(|scope| {
            let serving = scope.spawn(|| {
                server.run(|call, responder| respond(&hub, &Door::Shared, call, responder))
            });
            let failed = "the ludwig daemon failed while serving";
            let said = client.say(sender.clone(), None, "Building".into(), None, send_key());
            let said = said.unwrap_err().to_string();
            assert_eq!(said, format!("{failed} say"));
            // The log's lock is poisoned now, and what needs it fails the same way.
            let asked = client.ask(
                sender.clone(),
                bus::Ask::new(None, "Merge?"),
                vec![],
                send_key(),
            );
            assert_eq!(asked.unwrap_err().to_string(), format!("{failed} ask"));
            stop.stop();
            serving.join().unwrap().unwrap();
        });
    }

    /// The first daemon records the question, and stops before it replies; the next one,
    /// from the same log, gets the try again.
    #[test]
    fn a_send_whose_reply_was_lost_is_recorded_once_also_by_a_restarted_daemon() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let log = MemoryLog::default();
        let open = || {
            Hub::open(
                log.clone(),
                FileStore::new(MemoryStorage::default()),
                now,
                Utc,
                Runner::new(Vec::new(), MemoryUnits::new(now)),
                no_sessions(),
                hub::Files::memory(MemoryFiles::default()),
                hub::Stores::in_memory(),
                vec![],
            )
            .unwrap()
        };
        let address = "inproc://lost-reply";
        let serve = |hub: Hub, lose: bool| {
            let server = Server::listen(address).unwrap();
            let stop = server.stopper();
            let serving = thread::spawn(move || {
                server.run(|call, responder| match lose {
                    true => drop(reply(&hub, &Door::Shared, call)),
                    false => respond(&hub, &Door::Shared, call, responder),
                })
            });
            (stop, serving)
        };
        let stop = |(stop, serving): (
            ipc::Stopper,
            thread::JoinHandle<Result<(), ipc::ServerError>>,
        )| {
            stop.stop();
            serving.join().unwrap().unwrap();
        };
        let mut first = Some(serve(open(), true));
        let mut next = None;
        let seen = Seen::default();
        let mut patience = seen.patience_and(|| {
            if let Some(first) = first.take() {
                stop(first);
                next = Some(serve(open(), false));
            }
        });
        let sender = Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
            repo: "ludwig".parse().unwrap(),
        };
        let client = Client::new(address).within(Duration::from_millis(200));
        let ask = |key| client.ask(sender.clone(), bus::Ask::new(None, "Merge?"), vec![], key);
        let sent = tried_once(&mut patience, send_key(), ask).unwrap();
        drop(patience);
        assert_eq!(sent.id, "1".parse().unwrap());
        assert_eq!(seen.take(), [STUCK, "500ms", BACK]);
        let questions = log
            .read()
            .unwrap()
            .into_iter()
            .filter(|fact| matches!(fact.value(), bus::Value::Question { .. }));
        assert_eq!(questions.count(), 1);

        let again = client.ask(
            sender.clone(),
            bus::Ask::new(None, "Merge?"),
            vec![],
            send_key(),
        );
        assert_eq!(again.unwrap().id, "2".parse().unwrap(), "a new send is new");
        stop(next.take().unwrap());
    }

    #[test]
    fn a_request_that_held_up_its_caller_is_told() {
        let mdma = Door::Of("mdma".parse().unwrap());
        let told = slow("next_message", &mdma, Duration::from_millis(6200));
        let expected = "ludwig: a next_message request through the socket of mdma took 6.2s";
        assert_eq!(told.as_deref(), Some(expected));
        assert_eq!(slow("ask", &Door::Shared, Duration::from_millis(999)), None);
    }
}
