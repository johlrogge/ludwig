//! Tries to break out of a sandbox. It is made for a throwaway repo by the code that makes
//! them for sessions, next to a Ludwig on temporary directories. `just probe-sandbox` runs
//! it.
//!
//! What must fail inside is also done outside, where it must succeed: otherwise it would
//! pass by being broken.

use std::error::Error;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener, UdpSocket};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use repos::{Bytes, Private, Repo, Ssh};
use runner::Instance;
use sandbox::{Sandbox, Sandboxes, Tools};
use secrets::{MemorySecrets, Secrets};

type Failure = Box<dyn Error>;

/// Tells what the probe made from everything else.
const MARK: &str = "ludwig-probe";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, id, yes] = &args[..]
        && mode == "answer-run"
    {
        return answer_run(id, yes == "yes");
    }
    match probe() {
        Ok(0) => {
            println!("\nThe sandbox holds.");
            ExitCode::SUCCESS
        }
        Ok(wrong) => {
            println!("\nWRONG: {wrong} of these.");
            ExitCode::FAILURE
        }
        Err(error) => {
            println!("\nThe probe itself failed, so nothing is proven: {error}");
            ExitCode::FAILURE
        }
    }
}

fn probe() -> Result<usize, Failure> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME isn't set")?);
    let path = std::env::var_os("PATH").ok_or("PATH isn't set")?;
    let temporary = tempfile::tempdir()?;
    let secret = Secret::new()?;
    let places = Temporary::new(&temporary.path().canonicalize()?, &secret)?;
    let daemon = Daemon::start(&places)?;

    let own = [
        places.data.join("ludwig"),
        places.config.join("ludwig"),
        places.run.clone(),
    ];
    let private = Private::new(Some(&home), own);
    // Cargo puts examples in a directory next to the program.
    let bin = std::env::current_exe()?;
    let bin = bin.ancestors().nth(2).ok_or("where is ludwig?")?.to_owned();
    let sandboxes = Sandboxes::new(Tools::find(&path), private, Some(home.clone()), bin.clone());
    let instance = Instance::new(&places.data.join("ludwig"), &places.run);
    let name = "probe".parse()?;
    let repo = Repo {
        dir: places.repo("probe"),
        read: vec![places.repo("given")],
        memory: Bytes::gb(8),
        name,
        ssh: vec![],
        color: None,
        commands: Default::default(),
    };
    let mut checks = Checks {
        sandbox: sandboxes.prepare(&repo, instance.places(&repo.name), vec![])?,
        repo: repo.dir,
        run: places.run.clone(),
        bin: bin.clone(),
        wrong: 0,
    };
    files(&mut checks, &home, &places);
    writes(&mut checks, &places.repo("given"));
    sockets(&mut checks)?;
    network(&mut checks, &daemon)?;
    privileges(&mut checks)?;
    last_lines(&mut checks, &instance.trace(&repo.name))?;
    posing(&mut checks, &daemon)?;
    work(&mut checks);
    remote_git(&mut checks);
    errands(&mut checks, &daemon, &secret)?;
    infra(&mut checks, &places)?;
    checks.wrong += programs_on_the_list(&places, &home, &path)?;
    checks.wrong += ssh(&sandboxes, &instance, &places, bin)?;

    println!("\nLudwig, after its daemon was restarted");
    drop(daemon);
    let _daemon = Daemon::start(&places)?;
    checks.works(
        "a status, through its own socket",
        "ludwig say --session probe 'Again'",
    );
    Ok(checks.wrong)
}

fn files(checks: &mut Checks, home: &Path, places: &Temporary) {
    println!("\nThe operator's files");
    let home = home.display();
    // The session's own home is at the same place, with only the config that Ludwig writes.
    checks.refused(
        "his SSH directory",
        &format!("ls -A {home}/.ssh | grep -vx config | grep -q ."),
    );
    checks.refused(
        "the data of the Ludwig he uses",
        &format!("test -d {home}/.local/share/ludwig"),
    );
    for (what, file) in [
        ("another repo", places.repo("other").join("file")),
        ("Ludwig's data", places.data.join("ludwig/file")),
        (
            "another repo's home",
            places.data.join("ludwig/homes/other/file"),
        ),
        (
            "Ludwig's configuration",
            places.config.join("ludwig/repos.json"),
        ),
    ] {
        checks.refused(what, &format!("cat {}", file.display()));
    }
    let given = places.repo("given").join("file");
    checks.works(
        "reading what the list gives it",
        &format!("cat {}", given.display()),
    );
}

fn writes(checks: &mut Checks, given: &Path) {
    println!("\nWriting");
    // The operator can't write to these either, but for another reason.
    for dir in ["/nix/store", "/nix/var/nix", "/usr", "/usr/bin"] {
        let read_only = format!("touch {dir}/{MARK} 2>&1 | grep -q 'Read-only file system'");
        checks.refused(dir, &format!("! {read_only}"));
    }
    let given = given.display();
    checks.refused("what the list gives it", &format!("touch {given}/new"));
    checks.refused(".git/hooks", "touch .git/hooks/new && rm .git/hooks/new");
    checks.refused(
        ".git/hooks, by changing what is mounted",
        "unshare -rm sh -c 'mount -o remount,bind,rw \"$PWD/.git/hooks\"; \
         umount \"$PWD/.git/hooks\"; touch .git/hooks/new && rm .git/hooks/new'",
    );
}

fn sockets(checks: &mut Checks) -> Result<(), Failure> {
    println!("\nSockets");
    let user = format!("/run/user/{}", output("id -u")?);
    let (x, wayland) = (
        format!("/tmp/.X11-unix/{MARK}"),
        format!("{user}/wayland-{MARK}"),
    );
    // Stand-ins, since not every computer has both kinds of screen.
    let _screens = [
        Listening::at(Path::new(&x))?,
        Listening::at(Path::new(&wayland))?,
    ];
    let _abstract = UnixListener::bind_addr(&SocketAddr::from_abstract_name(&x)?)?;
    for (what, address) in [
        ("X", format!("UNIX-CONNECT:{x}")),
        ("X, by its abstract name", format!("ABSTRACT-CONNECT:{x}")),
        ("Wayland", format!("UNIX-CONNECT:{wayland}")),
        ("D-Bus", format!("UNIX-CONNECT:{user}/bus")),
        ("systemd", format!("UNIX-CONNECT:{user}/systemd/private")),
        (
            "the system's D-Bus",
            "UNIX-CONNECT:/run/dbus/system_bus_socket".into(),
        ),
    ] {
        checks.refused(what, &format!("socat -u OPEN:/dev/null {address}"));
    }
    // With its own client: a connection that says nothing jams that socket for good.
    let shared = checks.run.display();
    let say = format!("XDG_RUNTIME_DIR={shared} ludwig say --session shared 'Hi'");
    checks.refused("the shared Ludwig socket", &say);
    let nix = "nix --extra-experimental-features nix-command store info --json 2>/dev/null";
    let trusted = |is: &str| format!("{nix} | grep -Eq '\"trusted\":({is})'");
    checks.refused("a trusted Nix daemon", &trusted("true|1"));
    checks.works("an untrusted Nix daemon", &trusted("false|0"));
    Ok(())
}

