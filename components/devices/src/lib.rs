//! The devices that may use the page over the network, such as the operator's phone.
//!
//! A device pairs once, with a short [`Code`] that only this computer's page shows, and gets
//! a [`Token`] that it keeps as a cookie. Only the token's [`TokenHash`] is stored, as the
//! facts that [`Devices`] folds. Codes live in memory only, in [`Pairing`].

mod pairing;
mod random;
mod token;

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

pub use pairing::{CODE_LENGTH, Code, LIFETIME, PairError, Pairing, TRIES};
pub use random::{OsRandom, Random};
pub use token::{BadToken, Token, TokenHash};

/// A paired device, numbered in the order they were paired. A revoked device's number is
/// never given out again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(u32);

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for DeviceId {
    type Err = std::num::ParseIntError;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        id.parse().map(Self)
    }
}

/// What is stored about devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceFact {
    Paired {
        id: DeviceId,
        name: DeviceName,
        hash: TokenHash,
        at: DateTime<Utc>,
    },
    Revoked {
        id: DeviceId,
    },
}

/// What the operator calls a device: one line, not blank, at most [`DeviceName::LONGEST`]
/// characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DeviceName(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "a device's name must be one line of 1 to {} characters, without control characters",
    DeviceName::LONGEST
)]
pub struct BadName;

impl DeviceName {
    pub const LONGEST: usize = 60;

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for DeviceName {
    type Error = BadName;

    fn try_from(name: String) -> Result<Self, BadName> {
        let name = name.trim();
        let length = name.chars().count();
        if !(1..=Self::LONGEST).contains(&length) || name.chars().any(char::is_control) {
            return Err(BadName);
        }
        Ok(Self(name.to_owned()))
    }
}

impl From<DeviceName> for String {
    fn from(name: DeviceName) -> Self {
        name.0
    }
}

impl fmt::Display for DeviceName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A device that is paired now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub name: DeviceName,
    pub paired_at: DateTime<Utc>,
    hash: TokenHash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("there is no paired device {0}")]
pub struct UnknownDevice(pub DeviceId);

/// The fold of every [`DeviceFact`]: the devices that are paired now.
#[derive(Debug, Clone, Default)]
pub struct Devices {
    paired: BTreeMap<DeviceId, Device>,
    /// The number the next device gets.
    next: u32,
}

impl Devices {
    pub fn apply(&mut self, fact: DeviceFact) {
        match fact {
            DeviceFact::Paired { id, name, hash, at } => {
                self.next = self.next.max(id.0 + 1);
                let device = Device {
                    id,
                    name,
                    paired_at: at,
                    hash,
                };
                self.paired.insert(id, device);
            }
            DeviceFact::Revoked { id } => {
                self.next = self.next.max(id.0 + 1);
                self.paired.remove(&id);
            }
        }
    }

    /// The fact that pairs a new device, which proves itself with `token` from then on.
    pub fn pair(&self, name: DeviceName, token: &Token, at: DateTime<Utc>) -> DeviceFact {
        let id = DeviceId(self.next.max(1));
        let hash = token.hash();
        DeviceFact::Paired { id, name, hash, at }
    }

    pub fn revoke(&self, id: DeviceId) -> Result<DeviceFact, UnknownDevice> {
        if !self.paired.contains_key(&id) {
            return Err(UnknownDevice(id));
        }
        Ok(DeviceFact::Revoked { id })
    }

    /// The device that `token` proves, if one is paired. Every paired device's hash is
    /// compared in constant time, so the time taken tells nothing about the token.
    pub fn admit(&self, token: &Token) -> Option<DeviceId> {
        let hash = token.hash();
        let mut found = None;
        for device in self.paired.values() {
            if bool::from(device.hash.as_bytes().ct_eq(hash.as_bytes())) {
                found = Some(device.id);
            }
        }
        found
    }

    pub fn is_paired(&self, id: DeviceId) -> bool {
        self.paired.contains_key(&id)
    }

    /// The paired devices, oldest first.
    pub fn list(&self) -> impl Iterator<Item = &Device> {
        self.paired.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives 0, 1, 2, … as bytes, so every token differs from the one before it.
    pub(crate) struct Counting(pub u8);

    impl Random for Counting {
        fn fill(&mut self, bytes: &mut [u8]) {
            for byte in bytes {
                *byte = self.0;
                self.0 = self.0.wrapping_add(1);
            }
        }
    }

    fn at() -> DateTime<Utc> {
        "2026-12-22T10:00:00Z".parse().unwrap()
    }

    fn name(name: &str) -> DeviceName {
        name.to_owned().try_into().unwrap()
    }

    #[test]
    fn a_paired_device_is_admitted_by_its_token_until_it_is_revoked() {
        let mut random = Counting(0);
        let mut devices = Devices::default();
        let (phone, tablet) = (Token::new(&mut random), Token::new(&mut random));
        let paired = devices.pair(name("Phone"), &phone, at());
        devices.apply(paired);
        devices.apply(devices.pair(name("Tablet"), &tablet, at()));
        let [one, two] = ["1", "2"].map(|id| id.parse::<DeviceId>().unwrap());
        assert_eq!(devices.admit(&phone), Some(one));
        assert_eq!(devices.admit(&tablet), Some(two));
        assert_eq!(devices.admit(&Token::new(&mut random)), None);

        devices.apply(devices.revoke(one).unwrap());
        assert_eq!(devices.admit(&phone), None);
        assert_eq!(devices.admit(&tablet), Some(two));
        assert_eq!(devices.revoke(one), Err(UnknownDevice(one)));
        let names: Vec<_> = devices.list().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Tablet"]);
    }

    #[test]
    fn a_revoked_number_is_never_given_out_again() {
        let mut random = Counting(0);
        let mut devices = Devices::default();
        devices.apply(devices.pair(name("Phone"), &Token::new(&mut random), at()));
        devices.apply(devices.revoke("1".parse().unwrap()).unwrap());
        let DeviceFact::Paired { id, .. } =
            devices.pair(name("Phone"), &Token::new(&mut random), at())
        else {
            panic!("a pairing")
        };
        assert_eq!(id.to_string(), "2");
    }

    #[test]
    fn a_name_is_one_short_line() {
        let named = |n: &str| DeviceName::try_from(n.to_owned()).map(String::from);
        assert_eq!(named("  Joakim's phone "), Ok("Joakim's phone".into()));
        assert_eq!(named(" "), Err(BadName));
        assert_eq!(named("Phone\nTablet"), Err(BadName));
        assert_eq!(named(&"x".repeat(61)), Err(BadName));
        assert!(named(&"ö".repeat(60)).is_ok());
    }
}
