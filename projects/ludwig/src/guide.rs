//! How sessions work with Ludwig: the daemon that runs serves its own guide, so a session
//! reads the version that it talks to.

use std::error::Error;

use attachment::ContentHash;
use hicli::command;
use ipc::{Client, ClientError};

use crate::Ctx;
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
/// restarted with another guide. Its version goes to stderr.
#[command]
pub fn guide(session: Session, ctx: &Ctx) -> Result<(), Box<dyn Error>> {
    let guide = client(ctx)?.guide(sender(session)?)?;
    eprintln!("guide {}", guide.version);
    print!("{}", guide.text);
    Ok(())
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
    fn the_guide_tells_of_every_way_to_talk_to_ludwig() {
        for command in [
            "ludwig say",
            "ludwig doing",
            "ludwig ask",
            "--option",
            "ludwig show",
            "ludwig blocked",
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
