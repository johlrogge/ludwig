use std::fs;
use std::thread;

use super::*;

const SECRET: &[u8] = b"ghp_Xy7s3cr3tT0ken";
const LIMIT: Duration = Duration::from_secs(60);

fn secret(bytes: &[u8]) -> Secret {
    Secret::new(Zeroizing::new(bytes.to_vec()))
}

fn printing(output: &[u8]) -> MemoryErrands {
    MemoryErrands::default().then(Ok((0, output.to_vec())))
}

fn run(errands: &impl Errands, var: &str, bytes: &[u8]) -> Result<Ran, ErrandError> {
    let args = ["api".to_owned(), "user".to_owned()];
    errands.run(Path::new("/usr/bin/gh"), &args, var, secret(bytes), LIMIT)
}

/// Neither shown nor in a debug print.
fn hidden(error: &ErrandError) {
    let shown = [error.to_string(), format!("{error:?}")];
    let secret = String::from_utf8_lossy(SECRET);
    assert!(
        shown.iter().all(|shown| !shown.contains(&*secret)),
        "{shown:?}"
    );
}

#[test]
fn what_the_command_printed_comes_back_with_its_exit() {
    let errands = MemoryErrands::default().then(Ok((3, b"{\"login\":\"n\"}\n".to_vec())));
    let ran = run(&errands, "GH_TOKEN", SECRET).unwrap();
    let expected = Ran {
        exit: 3,
        output: b"{\"login\":\"n\"}\n".to_vec(),
        truncated: false,
    };
    assert_eq!(ran, expected);
    let [asked] = &errands.asked()[..] else {
        panic!("asked once");
    };
    assert_eq!(asked.program, Path::new("/usr/bin/gh"));
    assert_eq!(asked.args, ["api", "user"]);
    assert_eq!(asked.var, "GH_TOKEN");
    assert_eq!(asked.secret.bytes(), SECRET);
    assert!(!format!("{asked:?}").contains("Xy7s3cr3t"));
    let error = run(&errands, "GH_TOKEN", SECRET).unwrap_err();
    assert_eq!(error, ErrandError::NotRun("nothing scripted".into()));
}

#[test]
fn output_that_holds_the_secret_is_withheld_whole() {
    use base64::Engine;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    let hex: String = SECRET.iter().map(|b| format!("{b:02x}")).collect();
    let encodings = [
        SECRET.to_vec(),
        [&b"Authorization: Bearer "[..], SECRET, b"\n"].concat(),
        format!("x:{}", STANDARD.encode([b"1", SECRET].concat())).into_bytes(),
        URL_SAFE_NO_PAD
            .encode([b"12", SECRET].concat())
            .into_bytes(),
        hex.clone().into_bytes(),
        hex.to_uppercase().into_bytes(),
        b"ghp%5FXy7s3cr3tT0ken".to_vec(),
    ];
    for output in encodings {
        let errands = printing(&output);
        let error = run(&errands, "GH_TOKEN", SECRET).unwrap_err();
        assert_eq!(
            error,
            ErrandError::Withheld,
            "{}",
            String::from_utf8_lossy(&output)
        );
        hidden(&error);
    }
    let failed = MemoryErrands::default().then(Ok((1, [b"bad token ", SECRET].concat())));
    let error = run(&failed, "GH_TOKEN", SECRET).unwrap_err();
    assert_eq!(error, ErrandError::Withheld, "a failure too");
}

#[test]
fn a_secret_that_the_cap_splits_is_withheld() {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    let hex: String = SECRET.iter().map(|b| format!("{b:02x}")).collect();
    let encodings = [
        SECRET.to_vec(),
        hex.into_bytes(),
        STANDARD.encode(SECRET).into_bytes(),
        b"ghp%5FXy7s3cr3tT0ken".to_vec(),
    ];
    for form in encodings {
        for into in [1, form.len() / 2, form.len() - 1] {
            let output = [vec![b'a'; CAP - into], form.clone(), vec![b'a'; 100]].concat();
            let errands = printing(&output);
            let error = run(&errands, "GH_TOKEN", SECRET).unwrap_err();
            assert_eq!(error, ErrandError::Withheld, "{into} bytes before the cap");
        }
    }
}

