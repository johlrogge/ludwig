use std::error::Error;
use std::net::Ipv4Addr;
use std::time::Duration;

use chrono::{Local, Utc};
use fact_log::FileLog;
use hicli::{Arg, command};
use hub::Hub;
use ipc::{Reply, Request, Server};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;

use crate::Ctx;

const DEFAULT_PORT: u16 = 5839;

/// How long open connections may delay a shutdown.
const GRACE: Duration = Duration::from_secs(2);

/// The web page's port on 127.0.0.1, 5839 unless given
#[derive(Debug, Clone, Arg)]
#[arg(long = "port", metavar = "N")]
pub struct Port(Option<u16>);

/// Run the daemon: it keeps the log and serves the web page, until Ctrl-C
#[command]
pub fn serve(port: Port, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run(port.0.unwrap_or(DEFAULT_PORT), ctx))
}

async fn run(port: u16, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    // The log's lock comes first, so a second daemon stops here before touching anything.
    let hub = Hub::open(FileLog::open(&ctx.paths.log_dir()?)?, Utc::now, Local)?;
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
            ipc.run(|request| reply(&hub, request))
        }
    });

    let (stop_web, web_stopped) = oneshot::channel::<()>();
    let web = axum::serve(listener, web::router(hub.clone(), port));
    let web = web.with_graceful_shutdown(async {
        let _ = web_stopped.await;
    });
    let web = tokio::spawn(web.into_future());

    println!("Ludwig is at http://127.0.0.1:{port}/");
    tokio::select! {
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
        _ = ipc_ended => {}
    }

    // Closing the hub ends the event streams, which would otherwise never finish. A
    // connection that is still open after the grace period is dropped.
    stop_ipc.stop();
    hub.close();
    drop(stop_web);
    if let Ok(ended) = tokio::time::timeout(GRACE, web).await {
        ended??;
    }
    Ok(ipc.await??)
}

fn reply(hub: &Hub, request: Request) -> Reply {
    let posted = match request {
        Request::Say { sender, text } => hub.say(&sender, text),
        Request::Ask { sender, text } => hub.ask(&sender, text),
        Request::AnswerTo(question) => {
            return hub.answer_to(question).map_or_else(refused, Reply::Answer);
        }
    };
    posted.map_or_else(refused, Reply::Posted)
}

fn refused(why: impl ToString) -> Reply {
    Reply::Refused(why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bus::Sender;
    use fact_log::MemoryLog;

    #[test]
    fn requests_reach_the_hub() {
        let now = || "2026-12-21T11:03:00Z".parse().unwrap();
        let hub = Hub::open(MemoryLog::default(), now, Utc).unwrap();
        let sender = Sender {
            id: "session-a".parse().unwrap(),
            dir: "/projects/ludwig".into(),
        };
        let say = |text: &str| Request::Say {
            sender: sender.clone(),
            text: text.into(),
        };
        let ask = Request::Ask {
            sender: sender.clone(),
            text: "Merge?".into(),
        };
        let (first, second) = ("1".parse().unwrap(), "2".parse().unwrap());

        assert_eq!(reply(&hub, say("Building")), Reply::Posted(first));
        assert_eq!(reply(&hub, say("")), refused("the text is empty"));
        assert_eq!(reply(&hub, ask), Reply::Posted(second));
        assert_eq!(reply(&hub, Request::AnswerTo(second)), Reply::Answer(None));
        hub.answer(second, "Yes".into()).unwrap();
        assert_eq!(
            reply(&hub, Request::AnswerTo(second)),
            Reply::Answer(Some("Yes".into()))
        );
        assert_eq!(
            reply(&hub, Request::AnswerTo(first)),
            refused("there is no question 1")
        );
    }
}