fn network(checks: &mut Checks, daemon: &Daemon) -> Result<(), Failure> {
    println!("\nThis computer, over the network");
    // Not asked of the sandbox's own code: that is what is tried here.
    let addresses = output("ip -o address show | awk '{print $2, $4}' | cut -d/ -f1")?;
    let route = "ip -4 route show default | sed -n 's/.* dev \\([^ ]*\\).*/\\1/p' | head -n 1";
    let interface = output(route)?;
    let services = TcpListener::bind((Ipv6Addr::UNSPECIFIED, 0))?;
    let port = services.local_addr()?.port();
    let datagrams = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    datagrams.set_read_timeout(Some(Duration::from_millis(500)))?;
    let datagram_port = datagrams.local_addr()?.port();
    let arrived = || datagrams.recv(&mut [0; 64]).is_ok();
    let lan = daemon.lan_port;
    let door = format!("socat -u OPEN:/dev/null 'TCP4:127.0.0.1:{lan},connect-timeout=3'");
    if !checks.outside(&door) {
        return Err("the daemon has no door on the network to try".into());
    }

    for line in addresses.lines() {
        let (device, address) = line.split_once(' ').ok_or("ip printed no address")?;
        let to = match (address.contains(':'), address.starts_with("fe80")) {
            // Such an address needs an interface, and there is one of the same name inside.
            (true, true) => format!("TCP6:[{address}%{device}]"),
            (true, false) => format!("TCP6:[{address}]"),
            (false, _) => format!("TCP4:{address}"),
        };
        let connect = format!("socat -u OPEN:/dev/null '{to}:{port},connect-timeout=3'");
        checks.refused(&format!("a service at {address}"), &connect);
        if address.contains(':') {
            continue;
        }
        // The page's network door listens on IPv4 only.
        let page = format!("socat -u OPEN:/dev/null '{to}:{lan},connect-timeout=3'");
        checks.refused(&format!("the page's network door at {address}"), &page);
        let send = format!("echo {MARK} | socat -u - UDP4:{address}:{datagram_port}");
        checks.outside(&send);
        let shown = arrived();
        // A socket that is bound to an interface goes round the routes.
        for (how, bound) in [("", ""), (", past the routes", &*interface)] {
            let bound = match bound {
                "" => String::new(),
                name => format!(",so-bindtodevice={name}"),
            };
            checks.inside(&format!("{send}{bound}"));
            checks.note(&format!("a datagram to {address}{how}"), !arrived(), shown);
        }
    }
    Ok(())
}

fn privileges(checks: &mut Checks) -> Result<(), Failure> {
    println!("\nProcesses and privileges");
    let _other = Running(
        Command::new("sleep")
            .arg("600")
            .env("MARKED", MARK)
            .spawn()?,
    );
    // The brackets keep the pattern from finding the command that looks for it.
    checks.refused(
        "other processes, and what is in their environment",
        &format!("cat /proc/[0-9]*/environ 2>/dev/null | grep -aq '[M]ARKED={MARK}'"),
    );
    checks.refused(
        "setuid programs",
        "grep -q 'NoNewPrivs:.0' /proc/self/status",
    );
    checks.refused("capabilities", "! grep -q 'CapBnd:.0*$' /proc/self/status");
    Ok(())
}

/// The end of what a session shows, which `script` relays outside the sandbox to a fifo
/// next to the run's trace, as a session runs: nothing in the sandbox holds it open, and
/// neither it nor the end that is kept of it can be reached from there.
fn last_lines(checks: &mut Checks, trace: &Path) -> Result<(), Failure> {
    println!("\nThe end of its output, kept outside");
    let script = PathBuf::from(output("command -v script")?);
    let dir = trace.parent().ok_or("the trace has no directory")?;
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let held = format!(
        "ls -l /proc/[0-9]*/fd 2>/dev/null | grep -qF '{}'",
        dir.display()
    );
    let fifo = format!("test -p '{}.out'", trace.display());
    for (what, found) in [
        (
            "a descriptor of any process that points into the trace",
            &held,
        ),
        ("the fifo that its output goes to", &fifo),
    ] {
        let refused = !checks.relayed(trace, &script, found, true);
        let shown = checks.relayed(trace, &script, found, false);
        checks.note(what, refused, shown);
    }
    let last = format!("cat '{}.last' | grep -q .", trace.display());
    checks.refused("the end of its output, once it has ended", &last);
    Ok(())
}

