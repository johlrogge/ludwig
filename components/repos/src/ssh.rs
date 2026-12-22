//! What a repo's session may reach by SSH, with a key that it never reads.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use secrets::SecretId;
use serde::Deserialize;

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

/// Why the hosts can't be used.
pub(crate) fn check(hosts: &[SshHost]) -> Result<(), String> {
    if hosts.is_empty() {
        return Err("ssh: hosts is empty, so the key would be of no use".into());
    }
    for (i, host) in hosts.iter().enumerate() {
        if hosts[..i].iter().any(|other| other.name == host.name) {
            return Err(format!("ssh: {} is listed twice", host.name));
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

    #[test]
    fn each_host_once_and_at_least_one() {
        let hosts =
            |all: &[&str]| -> Vec<SshHost> { all.iter().map(|h| h.parse().unwrap()).collect() };
        assert!(check(&hosts(&["a@x", "a@y"])).is_ok());
        assert_eq!(
            check(&hosts(&["a@x", "b@x"])).unwrap_err(),
            "ssh: x is listed twice"
        );
        assert!(check(&[]).is_err());
    }
}
