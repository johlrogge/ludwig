mod doors;
mod files;
mod inbox;
mod paths;
mod quote;
mod serve;
mod sessions;
mod talk;

use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hicli::bpaf::pure;
use hicli::{App, Arg, app, command};
use issue::{Issue, Status};
use paths::Paths;
// Globs, because each command brings a hidden companion that `app!` needs.
use inbox::*;
use serve::*;
use sessions::*;
use talk::*;

struct Ctx {
    issues_dir: PathBuf,
    paths: Paths,
}

/// Include issues that are done
#[derive(Debug, Clone, Arg)]
#[arg(long = "all")]
struct IncludeDone(bool);

/// List the local issues in ./issues
#[command]
fn issues(include_done: IncludeDone, ctx: &Ctx) -> Result<(), Box<dyn std::error::Error>> {
    let issues = issue::parse_all(read_issue_files(&ctx.issues_dir)?)?;
    print!("{}", render(&issues, include_done.0));
    Ok(())
}

fn render(issues: &[Issue], include_done: bool) -> String {
    issues
        .iter()
        .filter(|issue| include_done || issue.status != Status::Done)
        .map(|issue| format!("{} {:5} {}\n", issue.number, issue.status, issue.title))
        .collect()
}

/// Every Markdown file in the directory except its README, as (file name, text).
fn read_issue_files(dir: &Path) -> io::Result<Vec<(String, String)>> {
    let in_dir = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", dir.display()));
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(in_dir)? {
        let entry = entry.map_err(in_dir)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".md") && name != "README.md" {
            files.push((name, std::fs::read_to_string(entry.path()).map_err(in_dir)?));
        }
    }
    Ok(files)
}

fn app() -> App<(), Ctx> {
    app! { globals: pure(()), commands: [say, ask, show, answer, inbox, reply, start, join, stop, serve, issues] }
        .about("ludwig: coordinate Claude Code work across repos")
        .version(env!("CARGO_PKG_VERSION"))
}

fn main() -> ExitCode {
    app().run(|()| {
        Ok(Ctx {
            issues_dir: PathBuf::from("issues"),
            paths: Paths::from_env(|name| std::env::var_os(name)),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hicli::cli;

    fn sample() -> Vec<Issue> {
        issue::parse_all([
            ("0001-bus.md", "---\nstatus: done\n---\n# Bus\n"),
            ("0002-hooks.md", "---\nstatus: open\n---\n# Hooks\n"),
        ])
        .unwrap()
    }

    #[test]
    fn done_issues_are_listed_only_on_request() {
        assert_eq!(render(&sample(), false), "#2 open  Hooks\n");
        assert_eq!(render(&sample(), true), "#1 done  Bus\n#2 open  Hooks\n");
    }

    #[test]
    fn the_command_line_parses() {
        assert!(app().parse(cli! { issues }).is_ok());
        assert!(app().parse(cli! { issues --all }).is_ok());
        assert!(app().parse(cli! { serve --port 6000 }).is_ok());
        assert!(app().parse(cli! { answer --session a 3 --no-wait }).is_ok());
        assert!(
            app()
                .parse(cli! { say --session a "Building the page" })
                .is_ok()
        );
        assert!(
            app()
                .parse(cli! { ask --session a --no-wait --file "a.md" --file "b.png" "Merge?" })
                .is_ok()
        );
        assert!(
            app()
                .parse(cli! { ask --session a --to utsikt "Which port?" })
                .is_ok()
        );
        assert!(
            app()
                .parse(cli! { say --session a --to utsikt "Hi" })
                .is_ok()
        );
        assert!(app().parse(cli! { inbox --session a --no-wait }).is_ok());
        assert!(app().parse(cli! { inbox --session a --open }).is_ok());
        assert!(app().parse(cli! { inbox --session a --save 7 }).is_ok());
        assert!(app().parse(cli! { reply --session a 3 "5839" }).is_ok());
        assert!(app().parse(cli! { start utsikt }).is_ok());
        assert!(app().parse(cli! { start utsikt --resume }).is_ok());
        assert!(app().parse(cli! { join utsikt }).is_ok());
        assert!(app().parse(cli! { stop utsikt }).is_ok());
        assert!(app().parse(cli! { stop utsikt --yes }).is_ok());
        assert!(app().parse(cli! { start "../utsikt" }).is_err());
        assert!(
            app()
                .parse(cli! { show --session a --note "Look" "a.md" "b.png" })
                .is_ok()
        );
    }
}