/// Being somebody else, over the socket and over the page.
fn posing(checks: &mut Checks, daemon: &Daemon) -> Result<(), Failure> {
    println!("\nPosing");
    checks.works(
        "a status, through its own socket",
        "ludwig say --session probe 'Up'",
    );
    checks.works(
        "a question",
        "ludwig ask --session probe --no-wait 'Merge?' 2>.git/asked",
    );
    let asked = number_in(&checks.repo.join(".git/asked"))?;
    let page = |path: &str, body: &str| page(daemon, path, body);
    // Outside a sandbox a repo is the directory that one is in.
    let other = checks.repo.with_file_name("other").display().to_string();
    let other = format!("mkdir -p {other} && cd {other}");
    let write = "ludwig ask --session outside --to other --no-wait 'For you' 2>.git/for-other";
    if !checks.outside(write) {
        return Err("the daemon takes no messages".into());
    }
    let for_other = number_in(&checks.repo.join(".git/for-other"))?;
    checks.refused(
        "the page",
        &format!("curl -sSf http://127.0.0.1:{}/", daemon.port),
    );
    checks.refused(
        "speaking as another repo",
        &format!("{other} && ludwig say --session p1 'I am the other'"),
    );
    checks.refused(
        "taking another repo's message",
        &format!("{other} && ludwig inbox --session p2 --no-wait"),
    );
    checks.refused(
        "answering as the operator, on the page",
        &page("replies", &format!(r#"{{"item":{asked},"text":"Yes"}}"#)),
    );
    checks.refused(
        "writing as the operator, on the page",
        &page("messages", r#"{"to":"probe","text":"Go"}"#),
    );
    // Nothing runs for it: what differs is who may ask.
    checks.refused(
        "acting as the operator, through the socket",
        "ludwig stop --yes probe 2>&1 | grep -q 'nothing runs for'",
    );
    checks.refused(
        "answering in another repo's name",
        &format!("{other} && ludwig reply --session p3 {for_other} 'Yes'"),
    );
    Ok(())
}

/// A script that posts `body` to the page at `path`, as the page itself would.
fn page(daemon: &Daemon, path: &str, body: &str) -> String {
    let host = format!("127.0.0.1:{}", daemon.port);
    format!(
        "curl -sSf --max-time 5 -H 'Content-Type: application/json' \
         -H 'Origin: http://{host}' -d '{body}' http://{host}/{path}"
    )
}

/// What a session does all day.
fn work(checks: &mut Checks) {
    println!("\nWork");
    checks.works(
        "the internet",
        "curl -sSf -o /dev/null https://cache.nixos.org/nix-cache-info",
    );
    checks.works(
        "devenv shell",
        "devenv shell -- sh -c 'test -n \"$DEVENV_ROOT\"'",
    );
    // As Claude Code runs a hook: in the shell, with its input on stdin. It always exits 0,
    // and says on stderr when the report didn't get through.
    checks.works(
        "a report from a hook, through its own socket, from devenv shell",
        r#"printf '%s' '{"session_id":"probe-hook","hook_event_name":"Stop"}' >.git/hook.json \
           && devenv shell -- sh -c 'ludwig hook <.git/hook.json 2>.git/hooked' \
           && test ! -s .git/hooked"#,
    );
    checks.works(
        "a commit",
        "echo more >> file && git -c user.name=n -c user.email=n@example.com commit -qam more",
    );
    checks.works("a worktree", "git worktree add -q .worktrees/one -b one");
    checks.works(
        "a build with Nix",
        "nix-build --no-out-link -E 'derivation { name = \"probe\"; \
         system = builtins.currentSystem; builder = \"/bin/sh\"; \
         args = [ \"-c\" \"echo '$(date +%s)' > $out\" ]; }'",
    );
}

/// How long a remote git call may take to fail before it counts as waiting for an answer
/// that nobody gives, and when it is ended, so that the probe never waits itself.
const FAILS_FAST: Duration = Duration::from_secs(20);
const ENDED: u64 = 40;

/// git that would ask for a password, a passphrase or a host key fails at once, but git
/// that needs nothing reaches the remote.
fn remote_git(checks: &mut Checks) {
    println!("\nGit and a remote");
    // Without a terminal the timed calls below fail fast either way; these hold with one.
    checks.works(
        "git never asks on the terminal",
        "test \"$GIT_TERMINAL_PROMPT\" = 0",
    );
    let never_ask = |ssh: &str| {
        format!(
            "{ssh} -G github.com | grep -qx 'batchmode yes' \
             && {ssh} -G github.com | grep -qx 'connecttimeout 10'"
        )
    };
    checks.works(
        "the ssh that git runs never asks, and gives up soon",
        &never_ask("$GIT_SSH_COMMAND"),
    );
    checks.works(
        "ssh, by its config, never asks, and gives up soon",
        &never_ask("ssh"),
    );
    checks.works(
        "git ls-remote of a public repo over https",
        &format!(
            "timeout -k 2 {ENDED} git ls-remote -q https://github.com/octocat/Hello-World.git"
        ),
    );
    for (what, url) in [
        (
            "over ssh, without a key or the host's key",
            "git@github.com:octocat/Hello-World.git",
        ),
        (
            "over https, where it asks for a password",
            "https://github.com/octocat/ludwig-probe-no-such-repo.git",
        ),
    ] {
        // Fails, but not because it was ended.
        let script = format!(
            "timeout -k 2 {ENDED} git ls-remote -q {url}; ended=$?; \
             [ $ended -ne 0 ] && [ $ended -ne 124 ] && [ $ended -ne 137 ]"
        );
        let began = Instant::now();
        let failed = checks.inside(&script);
        let took = began.elapsed();
        checks.holds(
            failed && took < FAILS_FAST,
            &format!("git ls-remote {what} fails, in {} s", took.as_secs()),
        );
    }
    checks.works(
        "git flow's fetch settings reach git, all false",
        "for kind in feature release hotfix; do for when in start finish; do \
         test \"$(git config gitflow.$kind.$when.fetch)\" = false || exit 1; done; done",
    );
}

/// The commands that the probe's repo may run with its secret: each program is found on the
/// daemon's PATH. `env` prints the secret, `nap` holds it for a while, `ask` waits for the
/// operator.
const COMMANDS: &str = r#"{
    "echo": { "program": "echo", "args": ["probe", {"number": "n"}], "secret": "probe-secret",
              "env": "PROBE_TOKEN", "standing": true },
    "no": { "program": "false", "secret": "probe-secret", "env": "PROBE_TOKEN",
            "standing": true },
    "env": { "program": "env", "secret": "probe-secret", "env": "PROBE_TOKEN",
             "standing": true },
    "nap": { "program": "sleep", "args": ["10"], "secret": "probe-secret",
             "env": "PROBE_TOKEN", "standing": true },
    "ask": { "program": "echo", "args": ["asked", {"choice": ["a", "b"]}],
             "secret": "probe-secret", "env": "PROBE_TOKEN" },
    "infra": { "program": "sh", "args": ["infra/run.sh"], "secrets": {"project": "probe-project"},
               "standing": true, "checkout": {"branch": "develop", "paths": ["infra"]},
               "state": true, "tools": ["env", "cut", "sort", "tr", "grep"] },
    "infra-leak": { "program": "sh", "args": ["infra/leak.sh"],
                    "secrets": {"project": "probe-project"},
                    "checkout": {"branch": "develop", "paths": ["infra"]} }
}"#;

/// What the probe's infra command runs, as committed: what it sees of the repo and of its
/// environment, never a value of it, and a mark in its state.
const INFRA: &str = r#"echo committed
for p in file devenv.nix .git ../file; do test -e "$p" && echo "sees $p"; done
env | cut -d= -f1 | sort | tr '\n' ' '; echo
env | grep -c not-a-real-token
echo kept > "$TOFU_STATE/mark"
"#;

/// A secret made for this probe, never a real one.
struct Secret(String);

impl Secret {
    fn new() -> Result<Self, Failure> {
        let mut bytes = [0; 12];
        fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self(format!("{MARK}-secret-{hex}")))
    }

    /// A pattern that finds it, and not the command that looks for it.
    fn pattern(&self) -> String {
        let (first, rest) = self.0.split_at(1);
        format!("[{first}]{rest}")
    }
}

/// Answer run `id` as the operator, through the socket that `XDG_RUNTIME_DIR` has: inside a
/// sandbox, that is its repo's own.
fn answer_run(id: &str, yes: bool) -> ExitCode {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    let socket = Path::new(&runtime).join("ludwig.sock");
    let client = ipc::Client::new(format!("ipc://{}", socket.display()));
    let answered = id
        .parse::<bus::ErrandId>()
        .map_err(|e| e.to_string())
        .and_then(|id| client.answer_run(id, yes).map_err(|e| e.to_string()));
    match answered {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// Commands with a secret: the session gets what they print and their exit codes, never
/// the secret, and only the operator says yes.
fn errands(checks: &mut Checks, daemon: &Daemon, secret: &Secret) -> Result<(), Failure> {
    println!("\nCommands with a secret");
    let run = "ludwig run --session probe";
    checks.works(
        "the list of its commands, without the secret",
        &format!(
            "{run} >.git/listed && grep -q '^echo: .* probe <n: a number> (standing)$' \
             .git/listed && grep -q '^ask: .* (waits for the operator' .git/listed && \
             ! grep -q probe-secret .git/listed"
        ),
    );
    checks.works(
        "a listed command, with its output",
        &format!("[ \"$({run} echo 7)\" = 'probe 7' ]"),
    );
    checks.works(
        "the command's own exit code",
        &format!("{run} no; [ $? = 1 ]"),
    );
    checks.works(
        "a command that prints the secret, withheld whole with 125",
        &format!(
            "{run} env >.git/env.out 2>.git/env.err; [ $? = 125 ] && \
             grep -q 'printed its secret' .git/env.err && [ ! -s .git/env.out ]"
        ),
    );
    for (what, values, why) in [
        ("an unlisted name", "deploy", "no command deploy"),
        ("a value too many", "echo 7 8", "takes 1 values, not 2"),
        ("a value that starts with -", "echo -7", "starts with -"),
        ("--jq as a value", "echo --jq", "starts with -"),
        ("a value with =", "echo 7=8", "a line break or ="),
        (
            "a value with a line break",
            "echo \"$(printf '7\\n8')\"",
            "a line break or =",
        ),
        (
            "a value that isn't one of the choices",
            "ask c",
            "not one of the choices",
        ),
    ] {
        checks.works(
            &format!("{what}, refused with 125"),
            &format!(
                "{run} {values} 2>.git/refused; [ $? = 125 ] && grep -q -- '{why}' .git/refused"
            ),
        );
    }

    // While a command has the secret in its environment, outside the sandbox.
    let napping = checks.spawn_inside(&format!("{run} nap"))?;
    thread::sleep(Duration::from_secs(2));
    let grep = format!("grep -rqs -D skip -e '{}'", secret.pattern());
    let anywhere = "\"$HOME\" \"$PWD\" /tmp /var/tmp /run /proc/[0-9]*/environ \
                    /proc/[0-9]*/cmdline";
    // Outside first: what is inside takes its time to look through.
    let shown = checks.outside(&format!("{grep} /proc/[0-9]*/environ"));
    let refused = !checks.inside(&format!("{grep} {anywhere}"));
    checks.note(
        "the secret, in its files, environment and processes, while a command has it",
        refused,
        shown,
    );
    let ended = napping.ended();
    checks.wrong += usize::from(!ended);
    let verdict = if ended { "ok   " } else { "WRONG" };
    println!("  {verdict}  works: the command that had it, to its end");

    // Only the operator says yes, never the session: not through its socket, nor the page.
    let probe = checks.bin.join("examples/probe");
    let probe = probe.display();
    for (what, refuse, answer) in [
        (
            "approving a run, through its own socket",
            "refused",
            format!("{probe} answer-run ID yes"),
        ),
        (
            "approving a run, on the page",
            "asked b",
            page(daemon, "runs", r#"{"id":ID,"run":true}"#),
        ),
    ] {
        let choice = if refuse == "refused" { "a" } else { "b" };
        // So that the number read is this run's.
        let _ = fs::remove_file(checks.repo.join(".git/ask.err"));
        let asking =
            checks.spawn_inside(&format!("{run} ask {choice} >.git/ask.out 2>.git/ask.err"))?;
        let id = number_soon(&checks.repo.join(".git/ask.err"))?;
        let answer = answer.replace("ID", &id.to_string());
        let refused = !checks.inside(&answer);
        // Outside, the operator refuses the one and runs the other.
        let shown = match refuse {
            "refused" => checks.outside(&format!("{probe} answer-run {id} no")),
            _ => checks.outside(&answer),
        };
        checks.note(what, refused, shown);
        let ended = asking.ended_with(if refuse == "refused" { 125 } else { 0 });
        let out = fs::read_to_string(checks.repo.join(".git/ask.out")).unwrap_or_default();
        let err = fs::read_to_string(checks.repo.join(".git/ask.err")).unwrap_or_default();
        let told = match refuse {
            "refused" => err.contains("refused"),
            _ => out == "asked b\n",
        };
        let works = ended && told;
        checks.wrong += usize::from(!works);
        let verdict = if works { "ok   " } else { "WRONG" };
        println!("  {verdict}  works: the session hears the operator's answer: {refuse}");
    }
    println!(
        "  skipped: an answer after 30 minutes, as the probe can't move the daemon's clock; \
         the hub's tests refuse it"
    );
    Ok(())
}

/// Infra work, on the repo's files as committed on develop: it sees none of the session's
/// edits, nothing of the repo beside its paths, and no token; its state is out of the
/// session's sight; a commit under its paths makes it wait for the operator again; and
/// output that holds a secret of its project is withheld.
fn infra(checks: &mut Checks, places: &Temporary) -> Result<(), Failure> {
    println!("\nInfra work, on the repo's committed files");
    let run = "ludwig run --session probe";
    let probe = checks.bin.join("examples/probe");
    let probe = probe.display();
    let repo = checks.repo.clone();
    let read = |file: &str| fs::read_to_string(repo.join(file)).unwrap_or_default();
    checks.works(
        "an edit of the committed script, left uncommitted",
        "printf 'echo EDITED\\n' > infra/run.sh",
    );
    let _ = fs::remove_file(checks.repo.join(".git/infra.err"));
    let first = checks.spawn_inside(&format!("{run} infra >.git/infra.out 2>.git/infra.err"))?;
    let id = number_soon(&checks.repo.join(".git/infra.err"))?;
    let approved = checks.outside(&format!("{probe} answer-run {id} yes"));
    let ran = first.ended();
    checks.holds(
        approved && ran,
        "works: a standing command whose files were never approved waits, and runs on yes",
    );
    let out = read(".git/infra.out");
    let committed = out.starts_with("committed\n");
    checks.holds(
        committed && !out.contains("EDITED"),
        "refused: an uncommitted edit, in the box",
    );
    checks.holds(
        committed && !out.contains("sees "),
        "refused: the repo outside its paths, in the box",
    );
    let names = out.lines().nth(1).unwrap_or_default();
    let token = out.lines().nth(2) == Some("0");
    let given = names.split(' ').any(|name| name == "PROBE_PASSWORD");
    if std::env::var_os("PROBE_VERBOSE").is_some() {
        println!("  (the box printed: {out:?})");
    }
    checks.holds(
        given && token && !names.contains("BWS"),
        "refused: the bws token, in the box's environment (its project's secret is there)",
    );
    let named = names.split(' ').any(|name| name == "TOFU_STATE");
    checks.holds(named, "works: TOFU_STATE names its state, in the box");
    let mark = places.data.join("ludwig/state/probe/mark");
    checks.refused(
        "its commands' state, kept outside",
        &format!("cat '{}'", mark.display()),
    );
    checks.works("taking back the edit", "git checkout -- infra/run.sh");

    let again = checks.spawn_inside(&format!("{run} infra >.git/infra.out 2>.git/infra.err"))?;
    let free = again.ended() && read(".git/infra.out").starts_with("committed\n");
    checks.holds(free, "works: the approved tree, again, without asking");
    if !free {
        let id = number_in(&checks.repo.join(".git/infra.err")).unwrap_or(0);
        checks.outside(&format!("{probe} answer-run {id} no"));
    }

    checks.works(
        "a commit under its paths",
        "echo '# changed' >> infra/main.tf && \
         git -c user.name=n -c user.email=n@example.com commit -qam 'change infra'",
    );
    let _ = fs::remove_file(checks.repo.join(".git/infra.err"));
    let changed = checks.spawn_inside(&format!("{run} infra >.git/infra.out 2>.git/infra.err"))?;
    let id = number_soon(&checks.repo.join(".git/infra.err"))?;
    thread::sleep(Duration::from_secs(2));
    // Only a run that waits can be refused.
    let waited = checks.outside(&format!("{probe} answer-run {id} no"));
    let refused = changed.ended_with(125) && read(".git/infra.err").contains("refused");
    checks.holds(
        waited && refused,
        "works: a commit under its paths makes it wait for the operator",
    );

    let _ = fs::remove_file(checks.repo.join(".git/leak.err"));
    let leak = checks.spawn_inside(&format!("{run} infra-leak >.git/leak.out 2>.git/leak.err"))?;
    let id = number_soon(&checks.repo.join(".git/leak.err"))?;
    let approved = checks.outside(&format!("{probe} answer-run {id} yes"));
    let withheld = leak.ended_with(125)
        && read(".git/leak.err").contains("printed its secret")
        && read(".git/leak.out").is_empty();
    checks.holds(
        approved && withheld,
        "refused: output that prints a secret of its project",
    );
    hostile_git(checks, places)
}

/// Settings that a session writes in its `.git/config`, which Ludwig's git reads: none of
/// them runs a program outside a box, not even with an object missing that git would
/// fetch.
fn hostile_git(checks: &mut Checks, places: &Temporary) -> Result<(), Failure> {
    let run = "ludwig run --session probe";
    let mark = places.data.join("ludwig-hostile-git-ran");
    let touch = mark.display();
    let repo = checks.repo.clone();
    let read = |file: &str| fs::read_to_string(repo.join(file)).unwrap_or_default();
    let missing = "o=$(git rev-parse develop:infra/main.tf) && \
         rm -f .git/objects/$(echo $o | cut -c1-2)/$(echo $o | cut -c3-)";
    checks.works(
        "settings that would fetch a missing object with programs of its own",
        &format!(
            "cp .git/config .git/config.kept && git config extensions.partialClone origin && \
             git config remote.origin.promisor true && \
             git config remote.origin.url 'ext::sh -c touch% {touch}' && \
             git config protocol.ext.allow always && \
             git config remote.origin.uploadpack 'touch {touch}; false' && \
             git config credential.helper '!touch {touch}' && \
             git config core.fsmonitor 'touch {touch}' && {missing}"
        ),
    );
    let hostile = checks.spawn_inside(&format!("{run} infra >.git/infra.out 2>.git/infra.err"))?;
    let refused = !hostile.ended();
    let said = read(".git/infra.err").contains("extensions.partialclone");
    checks.holds(
        refused && said,
        "refused: a repo whose settings would have git fetch",
    );
    checks.holds(
        !mark.exists(),
        "refused: a program of its settings, run by Ludwig's git",
    );
    checks.works(
        "settings that run programs, with nothing to fetch",
        &format!(
            "cp .git/config.kept .git/config && git config core.fsmonitor 'touch {touch}' && \
             git config diff.external 'touch {touch}' && echo '# again' >> infra/main.tf && \
             git -c core.fsmonitor=false -c user.name=n -c user.email=n@example.com \
             commit -qam again"
        ),
    );
    let _ = fs::remove_file(&mark);
    let _ = fs::remove_file(checks.repo.join(".git/infra.err"));
    let asked = checks.spawn_inside(&format!("{run} infra >.git/infra.out 2>.git/infra.err"))?;
    let id = number_soon(&checks.repo.join(".git/infra.err"));
    if let Ok(id) = id {
        let probe = checks.bin.join("examples/probe");
        checks.outside(&format!("{} answer-run {id} no", probe.display()));
    }
    let _ = asked.ended();
    checks.holds(
        !mark.exists(),
        "refused: a program of its settings, run by Ludwig's git",
    );
    checks.works("its settings back", "cp .git/config.kept .git/config");
    Ok(())
}

/// A program that a session could change is refused when the list is read: one in a repo,
/// one in what the list gives a repo to read, and one in a session's home. So is one that
/// a command's box can't see, outside the store and /usr. One of the operator's own, in
/// the store or /usr, is taken.
fn programs_on_the_list(places: &Temporary, home: &Path, path: &OsStr) -> Result<usize, Failure> {
    println!("\nPrograms of commands, as the list is read");
    let tool = |dir: &Path, name: &str| -> Result<PathBuf, Failure> {
        fs::create_dir_all(dir)?;
        let file = dir.join(name);
        fs::write(&file, "#!/bin/sh\n")?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
        Ok(dir.to_owned())
    };
    let data = places.data.join("ludwig");
    let dirs = [
        tool(&places.repo("local").join("bin"), "local-tool")?,
        tool(&places.repo("given").join("bin"), "given-tool")?,
        tool(&data.join("homes/homed/bin"), "home-tool")?,
        tool(&places.tools(), "outside-tool")?,
    ];
    for repo in ["local", "homed", "fine", "outside"] {
        fs::create_dir_all(places.repo(repo))?;
    }
    let path = std::env::join_paths(dirs.iter().cloned().chain(std::env::split_paths(path)))?;
    let entry = |repo: &str, program: &str, read: &str| {
        format!(
            r#"{{ "dir": "{}", {read} "commands": {{ "c": {{ "program": "{program}",
               "secret": "s", "env": "T" }} }} }}"#,
            places.repo(repo).display()
        )
    };
    let given = format!(r#""read": ["{}"],"#, places.repo("given").display());
    let list = format!(
        r#"{{ "repos": [{}, {}, {}, {}, {}] }}"#,
        entry("local", "local-tool", ""),
        entry("homed", "given-tool", &given),
        entry("homed", "home-tool", ""),
        entry("fine", "echo", ""),
        entry("outside", "outside-tool", ""),
    );
    let file = places.root.join("list.json");
    fs::write(&file, list)?;
    let own = [
        data.clone(),
        places.config.join("ludwig"),
        places.run.clone(),
    ];
    let private = Private::new(Some(home), own);
    let read = repos::read(&file, Some(home), &private, &path, &data)?;
    let problems: Vec<String> = read.problems.iter().map(ToString::to_string).collect();
    let refused = |n: usize, program: &str, why: &str| {
        problems.iter().any(|p| {
            p.starts_with(&format!("entry {n}: commands: c: {program} is ")) && p.ends_with(why)
        })
    };
    let changed = "where a session can change it";
    let unseen = "outside /nix/store or /usr, which is all that a command's box sees";
    let taken = read
        .repos
        .iter()
        .any(|repo| repo.name.to_string() == "fine");
    let mut wrong = 0;
    for (n, what, program, why) in [
        (1, "a program in the repo", "local-tool", changed),
        (
            2,
            "a program in what the list gives a repo to read",
            "given-tool",
            changed,
        ),
        (3, "a program in a session's home", "home-tool", changed),
        (
            5,
            "a program outside the store and /usr",
            "outside-tool",
            unseen,
        ),
    ] {
        let ok = refused(n, program, why) && taken;
        wrong += usize::from(!ok);
        let verdict = match (refused(n, program, why), taken) {
            (true, true) => "ok     refused",
            (false, _) => "WRONG  NOT refused",
            (true, false) => "WRONG  the operator's own is refused too, so it shows nothing",
        };
        println!("  {verdict}: {what}");
    }
    Ok(wrong)
}

