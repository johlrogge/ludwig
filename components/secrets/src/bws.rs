//! Bitwarden Secrets Manager, through its command line `bws`. Each repo has a machine
//! account of its own, whose token the operator puts in a file that only the daemon reads.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bus::RepoName;
use program::{CallError, Program, call_with};
use rustix::fs::OFlags;
use rustix::io::Errno;
use zeroize::Zeroizing;

use crate::{Keyed, ProjectId, Secret, SecretError, SecretId, Secrets, json};

/// How long Secrets Manager may take to answer.
const LIMIT: Duration = Duration::from_secs(30);

/// So that bws keeps nothing on disk.
/// bws refuses a profile that names no server (`Profile has no server_base`), so it names the
/// US one, where Bitwarden's accounts are unless made in its EU region.
const CONFIG: &str =
    "[profiles.default]\nserver_base = \"https://vault.bitwarden.com\"\nstate_opt_out = \"true\"\n";

pub struct Bws {
    program: Program,
    tokens: PathBuf,
    config: PathBuf,
}

impl Bws {
    /// `tokens` has a file for each repo, named as the repo is. `config` is a directory for
    /// bws's settings, which Ludwig makes for the operator alone.
    pub fn new(program: Program, tokens: PathBuf, config: PathBuf) -> Self {
        Self {
            program,
            tokens,
            config,
        }
    }

    /// With the `bws` on the daemon's `PATH`.
    pub fn find(path: &std::ffi::OsStr, tokens: PathBuf, config: PathBuf) -> Self {
        Self::new(Program::find("bws", path), tokens, config)
    }

    fn configure(&self) -> io::Result<PathBuf> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.config)?;
        fs::set_permissions(&self.config, Permissions::from_mode(0o700))?;
        let file = self.config.join("config");
        fs::write(&file, CONFIG)?;
        Ok(file)
    }
}

impl Bws {
    /// What bws prints for `args`, with the repo's token, which goes in its environment and
    /// never in an argument.
    fn bws(&self, repo: &RepoName, args: &[&str]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        let program = self.program.path()?;
        let no_token = |why| SecretError::Token {
            repo: repo.clone(),
            why,
        };
        let name = repo.to_string();
        if name == "." || name == ".." {
            return Err(no_token("can't be a file of that name".into()));
        }
        let token = token(&self.tokens.join(name)).map_err(no_token)?;
        let failed = |why| SecretError::Fetch {
            repo: repo.clone(),
            why,
        };
        let config = self
            .configure()
            .map_err(|e| failed(format!("cannot write its settings: {e}")))?;
        let mut bws = Command::new(program);
        bws.args(args).args(["--output", "json", "--color", "no"]);
        // Through the environment, which no other user can see, and never the arguments.
        bws.env("BWS_ACCESS_TOKEN", token.as_str());
        bws.env("BWS_CONFIG_FILE", config)
            .env("RUST_BACKTRACE", "0");
        bws.env_remove("BWS_PROFILE").env_remove("BWS_SERVER_URL");
        let output = call_with(&mut bws, &[], LIMIT).map_err(|e| failed(said(e)));
        drop(token);
        output
    }
}

impl Secrets for Bws {
    fn fetch(&self, repo: &RepoName, id: &SecretId) -> Result<Secret, SecretError> {
        let output = self.bws(repo, &["secret", "get", id.as_str()])?;
        let value = json::field(&output, "value");
        let value = value.ok_or_else(|| SecretError::Fetch {
            repo: repo.clone(),
            why: "bws printed something else than a secret".into(),
        })?;
        Ok(Secret::new(value))
    }

    fn project(&self, repo: &RepoName, id: &ProjectId) -> Result<Vec<Keyed>, SecretError> {
        let output = self.bws(repo, &["secret", "list", id.as_str()])?;
        let failed = |why: &str| SecretError::Fetch {
            repo: repo.clone(),
            why: why.to_owned(),
        };
        let pairs = json::pairs(&output, "key", "value");
        let pairs = pairs.ok_or_else(|| failed("bws printed something else than secrets"))?;
        let keyed = pairs.into_iter().map(|(key, value)| {
            let key = String::from_utf8(key.to_vec());
            let key = key.map_err(|_| failed("a key of the project isn't UTF-8"))?;
            Ok(Keyed {
                key,
                secret: Secret::new(value),
            })
        });
        keyed.collect()
    }
}

