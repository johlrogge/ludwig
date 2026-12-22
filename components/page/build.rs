//! Compiles `web/src/*.ts` with esbuild, one `.js` per file and no bundling, and
//! generates the asset table that `lib.rs` includes. Every file in `web/src` is served,
//! and the scripts in `web/src/vendor`, as `vendor/<name>`, as they are.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    let src = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("web/src");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo::rerun-if-changed={}", src.display());

    let (scripts, others): (Vec<_>, Vec<_>) = files_in(&src)
        .into_iter()
        .partition(|f| has_extension(f, "ts"));
    let vendored = files_in(&src.join("vendor"))
        .into_iter()
        .filter(|f| has_extension(f, "js"));

    let status = Command::new("esbuild")
        .args(&scripts)
        .args(["--format=esm", "--target=es2022", "--charset=utf8"])
        .arg(format!("--outdir={}", out.display()))
        .arg("--log-level=warning")
        .status()
        .unwrap_or_else(|e| panic!("cannot run esbuild ({e}): build inside `devenv shell`"));
    assert!(status.success(), "esbuild failed");

    let compiled = scripts
        .iter()
        .map(|f| out.join(f.file_name().unwrap()).with_extension("js"));
    let mut table = String::from("&[\n");
    let named = |prefix: &'static str| {
        move |file: PathBuf| {
            let name = file.file_name().unwrap().to_str().unwrap();
            (format!("{prefix}{name}"), file)
        }
    };
    let assets = others
        .into_iter()
        .chain(compiled)
        .map(named(""))
        .chain(vendored.map(named("vendor/")));
    for (name, file) in assets {
        writeln!(table, "({name:?}, include_str!({file:?})),").unwrap();
    }
    table.push(']');
    fs::write(out.join("assets.rs"), table).unwrap();
}

/// The files in a directory, sorted; not the directories in it.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    files
}

fn has_extension(file: &Path, extension: &str) -> bool {
    file.extension().is_some_and(|e| e == extension)
}
