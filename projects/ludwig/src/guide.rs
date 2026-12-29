//! How sessions work with Ludwig: the daemon that runs serves its own guide, so a session
//! reads the version that it talks to.

use std::error::Error;

use attachment::ContentHash;
use hicli::command;
use ipc::{Client, ClientError};

use crate::Ctx;
use crate::inbox::seen_files;
use crate::patience::Patience;
use crate::seen::Kept;
use crate::talk::{Session, client, sender};

const TEXT: &str = include_str!("../../../templates/guide.md");

/// How many hex digits of the text's hash its version has.
const VERSION_LENGTH: usize = 12;

/// The guide that this daemon serves.
pub fn served() -> ipc::Guide {
    ipc::Guide {
        text: TEXT.to_owned(),
        version: version_of(TEXT),
    }
}

fn version_of(text: &str) -> String {
    let mut hash = ContentHash::of(text.as_bytes()).to_string();
    hash.truncate(VERSION_LENGTH);
    hash
}

/// Print how a session works with Ludwig, as the daemon that runs has it
///
/// Run it at the start of a session, and again when `ludwig inbox` says that Ludwig
/// restarted with another guide. Its version goes to stderr, and the session's commands
/// keep it. While Ludwig is down, it waits.
#[command]
pub fn guide(session: Session, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let (client, sender) = (client(ctx)?, sender(session)?);
    let seen = seen_files(ctx);
    let text = read(&client, &sender, &seen, &mut Patience::real())?;
    print!("{text}");
    Ok(())
}

/// The guide's text, once the version is kept as the one the session saw.
fn read(
    client: &Client,
    sender: &bus::Sender,
    seen: &Kept,
    patience: &mut Patience,
) -> Result<String, Box<dyn Error>> {
    let guide = patience.call(|| client.guide(sender.clone()))?;
    seen.set(&sender.id, &guide.version);
    eprintln!("guide {}", guide.version);
    Ok(guide.text)
}

/// The version of the guide that the daemon serves; `None` for a daemon from before guides.
pub fn version(client: &Client, sender: &bus::Sender) -> Result<Option<String>, ClientError> {
    match client.guide(sender.clone()) {
        Ok(guide) => Ok(Some(guide.version)),
        Err(ClientError::OtherVersion(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_changes_with_the_text() {
        let version = served().version;
        assert_eq!(version.len(), VERSION_LENGTH);
        assert_eq!(version, version_of(TEXT));
        assert_ne!(version, version_of(&format!("{TEXT}\n")));
    }

    #[test]
    fn reading_the_guide_waits_for_ludwig_and_keeps_its_version() {
        use crate::patience::tests::Seen;
        use crate::patience::{BACK, DOWN};
        use crate::seen::{GuideSeen, MemorySeen};
        use crate::test_daemon::{Counted, daemon, sender};
        use std::sync::Arc;

        let address = "inproc://guide-read";
        let counted = Arc::new(Counted::default());
        let mut running = None;
        let paused = Seen::default();
        let mut patience = paused.patience_and(|| {
            let answer = bus::Answer::Open { later: false };
            running.get_or_insert_with(|| daemon(address, &answer, &counted));
        });
        let seen = MemorySeen::default();
        let told = std::cell::RefCell::new(Vec::new());
        let tell = |line: &str| told.borrow_mut().push(line.to_owned());
        let kept = Kept::new(Ok(Box::new(&seen)), "memory".into(), tell);
        let unkept = Kept::new(Err("no HOME".into()), "XDG_STATE_HOME".into(), tell);
        let client = Client::new(address);
        let text = read(&client, &sender(), &kept, &mut patience).unwrap();
        let again = read(&client, &sender(), &unkept, &mut patience).unwrap();
        assert_eq!(again, text, "it goes on without it");
        assert_eq!(told.borrow().len(), 1);
        drop(patience);
        assert_eq!(text, "# Guide\n");
        assert_eq!(paused.take(), [DOWN, "500ms", BACK]);
        assert_eq!(seen.get(&sender().id).unwrap().as_deref(), Some("1"));
        running.take().unwrap().stop();
    }

    #[test]
    fn the_guide_tells_of_every_way_to_talk_to_ludwig() {
        for command in [
            "ludwig say",
            "ludwig doing",
            "ludwig doing --issue",
            "--agent",
            "status: doing",
            "status: done",
            "ludwig ask",
            "--option",
            "ludwig show",
            "ludwig blocked",
            "--on operator",
            "ludwig unblocked",
            "ludwig inbox",
            "ludwig reply",
            "ludwig answer",
            "needs",
            "Task from Ludwig's coordinator",
            "ssh",
        ] {
            assert!(TEXT.contains(command), "{command}");
        }
    }
}