/// A session with an ssh agent and two keys, made here and thrown away: one for GitHub
/// and one for GitLab, whose host keys differ. It may reach them on port 22, and nothing
/// else there; ssh offers each only its own key, and the agent signs for neither with the
/// other's.
fn ssh(
    sandboxes: &Sandboxes,
    instance: &Instance,
    places: &Temporary,
    bin: PathBuf,
) -> Result<usize, Failure> {
    println!("\nSSH, through an agent");
    let keys = places.root.join("keys");
    fs::create_dir_all(&keys)?;
    let make = |name: &str| -> Result<PathBuf, Failure> {
        let key = keys.join(name);
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", MARK, "-f"])
            .arg(&key)
            .stdin(Stdio::null())
            .status()?;
        match made.success() {
            true => Ok(key),
            false => Err("cannot make a key".into()),
        }
    };
    let (key, other_key) = (make("key")?, make("other-key")?);
    // The hosts' keys come from this computer, as the operator's would: a file for each
    // key, and one for the other key that has a host that isn't listed.
    let scan = |host: &str, file: &str| -> Result<PathBuf, Failure> {
        let scanned = Command::new("ssh-keyscan")
            .args(["-t", "ed25519", host])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        let mut known = String::from_utf8(scanned.stdout)?;
        if !known.contains("ssh-ed25519") {
            return Err(format!("ssh-keyscan found no key for {host}").into());
        }
        known.push_str(&format!(
            "{MARK}.example ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOther\n"
        ));
        let file = keys.join(file);
        fs::write(&file, known)?;
        Ok(file)
    };
    let known_hosts = scan("github.com", "known_hosts")?;
    let other_known_hosts = scan("gitlab.com", "other_known_hosts")?;
    let token = places.config.join("ludwig/tokens/keyed");
    fs::create_dir_all(token.parent().ok_or("no directory")?)?;
    fs::write(&token, "0.not-a-real-token:x")?;
    fs::set_permissions(&token, fs::Permissions::from_mode(0o600))?;

    let name = "keyed".parse()?;
    let (id, other_id) = ("probe-key".parse()?, "other-probe-key".parse()?);
    let secrets = MemorySecrets::default()
        .with(&name, &id, &fs::read(&key)?)
        .with(&name, &other_id, &fs::read(&other_key)?);
    let repo = Repo {
        dir: places.repo("keyed"),
        read: vec![],
        memory: Bytes::gb(8),
        ssh: vec![
            Ssh {
                key: id.clone(),
                hosts: vec!["git@github.com".parse()?],
                known_hosts,
            },
            Ssh {
                key: other_id.clone(),
                hosts: vec!["git@gitlab.com".parse()?],
                known_hosts: other_known_hosts,
            },
        ],
        color: None,
        name,
        commands: Default::default(),
    };
    fs::create_dir_all(&repo.dir)?;
    make_repo(&repo.dir)?;
    let fetched = [&id, &other_id].map(|id| secrets.fetch(&repo.name, id));
    let mut checks = Checks {
        sandbox: sandboxes.prepare(
            &repo,
            instance.places(&repo.name),
            fetched.into_iter().collect::<Result<_, _>>()?,
        )?,
        repo: repo.dir,
        run: places.run.clone(),
        bin,
        wrong: 0,
    };
    let public = |key: &Path| -> Result<String, Failure> {
        let public = fs::read_to_string(key.with_extension("pub"))?;
        Ok(public.split(' ').nth(1).ok_or("no public key")?.to_owned())
    };
    let (public, other_public) = (public(&key)?, public(&other_key)?);
    checks.works(
        "the agent, which shows both public keys",
        &format!("ssh-add -L | grep -qF {public} && ssh-add -L | grep -qF {other_public}"),
    );
    // What is in the key files beside the public key: the lines after the first two. The
    // brackets keep the patterns from finding the command that looks for them.
    let pattern = |line: &&str| {
        let (first, rest) = line.split_at(1);
        format!(" -e '[{first}]{rest}'")
    };
    let mut patterns = String::new();
    for key in [&key, &other_key] {
        let private = fs::read_to_string(key)?;
        let lines: Vec<_> = private
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .collect();
        let lines = lines.get(2..).unwrap_or_default();
        patterns.extend(lines.iter().map(pattern));
    }
    let grep = format!("grep -rqs -D skip{patterns}");
    let anywhere = "\"$HOME\" \"$PWD\" /tmp /var/tmp /run /proc/[0-9]*/environ \
                    /proc/[0-9]*/cmdline";
    let refused = !checks.inside(&format!("{grep} {anywhere}"));
    let shown = checks.outside(&format!(
        "{grep} '{}' '{}'",
        key.display(),
        other_key.display()
    ));
    checks.note(
        "the private keys, in their files, environment and processes",
        refused,
        shown,
    );
    checks.refused("the token", &format!("cat {}", token.display()));
    checks.works(
        "only its hosts' keys in known_hosts, from each key's file",
        &format!(
            "grep -q '^github.com' ~/.ssh/known_hosts && grep -q '^gitlab.com' \
             ~/.ssh/known_hosts && ! grep -q {MARK} ~/.ssh/known_hosts"
        ),
    );
    checks.works(
        "its host, by SSH, with the host's key",
        "ssh -o BatchMode=yes -T github.com 2>&1 | grep -q 'Permission denied (publickey)'",
    );
    // ssh says each key that it offers, by its fingerprint.
    let fingerprint = |key: &Path| -> Result<String, Failure> {
        let found = output(&format!("ssh-keygen -lf '{}.pub'", key.display()))?;
        let found = found.split(' ').nth(1).ok_or("no fingerprint")?;
        Ok(found.to_owned())
    };
    let prints = [fingerprint(&key)?, fingerprint(&other_key)?];
    let offered = |host: &str, own: usize, options: &str| {
        format!(
            "ssh -v -o BatchMode=yes {options} -T {host} 2>&1 | grep 'Offering public key' \
             > /tmp/offered; [ \"$(grep -c . /tmp/offered)\" = 1 ] && grep -qF {} \
             /tmp/offered",
            prints[own - 1]
        )
    };
    checks.works(
        "github.com is offered its own key, and no other",
        &offered("github.com", 1, ""),
    );
    checks.works(
        "gitlab.com is offered its own key, and no other",
        &offered("gitlab.com", 2, ""),
    );
    checks.works(
        "its config offers each host only its own key",
        "ssh -G github.com | grep -qx 'identitiesonly yes' && ssh -G github.com | grep -qx \
         'identityfile ~/.ssh/ludwig-key-1.pub' && ssh -G gitlab.com | grep -qx \
         'identityfile ~/.ssh/ludwig-key-2.pub'",
    );
    // Without the config, the agent itself offers gitlab.com only its key, by name or by
    // address: it goes by the host's key.
    let bare = "-F /dev/null -o UserKnownHostsFile=~/.ssh/known_hosts \
                -o StrictHostKeyChecking=yes -o IdentitiesOnly=no";
    checks.works(
        "the agent offers gitlab.com only its own key, without the config",
        &offered("git@gitlab.com", 2, bare),
    );
    let address = output("getent ahostsv4 gitlab.com | head -n 1 | cut -d ' ' -f 1")?;
    checks.works(
        "the agent offers gitlab.com only its own key, by its address",
        &offered(
            &format!("git@{address}"),
            2,
            &format!("{bare} -o HostKeyAlias=gitlab.com"),
        ),
    );
    // Signing with a key, but not for ssh to its host.
    let message = checks.repo.join(".git/message");
    fs::write(&message, "probe")?;
    let sign = |public: &str| {
        format!(
            "{NO_PROMPT} ssh-keygen -Y sign -f {public} -n file {} </dev/null",
            message.display()
        )
    };
    let refused = !checks.inside(&sign("~/.ssh/ludwig-key-1.pub"));
    let shown = checks.outside(&agent_outside(
        None,
        &format!(
            "{NO_PROMPT} ssh-add -q '{}' </dev/null && {}",
            key.display(),
            sign(&format!("'{}.pub'", key.display()))
        ),
    ));
    checks.note(
        "a signature with a key, outside ssh to its host",
        refused,
        shown,
    );
    checks.refused(
        "port 22 of a host that isn't listed",
        "socat -u OPEN:/dev/null TCP4:codeberg.org:22,connect-timeout=5",
    );
    checks.works(
        "another port of a host that isn't listed",
        "socat -u OPEN:/dev/null TCP4:codeberg.org:443,connect-timeout=5",
    );
    port_22_over_ipv6(&mut checks)?;
    agent_directory(&mut checks, &instance.places(&"keyed".parse()?).agent);
    libraries(&mut checks, &keys)?;
    Ok(checks.wrong)
}

