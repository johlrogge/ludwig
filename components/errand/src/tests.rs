use std::fs;
use std::path::Path;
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

fn job(program: &str, args: &[&str], env: Vec<(EnvName, Secret)>) -> Job {
    Job {
        program: program.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
        env,
        tools: vec![],
        work: None,
        limit: LIMIT,
    }
}

fn var(name: &str) -> EnvName {
    name.parse().unwrap()
}

fn run(errands: &impl Errands, name: &str, bytes: &[u8]) -> Result<Ran, ErrandError> {
    let env = vec![(var(name), secret(bytes))];
    errands.run(job("/usr/bin/gh", &["api", "user"], env))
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
    let [(name, given)] = &asked.env[..] else {
        panic!("one secret");
    };
    assert_eq!((name.as_str(), given.bytes()), ("GH_TOKEN", SECRET));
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
fn a_secret_that_no_environment_can_hold_is_not_run() {
    let both = |first: &[u8], second: &[u8]| {
        vec![
            (var("GH_TOKEN"), secret(first)),
            (var("OS_PASSWORD"), secret(second)),
        ]
    };
    for (env, why) in [
        (
            both(SECRET, b"ok\0"),
            "the secret for OS_PASSWORD holds a NUL byte",
        ),
        (both(b"", SECRET), "the secret for GH_TOKEN is empty"),
        (vec![], "the command has no secret"),
        (
            vec![(var("A"), secret(b"1")), (var("A"), secret(b"2"))],
            "A is given twice",
        ),
    ] {
        let errands = printing(b"ok");
        let error = errands.run(job("/usr/bin/gh", &[], env)).unwrap_err();
        assert!(
            matches!(&error, ErrandError::NotRun(shown) if shown.starts_with(why)),
            "{error}"
        );
        hidden(&error);
        assert!(errands.asked().is_empty(), "{why}");
    }
}

#[test]
fn output_that_holds_any_of_its_secrets_is_withheld() {
    let env = || {
        vec![
            (var("OS_USERNAME"), secret(b"presemble-ci")),
            (var("OS_PASSWORD"), secret(SECRET)),
        ]
    };
    for printed in [&b"user presemble-ci"[..], SECRET] {
        let errands = printing(printed);
        let error = errands.run(job("/usr/bin/just", &[], env())).unwrap_err();
        assert_eq!(error, ErrandError::Withheld);
    }
    let errands = printing(b"Plan: 1 to add");
    let ran = errands.run(job("/usr/bin/just", &[], env())).unwrap();
    assert_eq!(ran.output, b"Plan: 1 to add");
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
    let args: Vec<&str> = ["-c", script]
        .into_iter()
        .chain(args.iter().copied())
        .collect();
    let env = vec![(var("GH_TOKEN"), secret(SECRET))];
    boxed().run(Job {
        limit,
        ..job("/usr/bin/sh", &args, env)
    })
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
    let env = vec![(var("GH_TOKEN"), secret(SECRET))];
    let printed = boxed().run(job("/usr/bin/env", &[], env));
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
        let env = vec![(var("GH_TOKEN"), secret(SECRET))];
        let program = program.to_str().unwrap();
        let ran = boxed().run(job(program, args, env));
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

#[test]
#[ignore = "runs a real box"]
fn a_real_box_works_on_its_files_read_only_and_keeps_its_state() {
    let root = tempfile::tempdir().unwrap();
    let files = root.path().join("export");
    fs::create_dir_all(files.join("infra")).unwrap();
    fs::write(files.join("justfile"), "plan:\n").unwrap();
    let kept = root.path().join("state/presemble/infra-plan");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let tar = program::on_path("tar", &path).unwrap();
    let tar = program::unchanging(&tar).unwrap();
    let script = r#"cat justfile
        { echo edited > justfile; } 2>/dev/null && echo "wrote the files"
        echo run >> infra/.state/log && cat infra/.state/log
        echo "$PATH""#;
    let job = || Job {
        tools: vec![tar.clone()],
        work: Some(Work {
            dir: files.clone(),
            state: Some(State {
                at: "infra/.state".parse().unwrap(),
                kept: kept.clone(),
            }),
        }),
        ..job(
            "/usr/bin/sh",
            &["-c", script],
            vec![(var("GH_TOKEN"), secret(SECRET))],
        )
    };
    boxed().run(job()).unwrap();
    let ran = boxed().run(job()).unwrap();
    let output = String::from_utf8(ran.output).unwrap();
    let sh = program::unchanging(Path::new("/usr/bin/sh")).unwrap();
    let dirs = [sh.parent().unwrap(), tar.parent().unwrap()];
    let expected = format!(
        "plan:\nrun\nrun\n{}\n",
        std::env::join_paths(dirs).unwrap().display()
    );
    assert_eq!(output, expected);
    assert_eq!(
        fs::read_to_string(files.join("justfile")).unwrap(),
        "plan:\n"
    );
    assert_eq!(fs::read_to_string(kept.join("log")).unwrap(), "run\nrun\n");
}