/// Never what bws said, which could hold anything: the id, the token, or a part of the
/// secret.
fn said(error: CallError) -> String {
    match error {
        CallError::Failed { status, .. } => format!("bws failed, with {status}"),
        // Ludwig's own words.
        error @ (CallError::NotRun { .. }
        | CallError::TimedOut { .. }
        | CallError::TooLong { .. }) => error.to_string(),
    }
}

/// The token in the file, which must be the operator's own and for nobody else's eyes.
fn token(file: &Path) -> Result<Zeroizing<String>, String> {
    let shown = file.display();
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let mut options = OpenOptions::new();
    options.read(true).custom_flags(flags.bits() as i32);
    let opened = options.open(file).map_err(|e| match e {
        e if e.kind() == io::ErrorKind::NotFound => format!("is missing: put it in {shown}"),
        e if e.raw_os_error() == Some(Errno::LOOP.raw_os_error()) => {
            format!("is not taken from {shown}: it is a symbolic link")
        }
        e => format!("cannot be read from {shown}: {e}"),
    })?;
    let found = opened.metadata().map_err(|e| format!("in {shown}: {e}"))?;
    if !found.is_file() {
        return Err(format!("is not taken from {shown}: it is no plain file"));
    }
    if found.uid() != rustix::process::getuid().as_raw() {
        return Err(format!("is not taken from {shown}: it isn't yours"));
    }
    if found.mode() & 0o077 != 0 {
        return Err(format!(
            "is not taken from {shown}: others may read it, so make it mode 600"
        ));
    }
    let text = read(opened, found.len()).map_err(|e| format!("in {shown}: {e}"))?;
    match text.trim() {
        "" => Err(format!("is not in {shown}: it is empty")),
        token => Ok(Zeroizing::new(token.to_owned())),
    }
}

/// Into room made beforehand, so that no copy is left behind where it grew.
fn read(mut file: File, size: u64) -> io::Result<Zeroizing<String>> {
    let room = usize::try_from(size)
        .unwrap_or(0)
        .saturating_add(1)
        .min(1 << 16);
    let mut text = Zeroizing::new(String::with_capacity(room));
    file.read_to_string(&mut text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const ID: &str = "be8e0ad8-d545-4017-a55a-b02f014d4158";

    /// A bws that gives a key for the right token, and says what it got otherwise.
    const STUB: &str = r#"#!/bin/sh
case "$*" in *"$BWS_ACCESS_TOKEN"*) echo "token in the arguments" >&2; exit 9;; esac
grep -q 'state_opt_out = "true"' "$BWS_CONFIG_FILE" || { echo "state" >&2; exit 9; }
grep -q '^server_base = "https://' "$BWS_CONFIG_FILE" || { echo "server" >&2; exit 9; }
if [ "$BWS_ACCESS_TOKEN" != "0.token:key" ]; then
  printf 'Error: \n   0: Secret %s not found for %s\n\nLocation:\n' "$3" "$BWS_ACCESS_TOKEN" >&2
  exit 1
fi
case "$1 $2" in
  "secret list") printf '[{"key":"OS_PASSWORD","value":"pw\\n1","projectId":"%s"},{"key":"OS_USERNAME","value":"n"}]' "$3";;
  *) printf '{"object":"secret","id":"%s","key":"mdma_pi","value":"-----BEGIN KEY-----\\nAB\\n"}' "$3";;
