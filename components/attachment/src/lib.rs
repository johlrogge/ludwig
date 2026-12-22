//! Files attached to a message. A [`File`] is what a session sends; an [`Attachment`]
//! is what the log keeps of it. Nothing here does I/O.

mod hash;
mod kind;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

pub use hash::{ContentHash, NotAHash};
pub use kind::FileKind;

/// The most that all files of one message may hold together, in bytes.
pub const LIMIT: usize = 5_000_000;

/// A file as it is sent. The contents are Base64 on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    /// The path as the session gave it, only for showing.
    pub name: String,
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub contents: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub kind: FileKind,
    pub hash: ContentHash,
}

/// Why files can't be attached.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unfit {
    #[error("the files of one message may be at most {} MB together", LIMIT / 1_000_000)]
    TooLarge,
    #[error("{0}: neither text nor a PNG, JPEG, GIF or WebP picture")]
    UnknownKind(String),
}

/// What to keep of the files of one message, in the same order.
pub fn attach(files: &[File]) -> Result<Vec<Attachment>, Unfit> {
    if files.iter().map(|file| file.contents.len()).sum::<usize>() > LIMIT {
        return Err(Unfit::TooLarge);
    }
    files
        .iter()
        .map(|File { name, contents }| {
            Ok(Attachment {
                name: name.clone(),
                kind: FileKind::of(contents).ok_or_else(|| Unfit::UnknownKind(name.clone()))?,
                hash: ContentHash::of(contents),
            })
        })
        .collect()
}

/// Bytes as Base64, for `serialize_with`.
pub fn to_base64<S: Serializer>(contents: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&STANDARD.encode(contents))
}

/// Bytes from Base64, for `deserialize_with`.
pub fn from_base64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    let text = String::deserialize(deserializer)?;
    STANDARD.decode(text).map_err(de::Error::custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, contents: &[u8]) -> File {
        File {
            name: name.into(),
            contents: contents.into(),
        }
    }

    #[test]
    fn a_file_survives_the_wire() {
        let sent = file("a.png", &[0, 0xff, b'"', b'\n']);
        let json = serde_json::to_string(&sent).unwrap();
        assert_eq!(json, r#"{"name":"a.png","contents":"AP8iCg=="}"#);
        assert_eq!(serde_json::from_str::<File>(&json).unwrap(), sent);
    }

    #[test]
    fn the_limit_is_for_all_files_together() {
        let half = vec![b'a'; LIMIT / 2];
        let mut files = [file("a", &half), file("b", &half)];
        assert_eq!(attach(&files).unwrap().len(), 2);
        files[1].contents.push(b'a');
        let error = attach(&files).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the files of one message may be at most 5 MB together"
        );
    }

    #[test]
    fn a_refused_file_is_named() {
        let error = attach(&[file("ok.md", b"ok"), file("bin/tool", b"\x7fELF\xff")]);
        assert_eq!(
            error.unwrap_err().to_string(),
            "bin/tool: neither text nor a PNG, JPEG, GIF or WebP picture"
        );
    }
}
