//! Secrets that Ludwig uses for a session, and the session never reads. The daemon fetches
//! one when it starts the session and hands it to what uses it, such as an ssh agent. It is
//! only ever in memory: never in a file, a fact, a log, an error or the page.
//!
//! Ludwig wipes the copies it makes, from bws's output to the input of ssh-add, when they
//! are dropped. That is best effort: bws and ssh-add hold it in memory of their own, and
//! the kernel in the pipes between them and Ludwig, which Ludwig can't wipe.

mod bws;
mod json;

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use bus::RepoName;
use program::Missing;
use serde::Deserialize;
use zeroize::Zeroizing;

pub use bws::Bws;

/// A secret's id in Secrets Manager. It says nothing of the secret, but it isn't shown
/// either.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct SecretId(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a secret's id is letters, digits and dashes, as Secrets Manager shows it")]
pub struct BadSecretId;

impl TryFrom<String> for SecretId {
    type Error = BadSecretId;

    fn try_from(id: String) -> Result<Self, BadSecretId> {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
        match (1..=100).contains(&id.len()) && id.chars().all(plain) {
            true => Ok(Self(id)),
            false => Err(BadSecretId),
        }
    }
}

impl FromStr for SecretId {
    type Err = BadSecretId;

    fn from_str(id: &str) -> Result<Self, BadSecretId> {
        id.to_owned().try_into()
    }
}

impl SecretId {
    fn as_str(&self) -> &str {
        &self.0
    }
}