#[test]
fn cut_output_is_withheld_as_unchecked_when_the_secret_is_too_long_to_check() {
    // 6 bytes for each of the secret's, and 4, fit in the margin up to 10922 bytes.
    let long = vec![b'k'; MARGIN / 6 + 1];
    let errands = printing(&vec![b'a'; CAP + 10]);
    let error = run(&errands, "GH_TOKEN", &long).unwrap_err();
    assert_eq!(error, ErrandError::Unchecked);
    let why = "its output passed 1 MiB, and the secret is too long to check across the cut, \
               so the output is withheld";
    assert_eq!(error.to_string(), why);
    let whole = printing(&vec![b'a'; CAP]);
    assert!(
        run(&whole, "GH_TOKEN", &long).is_ok(),
        "output that wasn't cut is checked"
    );
    let short = &long[..MARGIN / 6];
    let errands = printing(&vec![b'a'; CAP + 10]);
    assert!(
        run(&errands, "GH_TOKEN", short).is_ok(),
        "the longest that can be checked"
    );
}

#[test]
fn output_is_cut_at_the_cap() {
    let errands = printing(&vec![b'a'; CAP + 10]);
    let ran = run(&errands, "GH_TOKEN", SECRET).unwrap();
    assert!(ran.truncated);
    assert_eq!(ran.output.len(), CAP);
    let errands = printing(&vec![b'a'; CAP]);
    assert!(!run(&errands, "GH_TOKEN", SECRET).unwrap().truncated);
}

#[test]
fn a_secret_or_variable_that_no_environment_can_hold_is_not_run() {
    for (var, bytes) in [
        ("GH_TOKEN", &b"ghp_Xy7s3cr3tT0ken\0"[..]),
        ("GH_TOKEN", b""),
        ("", SECRET),
        ("GH=TOKEN", SECRET),
        ("GH TOKEN", SECRET),
        ("1TOKEN", SECRET),
        ("PATH", SECRET),
        ("HOME", SECRET),
        ("LANG", SECRET),
        ("BASH_ENV", SECRET),
        ("LD_PRELOAD", SECRET),
        ("gh_token", SECRET),
    ] {
        let errands = printing(b"ok");
        let error = run(&errands, var, bytes).unwrap_err();
        assert!(matches!(error, ErrandError::NotRun(_)), "{var:?}: {error}");
        hidden(&error);
        assert!(errands.asked().is_empty(), "{var:?}");
    }
}

#[test]
fn no_error_holds_the_secret() {
    for error in [
        ErrandError::TimedOut,
        ErrandError::Withheld,
        ErrandError::NotRun("x".into()),
    ] {
        hidden(&error);
        let errands = MemoryErrands::default().then(Err(error.clone()));
        assert_eq!(run(&errands, "GH_TOKEN", SECRET).unwrap_err(), error);
    }
    let tools = Tools::find(OsStr::new("/no/such/directory"));
    let error = run(&BoxedErrands::new(tools), "GH_TOKEN", SECRET).unwrap_err();
    assert_eq!(
        error,
        ErrandError::NotRun("pasta is not on the PATH of the ludwig daemon".into())
    );
    hidden(&error);
}

/// These need bubblewrap, pasta and nft on the `PATH`, as in the devenv shell, and run a
/// real box.
fn boxed() -> BoxedErrands {
    let path = std::env::var_os("PATH").unwrap_or_default();
    BoxedErrands::new(Tools::find(&path))
}

fn shell(script: &str, args: &[&str], limit: Duration) -> Result<Ran, ErrandError> {
    let args: Vec<String> = ["-c", script]
        .iter()
        .chain(args)
        .map(|a| a.to_string())
        .collect();
    boxed().run(
        Path::new("/usr/bin/sh"),
        &args,
        "GH_TOKEN",
        secret(SECRET),
        limit,
    )
}