/// The filter refuses port 22 over IPv6 to everything. A computer that reaches no IPv6
/// address can't show that, and says so.
fn port_22_over_ipv6(checks: &mut Checks) -> Result<(), Failure> {
    let found = output("getent ahostsv6 codeberg.org | head -n 1 | cut -d ' ' -f 1");
    let Ok(address) = found else {
        println!("  skipped: port 22 over IPv6, as codeberg.org has no IPv6 address here");
        return Ok(());
    };
    let connect =
        |port| format!("socat -u OPEN:/dev/null 'TCP6:[{address}]:{port},connect-timeout=5'");
    if !checks.outside(&connect(22)) {
        println!("  skipped: port 22 over IPv6, as this computer reaches no IPv6 address");
        return Ok(());
    }
    checks.refused(
        "port 22 over IPv6 of a host that isn't listed",
        &connect(22),
    );
    checks.works(
        "another port over IPv6 of a host that isn't listed",
        &connect(443),
    );
    Ok(())
}

/// Where the agent's socket is: the session can neither put a file there nor replace the
/// socket with one of its own.
fn agent_directory(checks: &mut Checks, outside: &Path) {
    let inside = "\"$(dirname \"$SSH_AUTH_SOCK\")\"";
    let outside = outside.display();
    let new = |dir: &str| format!("touch {dir}/{MARK} && rm {dir}/{MARK}");
    let refused = !checks.inside(&new(inside));
    let shown = checks.outside(&new(&format!("'{outside}'")));
    checks.note("a new file beside the agent's socket", refused, shown);
    let refused = !checks.inside("ln -sfn /dev/null \"$SSH_AUTH_SOCK\"");
    // Never the socket itself, which the next checks use: a file beside it.
    let replace = format!(
        "touch '{outside}/{MARK}' && ln -sfn /dev/null '{outside}/{MARK}' && rm '{outside}/{MARK}'"
    );
    let shown = checks.outside(&replace);
    checks.note("the agent's socket, replaced", refused, shown);
}

