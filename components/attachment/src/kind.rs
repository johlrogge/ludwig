use serde::{Deserialize, Serialize};

/// What a file is shown as. HTML and SVG are text too: the page shows their source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Text,
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl FileKind {
    /// Pictures by their first bytes, and any other UTF-8 as text. `None` for the rest.
    pub fn of(contents: &[u8]) -> Option<Self> {
        match contents {
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(Self::Png),
            [0xff, 0xd8, 0xff, ..] => Some(Self::Jpeg),
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(Self::Gif),
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => Some(Self::Webp),
            _ => std::str::from_utf8(contents).ok().map(|_| Self::Text),
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Self::Text => "text/plain; charset=utf-8",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_is_told_from_the_contents() {
        for (contents, kind) in [
            (&b"\x89PNG\r\n\x1a\n\0\0"[..], Some(FileKind::Png)),
            (b"\xff\xd8\xff\xe0", Some(FileKind::Jpeg)),
            (b"GIF87a", Some(FileKind::Gif)),
            (b"GIF89a", Some(FileKind::Gif)),
            (b"RIFF\x01\x02\x03\x04WEBPVP8 ", Some(FileKind::Webp)),
            (b"RIFF\x01\x02\x03\xffWAVE", None),
            (b"\x7fELF\xff", None),
            (b"<svg onload='alert(1)'/>", Some(FileKind::Text)),
            (b"<!doctype html>", Some(FileKind::Text)),
            ("fågel".as_bytes(), Some(FileKind::Text)),
            (b"", Some(FileKind::Text)),
        ] {
            assert_eq!(FileKind::of(contents), kind, "{contents:?}");
        }
    }
}