#[test]
#[ignore = "runs a real box"]
fn a_real_box_has_four_variables_and_the_secret_in_none_of_its_arguments() {
    // What the shell itself was given, before it adds its own.
    let script = r#"tr '\0' '\n' < /proc/$$/environ | cut -d= -f1 | sort
        echo "PATH=$PATH HOME=$HOME LANG=$LANG"
        echo "${#GH_TOKEN}"
        printenv GH_TOKEN > /tmp/secret
        cat /proc/[0-9]*/cmdline | grep -c -F -f /tmp/secret"#;
    let ran = shell(script, &[], LIMIT).unwrap();
    let output = String::from_utf8(ran.output).unwrap();
    let path = program::unchanging(Path::new("/usr/bin/sh")).unwrap();
    let path = path.parent().unwrap().display();
    let expected =
        format!("GH_TOKEN\nHOME\nLANG\nPATH\nPATH={path} HOME=/home/errand LANG=C.UTF-8\n18\n0\n");
    assert_eq!(output, expected);
    let printed = boxed().run(
        Path::new("/usr/bin/env"),
        &[],
        "GH_TOKEN",
        secret(SECRET),
        LIMIT,
    );
    assert_eq!(printed.unwrap_err(), ErrandError::Withheld);
}

/// coreutils in Nix is one program that is each of its commands by the name it is called
/// by: the list's programs are found on the daemon's PATH as the devenv shell has it.
#[test]
#[ignore = "runs a real box"]
fn a_real_box_runs_a_program_by_the_name_it_was_found_by() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    for (name, args, expected) in [
        ("echo", &["probe", "7"][..], "probe 7\n"),
        ("printf", &["%s", "x"], "x"),
    ] {
        let found = program::on_path(name, &path).unwrap();
        let program = program::unchanging(&found).unwrap();
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let ran = boxed().run(&program, &args, "GH_TOKEN", secret(SECRET), LIMIT);
        let ran = ran.unwrap();
        assert_eq!(
            (ran.exit, &ran.output[..]),
            (0, expected.as_bytes()),
            "{name}"
        );
    }
}

#[test]
#[ignore = "runs a real box"]
fn a_real_box_sees_nothing_of_the_operator() {
    let home = std::env::var("HOME").unwrap();
    let repo = env!("CARGO_MANIFEST_DIR");
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or("/run/user".into());
    let script = r#"for d in "$0" "$@" /nix/var/nix/daemon-socket /run/dbus; do
            test -e "$d" && echo "sees $d"
        done
        ls -A /home "$HOME" .
        env | grep -c -e SSH_AUTH_SOCK -e DBUS -e XDG_RUNTIME_DIR"#;
    let ran = shell(script, &[&home, repo, &runtime], LIMIT).unwrap();
    let output = String::from_utf8(ran.output).unwrap();
    assert_eq!(output, ".:\n\n/home:\nerrand\n\n/home/errand:\n0\n");
}

#[test]
#[ignore = "runs a real box"]
fn a_real_box_that_takes_too_long_is_killed_whole() {
    const MARK: &str = "4242.4242";
    let started = std::time::Instant::now();
    let error = shell(
        "sleep \"$0\" & sleep \"$0\"",
        &[MARK],
        Duration::from_secs(1),
    );
    assert_eq!(error.unwrap_err(), ErrandError::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(10));
    let left = || {
        let processes = fs::read_dir("/proc").unwrap().flatten();
        let lines = processes.filter_map(|entry| fs::read(entry.path().join("cmdline")).ok());
        let mark = MARK.as_bytes();
        lines
            .filter(|line| line.windows(mark.len()).any(|part| part == mark))
            .count()
    };
    for _ in 0..100 {
        if left() == 0 {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("{} processes of the box are left", left());
}
