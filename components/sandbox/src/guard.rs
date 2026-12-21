//! The guard in front of the Nix daemon. The operator is a trusted Nix user, which amounts
//! to root, so a session reaches the daemon only through one that trusts nobody.

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use crate::place::{private_dir, unless_missing};

/// Answers one connection. socat splits a command by rules of its own, so this is a file
/// that needs no arguments. It gets no environment, and with that nothing of the
/// operator's Nix settings.
const ANSWER: &str = "\
#!/bin/sh
export HOME=/var/empty NIX_REMOTE=daemon
exec ./nix --extra-experimental-features \
'nix-command daemon-trust-override mounted-ssh-store' \
daemon --stdio --process-ops --force-untrusted 2>>log
";

/// Runs the guard beside a command, and ends it with the command. `$0` is the guard's
/// directory and `$1` is socat. The guard stays in the directory, so that no path has to
/// be written in socat's own syntax.
pub const GUARDED: &str = r#"socat=$1
shift
cd "$0" || exit 1
rm -f door/socket
env -i "$socat" UNIX-LISTEN:door/socket,fork,mode=600 EXEC:./answer </dev/null >>log 2>&1 &
guard=$!
trap 'kill "$guard" 2>/dev/null' EXIT
until [ -S door/socket ]; do
  if ! kill -0 "$guard" 2>/dev/null; then
    echo "the guard in front of the Nix daemon did not start:" >&2
    cat log >&2
    exit 1
  fi
  sleep 0.02
done
"$@"
exit $?
"#;

/// The place of the socket that a session gets in place of the Nix daemon's.
pub fn door(guard: &Path) -> PathBuf {
    guard.join("door")
}

/// What [`GUARDED`] needs in the guard's directory.
pub fn prepare(guard: &Path, nix: &Path) -> io::Result<()> {
    private_dir(guard)?;
    private_dir(&door(guard))?;
    for old in ["nix", "log"] {
        unless_missing(fs::remove_file(guard.join(old)))?;
    }
    symlink(nix, guard.join("nix"))?;
    let answer = guard.join("answer");
    fs::write(&answer, ANSWER)?;
    fs::set_permissions(answer, Permissions::from_mode(0o700))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Output};

    /// With this script in the place of socat, and a command that says it ran.
    fn guarded(guard: &Path, socat: &str) -> Output {
        let program = guard.join("socat");
        fs::write(&program, format!("#!/bin/sh\n{socat}\n")).unwrap();
        fs::set_permissions(&program, Permissions::from_mode(0o700)).unwrap();
        let mut run = Command::new("/bin/sh");
        run.args(["-c", GUARDED]).arg(guard).arg(program);
        run.args(["/bin/sh", "-c", "echo ran; exit 7"]);
        run.output().unwrap()
    }

    #[test]
    fn a_command_never_runs_without_its_guard() {
        let root = tempfile::tempdir().unwrap();
        let guard = root.path().join("my\\x20repo, a:b");
        prepare(&guard, Path::new("/usr/bin/nix")).unwrap();
        // A socket from an earlier run is not a guard.
        let old = std::os::unix::net::UnixListener::bind(door(&guard).join("socket"));
        drop(old.unwrap());
        let output = guarded(&guard, "echo no such luck >&2; exit 1");
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let why = String::from_utf8(output.stderr).unwrap();
        assert!(why.contains("did not start") && why.contains("no such luck"));
    }

    #[test]
    fn preparing_again_forgets_the_run_before() {
        let root = tempfile::tempdir().unwrap();
        let guard = root.path().join("guards/utsikt");
        for nix in ["/usr/bin/nix", "/nix/store/x/bin/nix"] {
            prepare(&guard, Path::new(nix)).unwrap();
            assert_eq!(fs::read_link(guard.join("nix")).unwrap(), Path::new(nix));
            assert!(!guard.join("log").exists());
            fs::write(guard.join("log"), "old").unwrap();
        }
        let mode = fs::metadata(&guard).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