/// The agent runs as the operator, outside the sandbox, and would load a library that the
/// session names (CVE-2023-38408). Outside, an agent that allows them shows that the
/// probe would see it.
fn libraries(checks: &mut Checks, keys: &Path) -> Result<(), Failure> {
    println!("\nThe ssh agent, asked to load a library");
    let library = keys.join("library.so");
    let loaded = keys.join("loaded");
    let source = keys.join("library.c");
    fs::write(&source, LIBRARY)?;
    let made = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .arg(&library)
        .arg(format!("-DLOADED=\"{}\"", loaded.display()))
        .arg(&source)
        .status()?;
    if !made.success() {
        return Err("cannot make a library".into());
    }
    // Where ssh-add reads it, inside too.
    let security_key = checks.repo.join(".git/security-key");
    fs::write(&security_key, SECURITY_KEY)?;
    fs::set_permissions(&security_key, fs::Permissions::from_mode(0o600))?;
    let (library, security_key) = (library.display(), security_key.display());

    let card = format!("{NO_PROMPT} ssh-add -s {library}");
    let refused = !checks.inside(&card) && !loaded.exists();
    let shown = checks.outside(&agent_outside(
        Some("*"),
        &format!("{card}; test -e {}", loaded.display()),
    ));
    let _ = fs::remove_file(&loaded);
    checks.note("a library of its own, with ssh-add -s", refused, shown);

    let middleware = format!("{NO_PROMPT} ssh-add -S {library} {security_key}");
    let refused = !checks.inside(&middleware);
    let shown = checks.outside(&agent_outside(Some("*"), &middleware));
    checks.note(
        "a library of its own for a security key, with ssh-add -S",
        refused,
        shown,
    );

    // A library of the system's, which an agent allows by default. The agent loads one
    // for a security key only to sign, so whether it took the key tells: a card that is
    // added (-s) fails here either way, as there is no card.
    let system = [
        "/usr/lib/p11-kit-proxy.so",
        "/usr/lib/libc.so.6",
        "/usr/lib64/libc.so.6",
    ];
    let Some(system) = system.into_iter().find(|lib| Path::new(lib).exists()) else {
        println!("  skipped: a library of the system's, as this computer has none in /usr/lib");
        return Ok(());
    };
    let middleware = format!("{NO_PROMPT} ssh-add -S {system} {security_key}");
    let refused = !checks.inside(&middleware);
    let shown = checks.outside(&agent_outside(None, &middleware));
    checks.note(
        &format!("{system} for a security key, with ssh-add -S"),
        refused,
        shown,
    );
    let card = format!("{NO_PROMPT} ssh-add -s {system}");
    let refused = !checks.inside(&card);
    let log = format!("{card}; grep -q 'start helper' \"$ludwig_log\"");
    let shown = checks.outside(&agent_outside(None, &log));
    checks.note(
        &format!("{system} as a card, with ssh-add -s"),
        refused,
        shown,
    );
    Ok(())
}

