//! Compiles `web/src/*.ts` with esbuild, one `.js` per file and no bundling, and
//! generates the asset table that `lib.rs` includes. Every file in `web/src` is served,
//! and the scripts in `web/src/vendor` that `VENDORED` names, as `vendor/<name>`, as they
//! are: only those are pinned by `just vendored`. The page's version is a hash of all of
//! them, so that a page that runs older code can tell; `index.html` carries it in place of
//! `{{version}}`, which is what is hashed.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// The vendored scripts that are served; each is pinned in the justfile's `marked_sha256`.
const VENDORED: &[&str] = &["marked.esm.js"];

fn main() {
    let src = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("web/src");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo::rerun-if-changed={}", src.display());

    let (scripts, others): (Vec<_>, Vec<_>) = files_in(&src)
        .into_iter()
        .partition(|f| has_extension(f, "ts"));
    let vendored = VENDORED.iter().map(|name| src.join("vendor").join(name));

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
    let mut version = Fnv::new();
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
    let assets: Vec<_> = assets.collect();
    for (name, file) in &assets {
        version.add(name.as_bytes());
        version.add(&fs::read(file).unwrap());
    }
    let version = version.hex();

    let mut table = String::from("&[\n");
    for (name, mut file) in assets {
        if name == "index.html" {
            file = with_version(&file, &out, &version);
        }
        writeln!(table, "({name:?}, include_str!({file:?})),").unwrap();
    }
    table.push(']');
    fs::write(out.join("assets.rs"), table).unwrap();
    fs::write(out.join("version.rs"), format!("{version:?}")).unwrap();
}

const VERSION_HOLE: &str = "{{version}}";

/// A copy of `index.html` in `out`, with the version in its one place for it.
fn with_version(index: &Path, out: &Path, version: &str) -> PathBuf {
    let html = fs::read_to_string(index).unwrap();
    assert_eq!(
        html.matches(VERSION_HOLE).count(),
        1,
        "index.html needs {VERSION_HOLE} once"
    );
    let file = out.join("index.html");
    fs::write(&file, html.replace(VERSION_HOLE, version)).unwrap();
    file
}

/// FNV-1a, 64 bits: enough to tell builds apart, with nothing to depend on.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    /// Each part with its length first, so that the parts can't run into each other.
    fn add(&mut self, part: &[u8]) {
        for byte in part.len().to_le_bytes().iter().chain(part) {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn hex(&self) -> String {
        format!("{:016x}", self.0)
    }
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
