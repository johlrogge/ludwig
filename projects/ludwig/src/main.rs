mod doors;
mod files;
mod guide;
mod hook;
mod inbox;
mod kept;
mod lan;
mod paths;
mod patience;
mod quote;
mod run;
mod seen;
mod serve;
mod sessions;
mod talk;
#[cfg(test)]
mod test_daemon;

use std::path::PathBuf;
use std::process::ExitCode;

use hicli::bpaf::pure;
use hicli::{App, Arg, app, command};
use issue::{DirFiles, Issue, Shelf};
use paths::Paths;
// Globs, because each command brings a hidden companion that `app!` needs.
use guide::*;
use hook::*;
use inbox::*;
use run::*;
use serve::*;
use sessions::*;
use talk::*;

struct Ctx {
    issues_dir: PathBuf,
    paths: Paths,
}

/// Include issues that are done or dropped
#[derive(Debug, Clone, Arg)]
#[arg(long = "all")]
struct IncludeDone(bool);

/// List the local issues in ./issues
#[command]
fn issues(include_done: IncludeDone, ctx: &Ctx) -> Result<(), Box<dyn std::error::Error>> {
    match issue::read(&DirFiles, &ctx.issues_dir) {
        Shelf::Read(issues) => {
            print!("{}", render(&issues, include_done.0));
            Ok(())
        }
        Shelf::NoDir => Err("there is no issues directory here".into()),
        Shelf::Bad(problem) => Err(problem.into()),
    }
}

fn render(issues: &[Issue], include_done: bool) -> String {
    issues
        .iter()
        .filter(|issue| include_done || !issue.status.is_closed())
        .map(|issue| format!("{} {:5} {}\n", issue.number, issue.status, issue.title))
        .collect()
}

fn app() -> App<(), Ctx> {
    app! { globals: pure(()), commands: [guide, hook, say, doing, ask, show, blocked, unblocked, answer, run, inbox, reply, start, join, stop, serve, issues] }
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
            (
                "0003-old.md",
                "---\nstatus: dropped\nwhy: stale\n---\n# Old\n",
            ),
        ])
        .unwrap()
    }

    #[test]
    fn done_and_dropped_issues_are_listed_only_on_request() {
        assert_eq!(render(&sample(), false), "#2 open  Hooks\n");
        assert_eq!(
            render(&sample(), true),
            "#1 done  Bus\n#2 open  Hooks\n#3 dropped Old\n"
        );
    }

    #[test]
    fn the_command_line_parses() {
        assert!(app().parse(cli! { issues }).is_ok());
        assert!(app().parse(cli! { hook }).is_ok());
        assert!(app().parse(cli! { guide --session a }).is_ok());
        assert!(
            app()
                .parse(cli! { doing --session a "Writing the guide" })
                .is_ok()
        );
        assert!(app().parse(cli! { doing --session a --issue 47 }).is_ok());
        assert!(
            app()
                .parse(cli! { doing --session a --issue "#47" --agent minion "Testing" })
                .is_ok()
        );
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