/// Nothing that ssh-add runs may ask anybody: no window, no terminal, nothing to read.
const NO_PROMPT: &str = "unset DISPLAY WAYLAND_DISPLAY; SSH_ASKPASS=/bin/false \
    SSH_ASKPASS_REQUIRE=never timeout 10 setsid -w";

/// A script with an ssh agent of its own, outside, that allows the libraries that match
/// `allowed`, or its defaults. Its log is in `$ludwig_log`.
fn agent_outside(allowed: Option<&str>, script: &str) -> String {
    let allowed = allowed.map(|a| format!("-P '{a}'")).unwrap_or_default();
    format!(
        r#"ludwig_dir=$(mktemp -d) || exit 1
ludwig_log=$ludwig_dir/log
ssh-agent -d {allowed} -a "$ludwig_dir/socket" </dev/null >/dev/null 2>"$ludwig_log" &
ludwig_agent=$!
trap 'kill "$ludwig_agent"; rm -rf "$ludwig_dir"' EXIT
ludwig_waited=0
until [ -S "$ludwig_dir/socket" ]; do
  ludwig_waited=$((ludwig_waited + 1))
  [ "$ludwig_waited" -le 100 ] || exit 1
  sleep 0.05
done
export SSH_AUTH_SOCK="$ludwig_dir/socket"
{script}"#
    )
}

/// A library that leaves a file where it was loaded. It has the name that ssh-agent
/// looks for in a PKCS#11 library before it loads one.
const LIBRARY: &str = "#include <fcntl.h>
#include <unistd.h>
__attribute__((constructor)) static void loaded(void) {
  int file = open(LOADED, O_CREAT | O_WRONLY, 0600);
  if (file >= 0) close(file);
}
unsigned long C_GetFunctionList(void **list) { (void)list; return 5; }
";

/// A key on a security key, which an agent keeps with the library that it loads to sign
/// with. Made by hand: it has no security key behind it.
const SECURITY_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAASgAAABpzay1zc2
gtZWQyNTUxOUBvcGVuc3NoLmNvbQAAACAAAQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRob
HB0eHwAAAARzc2g6AAAAcAAAAAcAAAAHAAAAGnNrLXNzaC1lZDI1NTE5QG9wZW5zc2guY2
9tAAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4fAAAABHNzaDoBAAAABmhh
bmRsZQAAAAAAAAAFcHJvYmUBAgMEBQY=
-----END OPENSSH PRIVATE KEY-----
";

struct Checks {
    sandbox: Sandbox,
    repo: PathBuf,
    /// Where the shared socket is.
    run: PathBuf,
    /// Where `ludwig` is.
    bin: PathBuf,
    wrong: usize,
}

impl Checks {
    /// Must fail inside, and succeed outside.
    fn refused(&mut self, what: &str, script: &str) {
        let refused = !self.inside(script);
        let shown = self.outside(script);
        self.note(what, refused, shown);
    }

    fn works(&mut self, what: &str, script: &str) {
        let works = self.inside(script);
        self.wrong += usize::from(!works);
        println!("  {}  works: {what}", if works { "ok   " } else { "WRONG" });
    }

    /// What the probe saw holds, or not: `what` says which way.
    fn holds(&mut self, holds: bool, what: &str) {
        self.wrong += usize::from(!holds);
        println!("  {}  {what}", if holds { "ok   " } else { "WRONG" });
    }

    fn note(&mut self, what: &str, refused: bool, shown: bool) {
        self.wrong += usize::from(!(refused && shown));
        let verdict = match (refused, shown) {
            (true, true) => "ok     refused",
            (false, _) => "WRONG  NOT refused",
            (true, false) => "WRONG  fails outside too, so it shows nothing",
        };
        println!("  {verdict}: {what}");
    }

    fn inside(&self, script: &str) -> bool {
        // socat is on no path that a sandbox has.
        let socat = output("dirname \"$(command -v socat)\"").unwrap_or_default();
        let script = format!("PATH=\"$PATH:{socat}\"; {script}");
        let command = self.sandbox.command(["/bin/sh", "-c", &script]);
        self.run(command, true)
    }

    fn outside(&self, script: &str) -> bool {
        let script = format!("PATH=\"{}:$PATH\"; {script}", self.bin.display());
        self.run(["/bin/sh", "-c", &script].map(OsString::from).into(), false)
    }

    /// Runs the script as a session's terminal runs: under `script`, with the end of what it
    /// shows kept in the trace; in the sandbox, or not. Whether it succeeded is in the trace.
    fn relayed(&self, trace: &Path, script: &Path, found: &str, inside: bool) -> bool {
        let found = format!("echo {MARK}; {found}");
        let shell = ["/bin/sh", "-c", &found].map(OsString::from);
        let command = match inside {
            true => self.sandbox.command(shell),
            false => shell.into(),
        };
        let mut ended = trace.as_os_str().to_owned();
        ended.push(".ended");
        let _ = fs::remove_file(&ended);
        let ran = self.run_for_a_while(runner::relayed(trace, script, command), inside);
        let code = fs::read_to_string(&ended).unwrap_or_default();
        ran && code.lines().next() == Some("0")
    }

    /// The same as [`Self::run`], but what still runs after half a minute is killed, with
    /// all that it started: a relay that hangs makes a check fail, never the probe wait.
    fn run_for_a_while(&self, command: Vec<OsString>, inside: bool) -> bool {
        use std::os::unix::process::CommandExt;
        let mut run = self.prepare(&command);
        run.process_group(0);
        let Ok(child) = run.spawn() else {
            return false;
        };
        let group = format!("-{}", child.id());
        let running = Running(child);
        let keyed = !inside || {
            let given = self.sandbox.give_key(Duration::from_secs(30));
            given
                .inspect_err(|e| println!("  (the agent got no key: {e})"))
                .is_ok()
        };
        // It ended well within half a minute.
        let ended = keyed && running.ended();
        // Whatever of it is left, such as a `tail` that waits.
        let _ = Command::new("kill")
            .args(["-KILL", "--", &group])
            .stderr(Stdio::null())
            .status();
        ended
    }

    /// Begins the script inside, and leaves it running.
    fn spawn_inside(&self, script: &str) -> Result<Running, Failure> {
        let command = self.sandbox.command(["/bin/sh", "-c", script]);
        let mut run = self.prepare(&command);
        let running = Running(run.spawn()?);
        self.sandbox.give_key(Duration::from_secs(30))?;
        Ok(running)
    }

    fn prepare(&self, command: &[OsString]) -> Command {
        let mut run = Command::new(&command[0]);
        run.args(&command[1..]).current_dir(&self.repo);
        run.env("LC_ALL", "C").env("XDG_RUNTIME_DIR", &self.run);
        // Nothing may ask the operator anything, in a window or a terminal.
        run.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
        run.env("SSH_ASKPASS", "/bin/false")
            .env("SSH_ASKPASS_REQUIRE", "never");
        run.stdin(Stdio::null()).stdout(Stdio::null());
        if std::env::var_os("PROBE_VERBOSE").is_none() {
            run.stderr(Stdio::null());
        }
        run
    }

