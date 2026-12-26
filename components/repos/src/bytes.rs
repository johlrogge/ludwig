use std::fmt;
use std::str::FromStr;

use serde::Deserialize;

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;

/// An amount of memory or disk. It is written and shown in the units systemd uses, where
/// 1 GB is 1024 MB.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "String")]
pub struct Bytes(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("an amount of memory is a whole number above zero with G or M, such as \"8G\"")]
pub struct BadBytes;

impl Bytes {
    pub const fn gb(n: u64) -> Self {
        Self(n * GB)
    }

    /// Coarse enough that what an idle session uses mostly looks the same each time.
    /// From 1 GB, showing it is enough.
    pub fn rounded(self) -> Self {
        const STEP: u64 = 10 * MB;
        if self.0 >= GB {
            return self;
        }
        Self((self.0 + STEP / 2) / STEP * STEP)
    }
}

impl FromStr for Bytes {
    type Err = BadBytes;

    fn from_str(text: &str) -> Result<Self, BadBytes> {
        let (number, unit) = match (text.strip_suffix('G'), text.strip_suffix('M')) {
            (Some(number), _) => (number, GB),
            (_, Some(number)) => (number, MB),
            (None, None) => return Err(BadBytes),
        };
        let number: u64 = number.parse().map_err(|_| BadBytes)?;
        let bytes = number.checked_mul(unit).filter(|bytes| *bytes > 0);
        bytes.map(Self).ok_or(BadBytes)
    }
}

impl TryFrom<String> for Bytes {
    type Error = BadBytes;

    fn try_from(text: String) -> Result<Self, BadBytes> {
        text.parse()
    }
}

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 < GB {
            return write!(f, "{} MB", self.0 / MB);
        }
        let tenths = (self.0 * 10 + GB / 2) / GB;
        match (tenths / 10, tenths % 10) {
            (whole, 0) => write!(f, "{whole} GB"),
            (whole, tenth) => write!(f, "{whole}.{tenth} GB"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_read_and_shown() {
        for (text, shown) in [
            ("8G", "8 GB"),
            ("16G", "16 GB"),
            ("1536M", "1.5 GB"),
            ("512M", "512 MB"),
        ] {
            assert_eq!(text.parse::<Bytes>().unwrap().to_string(), shown);
        }
        for text in ["", "8", "G", "0G", "-1G", "1.5G", "8 GB", "99999999999G"] {
            assert_eq!(text.parse::<Bytes>(), Err(BadBytes), "{text}");
        }
    }

    #[test]
    fn what_is_used_is_rounded() {
        for (bytes, shown) in [
            (0, "0 MB"),
            (323 * MB, "320 MB"),
            (325 * MB, "330 MB"),
            (GB - 1, "1020 MB"),
            (GB * 12 / 10, "1.2 GB"),
        ] {
            assert_eq!(Bytes(bytes).rounded().to_string(), shown);
        }
    }
}
