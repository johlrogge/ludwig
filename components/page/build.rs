//! Compiles `web/src/*.ts` with esbuild, one `.js` per file and no bundling, and
//! generates the asset table that `lib.rs` includes. Everything in `web/src` is served.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    let src = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("web/src");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo::rerun-if-changed={}", src.display());

    let mut files: Vec<PathBuf> = fs::read_dir(&src)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    let (scripts, others): (Vec<_>, Vec<_>) = files
        .into_iter()
        .partition(|f| f.extension().is_some_and(|e| e == "ts"));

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
    for file in others.into_iter().chain(compiled) {
        let name = file.file_name().unwrap().to_str().unwrap();
        writeln!(table, "({name:?}, include_str!({file:?})),").unwrap();
    }
    table.push(']');
    fs::write(out.join("assets.rs"), table).unwrap();
}
