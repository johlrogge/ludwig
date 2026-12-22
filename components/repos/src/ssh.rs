//! What a repo's session may reach by SSH, with a key that it never reads.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use secrets::SecretId;
use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::Value;

/// A key from Secrets Manager, and the hosts that a session may use it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ssh {
    /// The key's id in the repo's project.
    pub key: SecretId,
    /// At least one, each name once.
    pub hosts: Vec<SshHost>,
    /// Where the hosts' keys are on this computer.
    pub known_hosts: PathBuf,
}

/// `user@name`, where the name is resolved on this computer when a session starts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct SshHost {
    pub user: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no host: write user@name, with letters, digits, dots, dashes and underscores")]
pub struct BadHost(String);

impl TryFrom<String> for SshHost {
    type Error = BadHost;

    fn try_from(host: String) -> Result<Self, BadHost> {
        // Each part goes into an ssh_config of its own, so nothing may break out of it.
        let plain = |part: &str| {
            let first = part.chars().next();
            first.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                && part.len() <= 253
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        };
        match host.split_once('@') {
            Some((user, name)) if plain(user) && plain(name) => Ok(Self {
                user: user.to_owned(),
                name: name.to_owned(),
            }),
            _ => Err(BadHost(host)),
        }
    }
}

impl FromStr for SshHost {
    type Err = BadHost;

    fn from_str(host: &str) -> Result<Self, BadHost> {
        host.to_owned().try_into()
    }
}

impl fmt::Display for SshHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.user, self.name)
    }
}

/// As the list has it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SshEntry {
    pub key: SecretId,
    pub hosts: Vec<SshHost>,
    pub known_hosts: String,
}

/// One key as an object, or several as a list of them.
pub(crate) struct SshEntries(pub Vec<SshEntry>);

impl<'de> Deserialize<'de> for SshEntries {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let entries = match Value::deserialize(deserializer)? {
            many @ Value::Array(_) => Vec::deserialize(many),
            one => SshEntry::deserialize(one).map(|one| vec![one]),
        };
        entries.map(Self).map_err(D::Error::custom)
    }
}

/// Why the keys can't be used. Each host has one key, so that ssh offers it no other.
pub(crate) fn check(entries: &[SshEntry]) -> Result<(), String> {
    if entries.is_empty() {
        return Err("ssh: the list has no key".into());
    }
    // ssh matches a host's block whatever the case.
    let mut seen: Vec<(String, usize)> = Vec::new();
    for (number, entry) in entries.iter().enumerate() {
        // By number: an id isn't shown.
        if let Some(first) = entries[..number].iter().position(|e| e.key == entry.key) {
            let (first, again) = (first + 1, number + 1);
            return Err(format!("ssh: key {again} is key {first} again"));
        }
        if entry.hosts.is_empty() {
            return Err("ssh: hosts is empty, so the key would be of no use".into());
        }
        for host in &entry.hosts {
            let lower = host.name.to_ascii_lowercase();
            match seen.iter().find(|(name, _)| *name == lower) {
                Some((_, at)) if *at == number => {
                    return Err(format!("ssh: {} is listed twice", host.name));
                }
                Some(_) => {
                    let name = &host.name;
                    return Err(format!("ssh: {name} is listed under two keys"));
                }
                None => seen.push((lower, number)),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_is_a_user_and_a_name_that_fit_on_a_line() {
        let host: SshHost = "admin@mdma-stage2.local".parse().unwrap();
        assert_eq!((&*host.user, &*host.name), ("admin", "mdma-stage2.local"));
        assert_eq!(host.to_string(), "admin@mdma-stage2.local");
        for bad in [
            "mdma.local",
            "@mdma.local",
            "admin@",
            "a@b@c",
            "admin@-oProxyCommand=x",
            "admin@mdma\n  ProxyCommand x",
            "admin@mdma local",
            "-l@mdma",
        ] {
            assert!(bad.parse::<SshHost>().is_err(), "{bad:?}");
        }
    }

    fn entry(key: &str, hosts: &[&str]) -> SshEntry {
        SshEntry {
            key: key.parse().unwrap(),
            hosts: hosts.iter().map(|h| h.parse().unwrap()).collect(),
            known_hosts: "/k".into(),
        }
    }

    #[test]
    fn each_host_once_and_at_least_one() {
        assert!(check(&[entry("k", &["a@x", "a@y"])]).is_ok());
        assert_eq!(
            check(&[entry("k", &["a@x", "b@x"])]).unwrap_err(),
            "ssh: x is listed twice"
        );
        assert!(check(&[entry("k", &[])]).is_err());
    }

    #[test]
    fn each_host_has_one_key_and_each_key_is_listed_once() {
        let two = [entry("k1", &["a@x"]), entry("k2", &["a@y", "b@z"])];
        assert!(check(&two).is_ok());
        let shared = [entry("k1", &["a@x"]), entry("k2", &["b@y", "b@X"])];
        assert_eq!(
            check(&shared).unwrap_err(),
            "ssh: X is listed under two keys"
        );
        assert_eq!(
            check(&[entry("k", &["a@Stage.local", "b@stage.LOCAL"])]).unwrap_err(),
            "ssh: stage.LOCAL is listed twice"
        );
        let again = [entry("k1", &["a@x"]), entry("k1", &["a@y"])];
        assert_eq!(check(&again).unwrap_err(), "ssh: key 2 is key 1 again");
        assert_eq!(check(&[]).unwrap_err(), "ssh: the list has no key");
        assert!(check(&[entry("k1", &["a@x"]), entry("k2", &[])]).is_err());
    }
}