esac
"#;

    struct Place {
        _root: tempfile::TempDir,
        bws: Bws,
        tokens: PathBuf,
    }

    fn place() -> Place {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        let tokens = root.path().join("tokens");
        for dir in [&bin, &tokens] {
            fs::create_dir(dir).unwrap();
        }
        fs::write(bin.join("bws"), STUB).unwrap();
        fs::set_permissions(bin.join("bws"), Permissions::from_mode(0o700)).unwrap();
        let program = Program::find("bws", bin.as_os_str());
        let bws = Bws::new(program, tokens.clone(), root.path().join("run/bws"));
        Place {
            _root: root,
            bws,
            tokens,
        }
    }

    fn put(file: &Path, text: &str, mode: u32) {
        fs::write(file, text).unwrap();
        fs::set_permissions(file, Permissions::from_mode(mode)).unwrap();
    }

    fn fetch(place: &Place) -> Result<Secret, SecretError> {
        place
            .bws
            .fetch(&"mdma".parse().unwrap(), &ID.parse().unwrap())
    }

    #[test]
    fn the_secret_comes_with_the_repos_own_token() {
        let place = place();
        put(&place.tokens.join("mdma"), "0.token:key\n", 0o600);
        let secret = fetch(&place).unwrap();
        assert_eq!(secret.bytes(), b"-----BEGIN KEY-----\nAB\n");
        let config = place.bws.config.join("config");
        assert_eq!(fs::read_to_string(config).unwrap(), CONFIG);
        let mode = fs::metadata(&place.bws.config).unwrap().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_project_comes_whole_with_the_repos_own_token() {
        let place = place();
        put(&place.tokens.join("mdma"), "0.token:key\n", 0o600);
        let project = place
            .bws
            .project(&"mdma".parse().unwrap(), &ID.parse().unwrap())
            .unwrap();
        let shown: Vec<(&str, &[u8])> = project
            .iter()
            .map(|keyed| (&*keyed.key, keyed.secret.bytes()))
            .collect();
        assert_eq!(
            shown,
            [("OS_PASSWORD", &b"pw\n1"[..]), ("OS_USERNAME", b"n")]
        );
        put(&place.tokens.join("mdma"), "0.other:key", 0o600);
        let error = place
            .bws
            .project(&"mdma".parse().unwrap(), &ID.parse().unwrap())
            .unwrap_err()
            .to_string();
        assert!(
            error.ends_with("bws failed, with exit status: 1"),
            "{error}"
        );
    }

    #[test]
    fn what_bws_says_is_never_told_only_how_it_ended() {
        let place = place();
        put(&place.tokens.join("mdma"), "0.other:key", 0o400);
        let error = fetch(&place).unwrap_err().to_string();
        let expected = "Secrets Manager did not give the secret of mdma: \
                        bws failed, with exit status: 1";
        assert_eq!(error, expected);
    }

    #[test]
    fn output_that_isnt_a_secret_is_refused() {
        let place = place();
        put(&place.tokens.join("mdma"), "0.token:key", 0o600);
        let printed = place.bws.program.path().unwrap().to_owned();
        fs::write(&printed, "#!/bin/sh\necho '{\"value\":1}'\n").unwrap();
        let error = fetch(&place).unwrap_err().to_string();
        let expected = "Secrets Manager did not give the secret of mdma: \
                        bws printed something else than a secret";
        assert_eq!(error, expected);
    }

    #[test]
    fn a_token_that_others_could_have_written_or_read_is_refused() {
        let place = place();
        let file = place.tokens.join("mdma");
        let refused = |why: &str| {
            let error = fetch(&place).unwrap_err().to_string();
            assert!(
                error.starts_with("the token of mdma for Secrets Manager "),
                "{error}"
            );
            assert!(error.ends_with(why), "{error}");
        };
        refused(&format!("is missing: put it in {}", file.display()));
        put(&file, "0.token:key", 0o640);
        refused("others may read it, so make it mode 600");
        fs::remove_file(&file).unwrap();
        let elsewhere = place.tokens.join("elsewhere");
        put(&elsewhere, "0.token:key", 0o600);
        symlink(&elsewhere, &file).unwrap();
        refused("it is a symbolic link");
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        refused("it is no plain file");
        fs::remove_dir(&file).unwrap();
        put(&file, " \n", 0o600);
        refused("it is empty");
    }

    #[test]
    fn a_missing_bws_is_named() {
        let root = tempfile::tempdir().unwrap();
        let program = Program::find("bws", root.path().as_os_str());
        let bws = Bws::new(program, root.path().into(), root.path().into());
        let error = bws.fetch(&"mdma".parse().unwrap(), &ID.parse().unwrap());
        let error = error.unwrap_err().to_string();
        assert_eq!(error, "bws is not on the PATH of the ludwig daemon");
    }
}