/// A project's id in Secrets Manager: all its secrets go to one command. It isn't shown.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(try_from = "String")]
pub struct ProjectId(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a project's id is letters, digits and dashes, as Secrets Manager shows it")]
pub struct BadProjectId;

impl TryFrom<String> for ProjectId {
    type Error = BadProjectId;

    fn try_from(id: String) -> Result<Self, BadProjectId> {
        let id = SecretId::try_from(id).map_err(|_| BadProjectId)?;
        Ok(Self(id.0))
    }
}

impl FromStr for ProjectId {
    type Err = BadProjectId;

    fn from_str(id: &str) -> Result<Self, BadProjectId> {
        id.to_owned().try_into()
    }
}

impl ProjectId {
    fn as_str(&self) -> &str {
        &self.0
    }
}

/// A secret, wiped from memory when it is dropped. It can't be printed.
pub struct Secret(Zeroizing<Vec<u8>>);

impl Secret {
    pub fn new(bytes: Zeroizing<Vec<u8>>) -> Self {
        Self(bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

/// Where the secrets come from. Each repo has secrets of its own, and no other's.
pub trait Secrets: Send + Sync {
    fn fetch(&self, repo: &RepoName, id: &SecretId) -> Result<Secret, SecretError>;

    /// Every secret of the project, each with its key, as Secrets Manager names it.
    fn project(&self, repo: &RepoName, id: &ProjectId) -> Result<Vec<Keyed>, SecretError>;
}

/// A secret and its key: the name that `bws run` gives its variable.
#[derive(Debug)]
pub struct Keyed {
    pub key: String,
    pub secret: Secret,
}

/// What went wrong. None of it contains a secret or its id.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("the token of {repo} for Secrets Manager {why}")]
    Token { repo: RepoName, why: String },
    #[error(transparent)]
    Missing(#[from] Missing),
    #[error("Secrets Manager did not give the secret of {repo}: {why}")]
    Fetch { repo: RepoName, why: String },
}

type Bytes = Zeroizing<Vec<u8>>;

/// Secrets in memory, for tests.
#[derive(Default)]
pub struct MemorySecrets {
    secrets: HashMap<(RepoName, SecretId), Zeroizing<Vec<u8>>>,
    projects: HashMap<(RepoName, ProjectId), Vec<(String, Bytes)>>,
}

impl MemorySecrets {
    pub fn with(mut self, repo: &RepoName, id: &SecretId, secret: &[u8]) -> Self {
        let key = (repo.clone(), id.clone());
        self.secrets.insert(key, Zeroizing::new(secret.to_vec()));
        self
    }

    /// A project of the repo's, with these keys and secrets.
    pub fn with_project(
        mut self,
        repo: &RepoName,
        id: &ProjectId,
        keyed: &[(&str, &[u8])],
    ) -> Self {
        let keyed = keyed
            .iter()
            .map(|(key, secret)| ((*key).to_owned(), Zeroizing::new(secret.to_vec())));
        self.projects
            .insert((repo.clone(), id.clone()), keyed.collect());
        self
    }
}

impl Secrets for MemorySecrets {
    fn project(&self, repo: &RepoName, id: &ProjectId) -> Result<Vec<Keyed>, SecretError> {
        match self.projects.get(&(repo.clone(), id.clone())) {
            Some(keyed) => Ok(keyed
                .iter()
                .map(|(key, secret)| Keyed {
                    key: key.clone(),
                    secret: Secret::new(secret.clone()),
                })
                .collect()),
            None => Err(SecretError::Fetch {
                repo: repo.clone(),
                why: "it has no such project".into(),
            }),
        }
    }

    fn fetch(&self, repo: &RepoName, id: &SecretId) -> Result<Secret, SecretError> {
        match self.secrets.get(&(repo.clone(), id.clone())) {
            Some(secret) => Ok(Secret::new(secret.clone())),
            None => Err(SecretError::Fetch {
                repo: repo.clone(),
                why: "it has no such secret".into(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_what_secrets_manager_shows() {
        let id = "be8e0ad8-d545-4017-a55a-b02f014d4158";
        assert_eq!(id.parse::<SecretId>().unwrap().as_str(), id);
        for bad in ["", "a b", "--x\n", "a/b", &"a".repeat(101)] {
            assert_eq!(bad.parse::<SecretId>(), Err(BadSecretId), "{bad:?}");
        }
    }

    #[test]
    fn a_secret_is_never_printed() {
        let secret = Secret::new(Zeroizing::new(b"PRIVATE KEY".to_vec()));
        assert_eq!(format!("{secret:?}"), "Secret(hidden)");
        assert_eq!(secret.bytes(), b"PRIVATE KEY");
    }

    #[test]
    fn a_repo_gets_only_its_own_secrets() {
        let [mdma, utsikt] = ["mdma", "utsikt"].map(|n| n.parse::<RepoName>().unwrap());
        let id: SecretId = "key-1".parse().unwrap();
        let secrets = MemorySecrets::default().with(&mdma, &id, b"key");
        assert_eq!(secrets.fetch(&mdma, &id).unwrap().bytes(), b"key");
        let error = secrets.fetch(&utsikt, &id).unwrap_err().to_string();
        assert_eq!(
            error,
            "Secrets Manager did not give the secret of utsikt: it has no such secret"
        );
        assert!(!error.contains("key-1"));
    }

    #[test]
    fn a_repo_gets_only_its_own_projects() {
        let [presemble, mdma] = ["presemble", "mdma"].map(|n| n.parse::<RepoName>().unwrap());
        let id: ProjectId = "a1b2-c3".parse().unwrap();
        let secrets =
            MemorySecrets::default().with_project(&presemble, &id, &[("OS_PASSWORD", b"pw")]);
        let keyed = secrets.project(&presemble, &id).unwrap();
        assert_eq!(keyed.len(), 1);
        assert_eq!(
            (&*keyed[0].key, keyed[0].secret.bytes()),
            ("OS_PASSWORD", &b"pw"[..])
        );
        let error = secrets.project(&mdma, &id).unwrap_err().to_string();
        assert_eq!(
            error,
            "Secrets Manager did not give the secret of mdma: it has no such project"
        );
        assert!("a b".parse::<ProjectId>().is_err());
    }
}