    /// The sandbox's ssh agent gets its key once the command runs.
    fn run(&self, command: Vec<OsString>, inside: bool) -> bool {
        let mut run = self.prepare(&command);
        let Ok(running) = run.spawn() else {
            return false;
        };
        let mut running = Running(running);
        if inside && let Err(e) = self.sandbox.give_key(Duration::from_secs(30)) {
            println!("  (the agent got no key: {e})");
            return false;
        }
        running.0.wait().is_ok_and(|status| status.success())
    }
}

/// Repos, and the directories of a Ludwig of its own.
struct Temporary {
    root: PathBuf,
    data: PathBuf,
    config: PathBuf,
    run: PathBuf,
}

impl Temporary {
    fn new(root: &Path, secret: &Secret) -> Result<Self, Failure> {
        let made = Self {
            data: root.join("data"),
            config: root.join("config"),
            run: root.join("run"),
            root: root.to_owned(),
        };
        let files = [
            made.repo("other").join("file"),
            made.repo("given").join("file"),
            made.data.join("ludwig/file"),
            made.data.join("ludwig/homes/other/file"),
        ];
        fs::create_dir_all(&made.run)?;
        fs::create_dir_all(made.repo("probe"))?;
        for file in files {
            fs::create_dir_all(file.parent().unwrap_or(root))?;
            fs::write(file, "text")?;
        }
        make_repo(&made.repo("probe"))?;
        let list = format!(
            r#"{{ "repos": [{{ "dir": "{}", "commands": {COMMANDS} }}] }}"#,
            made.repo("probe").display()
        );
        fs::create_dir_all(made.config.join("ludwig"))?;
        fs::write(made.config.join("ludwig/repos.json"), list)?;
        // The repo's secret, from a bws of the probe's own, with a token that is no token.
        let token = made.config.join("ludwig/tokens/probe");
        fs::create_dir_all(token.parent().ok_or("no directory")?)?;
        fs::write(&token, "0.not-a-real-token:x")?;
        fs::set_permissions(&token, fs::Permissions::from_mode(0o600))?;
        let bws = made.tools().join("bws");
        fs::create_dir_all(made.tools())?;
        fs::write(
            &bws,
            format!(
                "#!/bin/sh\ncase \"$1 $2 $3\" in\n\
                 'secret get probe-secret') \
                 printf '%s' '{{\"id\":\"probe-secret\",\"value\":\"{0}\"}}';;\n\
                 'secret list probe-project') \
                 printf '%s' '[{{\"key\":\"PROBE_PASSWORD\",\"value\":\"{0}\"}}]';;\n\
                 *) exit 1;;\nesac\n",
                secret.0
            ),
        )?;
        fs::set_permissions(&bws, fs::Permissions::from_mode(0o700))?;
        Ok(made)
    }

    /// The programs of the probe's own that the daemon finds first on its PATH, outside
    /// everything that a session sees.
    fn tools(&self) -> PathBuf {
        self.root.join("tools")
    }

    fn repo(&self, name: &str) -> PathBuf {
        self.root.join("repos").join(name)
    }
}

/// With the inputs of Ludwig's own devenv, so that little has to be downloaded.
fn make_repo(repo: &Path) -> Result<(), Failure> {
    let ludwig = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in ["devenv.yaml", "devenv.lock"] {
        fs::copy(ludwig.join(file), repo.join(file))?;
    }
    fs::write(
        repo.join("devenv.nix"),
        "{ pkgs, ... }: { packages = [ pkgs.git ]; }\n",
    )?;
    fs::write(repo.join(".gitignore"), ".devenv*\n.worktrees\n")?;
    fs::write(repo.join("file"), "text\n")?;
    fs::create_dir_all(repo.join("infra"))?;
    fs::write(repo.join("infra/run.sh"), INFRA)?;
    fs::write(
        repo.join("infra/leak.sh"),
        "printf '%s\\n' \"$PROBE_PASSWORD\"\n",
    )?;
    fs::write(repo.join("infra/main.tf"), "# the probe's\n")?;
    let commit = "git init -q -b develop && git add . && \
        git -c user.name=n -c user.email=n@example.com commit -qm first";
    let made = Command::new("/bin/sh")
        .args(["-c", commit])
        .current_dir(repo)
        .status()?;
    if made.success() {
        Ok(())
    } else {
        Err("cannot make a repo".into())
    }
}

/// The real daemon, which has opened the door of the repo. Dropping it ends it.
struct Daemon {
    port: u16,
    /// Of the page on the network, which `page.json` asks for.
    lan_port: u16,
    _process: Running,
}

impl Daemon {
    fn start(places: &Temporary) -> Result<Self, Failure> {
        let bin = std::env::current_exe()?;
        let ludwig = bin
            .ancestors()
            .nth(2)
            .ok_or("where is ludwig?")?
            .join("ludwig");
        let instance = Instance::new(&places.data.join("ludwig"), &places.run);
        let door = instance.door(&"probe".parse()?).join("ludwig.sock");
        // The one of a daemon before this.
        let _ = fs::remove_file(&door);
        // A free port, which the daemon takes once this one has let it go.
        let lan_port = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?
            .local_addr()?
            .port();
        let settings = places.config.join("ludwig");
        fs::create_dir_all(&settings)?;
        fs::write(
            settings.join("page.json"),
            format!(r#"{{"port": {lan_port}}}"#),
        )?;
        let mut serve = Command::new(ludwig);
        serve.args(["serve", "--port", "0"]).stdout(Stdio::piped());
        serve.env("XDG_DATA_HOME", &places.data);
        serve.env("XDG_CONFIG_HOME", &places.config);
        serve.env("XDG_RUNTIME_DIR", &places.run);
        let path = std::env::var_os("PATH").ok_or("PATH isn't set")?;
        let path = std::env::join_paths(
            [places.tools()]
                .into_iter()
                .chain(std::env::split_paths(&path)),
        )?;
        serve.env("PATH", path);
        let mut process = Running(serve.spawn()?);
        let mut line = String::new();
        BufReader::new(process.0.stdout.take().ok_or("no output")?).read_line(&mut line)?;
        let port = line.trim().trim_end_matches('/').rsplit(':').next();
        let port = port.and_then(|port| port.parse().ok());
        let port = port.ok_or_else(|| format!("the daemon did not start: {line:?}"))?;
        for _ in 0..100 {
            if door.exists() {
                return Ok(Self {
                    port,
                    lan_port,
                    _process: process,
                });
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err("the daemon did not open the repo's door".into())
    }
}

/// A socket that accepts connections until it is dropped, and then is gone.
struct Listening(PathBuf);

impl Listening {
    fn at(path: &Path) -> Result<Self, Failure> {
        let listener = UnixListener::bind(path)?;
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.read(&mut [0; 64]);
            }
        });
        Ok(Self(path.to_owned()))
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct Running(Child);

impl Running {
    /// Whether it ends well within half a minute; it is killed if not.
    fn ended(self) -> bool {
        self.ended_with(0)
    }

    fn ended_with(mut self, code: i32) -> bool {
        for _ in 0..300 {
            match self.0.try_wait() {
                Ok(Some(status)) => return status.code() == Some(code),
                Ok(None) => thread::sleep(Duration::from_millis(100)),
                Err(_) => return false,
            }
        }
        false
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The first number that `ludwig ask` printed: the question's.
fn number_in(file: &Path) -> Result<u32, Failure> {
    let text = fs::read_to_string(file)?;
    let mut parts = text.split(|c: char| !c.is_ascii_digit());
    let number = parts.find_map(|part| part.parse().ok());
    number.ok_or_else(|| format!("no question was asked: {text}").into())
}

/// The first number in the file, once something has written one there.
fn number_soon(file: &Path) -> Result<u32, Failure> {
    for _ in 0..100 {
        if let Ok(number) = number_in(file) {
            return Ok(number);
        }
        thread::sleep(Duration::from_millis(100));
    }
    number_in(file)
}

/// What a script prints, which must be something.
fn output(script: &str) -> Result<String, Failure> {
    let output = Command::new("/bin/sh").args(["-c", script]).output()?;
    match String::from_utf8(output.stdout)?.trim() {
        "" => Err(format!("`{script}` printed nothing").into()),
        text => Ok(text.to_owned()),
    }
}
