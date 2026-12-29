//! The same as the policy's tests in memory, on repos that git made, with a bare origin
//! beside them: nothing reaches a network.

use std::process::Command;

use super::*;
use crate::{Seen, Unpushed, look};

const URL: &str = "git@example.com:n/mdma.git";

const LOOK: &str = "Before you push, look at what a session could have set that the push obeys: ";

/// A repo on develop with a first commit, and a bare `origin` beside it that has its
/// develop and master.
struct Repo {
    dir: tempfile::TempDir,
}

impl Repo {
    fn bare() -> Self {
        let repo = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        repo.sh("git init -q -b develop work && cd work && git commit -q --allow-empty -m first");
        repo
    }

    fn new() -> Self {
        let repo = Self::bare();
        repo.sh("git init -q --bare origin.git");
        repo.work(
            "git remote add origin ../origin.git && git branch master && \
             git push -q -u origin develop master",
        );
        // Where a real repo pushes; nothing here ever reaches it.
        repo.work(&format!("git remote set-url origin {URL}"));
        repo
    }

    /// A push to the bare origin beside it, as a push to its remote would leave the repo.
    fn push(&self, what: &str) {
        self.work(&format!(
            "git remote set-url origin ../origin.git && git push -q origin {what} && \
             git remote set-url origin {URL}"
        ));
    }

    /// The warning of its item: it has master +1 to push.
    fn warning(&self) -> Option<String> {
        self.work("git checkout -q master");
        self.commits(1);
        let item = self.seen().item(&self.path()).unwrap();
        assert_eq!(String::from(item.url), URL);
        item.warning.map(String::from)
    }

    fn sh(&self, script: &str) -> String {
        let output = Command::new("/bin/sh")
            .args(["-c", script])
            .current_dir(self.dir.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "n")
            .env("GIT_AUTHOR_EMAIL", "n@example.com")
            .env("GIT_COMMITTER_NAME", "n")
            .env("GIT_COMMITTER_EMAIL", "n@example.com")
            .output()
            .unwrap();
        assert!(output.status.success(), "{script}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn work(&self, script: &str) -> String {
        self.sh(&format!("cd work && {script}"))
    }

    /// `count` empty commits on the branch that is checked out.
    fn commits(&self, count: usize) {
        self.work(&format!(
            "for i in $(seq {count}); do git commit -q --allow-empty -m c$i; done"
        ));
    }

    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join("work")
    }

    fn seen(&self) -> Seen {
        look(&GitRefs::new(GitBox::unboxed()), &self.path(), None).unwrap()
    }

    fn deck(&self) -> Option<String> {
        self.seen().deck().map(String::from)
    }
}

#[test]
fn what_is_ahead_of_origin_is_counted_with_the_tags_and_the_command_that_pushes_it() {
    let repo = Repo::new();
    repo.commits(3);
    repo.work("git checkout -q master");
    repo.commits(1);
    repo.work("git tag -a -m release 0.69.1 && git tag 0.69.1-light");
    let seen = repo.seen();
    assert_eq!(
        seen.deck().map(String::from).as_deref(),
        Some("to push: develop +3, master +1, tag 0.69.1, tag 0.69.1-light")
    );
    let item = seen.item(&repo.path()).unwrap();
    assert_eq!(
        String::from(item.command),
        format!(
            "git -C {} push origin master 0.69.1 0.69.1-light",
            repo.path().display()
        )
    );
    assert_eq!(item.warning, None);
}

#[test]
fn a_branch_without_an_upstream_counts_against_the_same_name_on_origin() {
    let repo = Repo::new();
    repo.work("git branch --unset-upstream develop");
    repo.commits(2);
    assert_eq!(repo.deck().as_deref(), Some("to push: develop +2"));
}

#[test]
fn a_release_branch_that_origin_lacks_counts_against_all_of_origin_and_is_new() {
    let repo = Repo::new();
    repo.work("git checkout -q -b release/0.70");
    repo.commits(1);
    repo.work("git checkout -q -b feature/x");
    repo.commits(4);
    repo.work("git tag on-feature");
    assert_eq!(
        repo.deck().as_deref(),
        Some("to push: release/0.70 +1, new")
    );
}

#[test]
fn a_tag_on_a_pushed_commit_is_not_listed() {
    let repo = Repo::new();
    repo.work("git tag 0.69.0");
    assert_eq!(repo.deck(), None);
}

#[test]
fn once_origin_has_it_nothing_is_left() {
    let repo = Repo::new();
    repo.work("git checkout -q master");
    repo.commits(1);
    repo.work("git tag 0.69.1");
    let refs = GitRefs::new(GitBox::unboxed());
    let before = look(&refs, &repo.path(), None).unwrap();
    assert!(before.item(&repo.path()).is_some());
    repo.push("master 0.69.1");
    let after = look(&refs, &repo.path(), Some(&before)).unwrap();
    assert_eq!(after.deck(), None);
    assert_eq!(
        after.pushed_since(&before).map(String::from).as_deref(),
        Some("Pushed to origin: master, tag 0.69.1.")
    );
}

#[test]
fn an_upstream_on_another_remote_falls_back_to_the_same_name_on_origin() {
    let repo = Repo::new();
    repo.sh("git init -q --bare fork.git");
    repo.commits(2);
    repo.work("git remote add fork ../fork.git && git push -q -u fork develop");
    assert_eq!(repo.deck().as_deref(), Some("to push: develop +2"));
}

#[test]
fn a_repo_without_refs_of_its_remote_was_never_pushed() {
    let repo = Repo::bare();
    repo.sh("git init -q --bare origin.git");
    repo.work("git remote add origin ../origin.git");
    assert_eq!(
        repo.seen().unpushed,
        Unpushed::NeverPushed {
            remote: "origin".parse().unwrap()
        }
    );
}

#[test]
fn a_repo_without_a_remote_has_nowhere_to_push() {
    assert_eq!(Repo::bare().seen().unpushed, Unpushed::NoRemote);
}

#[test]
fn more_than_a_thousand_commits_are_a_thousand_or_more() {
    let repo = Repo::new();
    // fast-import makes them in one go.
    repo.work(
        "from=\"from $(git rev-parse develop)\"; \
         { for i in $(seq 1001); do \
             printf 'commit refs/heads/develop\\ncommitter n <n@example.com> 0 +0000\\ndata 0\\n%s\\n\\n' \"$from\"; \
             from=''; \
         done; } | git fast-import --quiet",
    );
    assert_eq!(
        repo.deck().as_deref(),
        Some("to push: develop +1000 or more")
    );
}

#[test]
fn a_name_that_could_do_harm_in_a_shell_is_refused() {
    let repo = Repo::new();
    repo.work("git checkout -q master");
    repo.commits(1);
    repo.work("git tag '$(x)'");
    let seen = repo.seen();
    assert_eq!(seen.refused(), [RefName::from("$(x)")]);
    let item = seen.item(&repo.path()).unwrap();
    assert!(String::from(item.command).ends_with("push origin master"));
}

#[test]
fn what_a_session_set_that_a_push_obeys_is_warned_of() {
    let repo = Repo::new();
    let hook = repo.path().join(".git/hooks/pre-push");
    std::fs::write(&hook, "#!/bin/sh\n").unwrap();
    repo.work(
        "git config core.sshCommand 'ssh -i x' && git config remote.origin.pushurl elsewhere",
    );
    assert_eq!(
        repo.warning(),
        Some(format!(
            "{LOOK}.git/hooks/pre-push, core.sshcommand in .git/config, remote.origin.pushurl in \
             .git/config."
        ))
    );
}

#[test]
fn a_plain_clone_is_no_warning() {
    let repo = Repo::new();
    repo.sh(&format!(
        "rm -rf work && git clone -q origin.git work && cd work && \
         git remote set-url origin {URL} && {{ git show-ref -q refs/heads/master || git branch -q master origin/master; }} && \
         git config gitflow.branch.master master && git config user.name n"
    ));
    // git's samples are there, if its templates have them, and run nothing.
    assert_eq!(repo.warning(), None);
}

#[test]
fn a_setting_that_isnt_known_harmless_is_warned_of() {
    let repo = Repo::new();
    repo.work("git config core.gitProxy x");
    assert_eq!(
        repo.warning(),
        Some(format!("{LOOK}core.gitproxy in .git/config."))
    );
}

#[test]
fn a_credential_helper_for_a_url_is_warned_of() {
    let repo = Repo::new();
    repo.work("git config credential.https://example.com.helper '!touch x'");
    assert_eq!(
        repo.warning(),
        Some(format!(
            "{LOOK}credential.https://example.com.helper in .git/config."
        ))
    );
}

#[test]
fn any_hook_but_gits_samples_is_warned_of() {
    let repo = Repo::new();
    let hooks = repo.path().join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(hooks.join("pre-push.sample"), "#!/bin/sh\n").unwrap();
    std::fs::write(hooks.join("reference-transaction"), "#!/bin/sh\n").unwrap();
    assert_eq!(
        repo.warning(),
        Some(format!("{LOOK}.git/hooks/reference-transaction."))
    );
}

#[test]
fn a_hooks_link_is_warned_of() {
    let repo = Repo::new();
    let hooks = repo.path().join(".git/hooks");
    let _ = std::fs::remove_dir_all(&hooks);
    std::os::unix::fs::symlink("/tmp", &hooks).unwrap();
    assert_eq!(repo.warning(), Some(format!("{LOOK}.git/hooks.")));
}

#[test]
fn a_local_url_or_another_transport_is_warned_of() {
    for url in [".", "ext::sh -c touch% x"] {
        let repo = Repo::new();
        repo.work(&format!("git remote set-url origin '{url}'"));
        repo.work("git checkout -q master");
        repo.commits(1);
        let item = repo.seen().item(&repo.path()).unwrap();
        assert_eq!(String::from(item.url), url);
        assert_eq!(
            item.warning.map(String::from),
            Some(format!(
                "{LOOK}origin's url {url}, which is neither ssh nor https."
            )),
        );
    }
}

#[test]
fn a_local_url_planted_before_the_real_one_is_warned_of_and_shown() {
    let repo = Repo::new();
    repo.work(&format!(
        "git config --unset-all remote.origin.url && \
         git config --add remote.origin.url ../origin.git && \
         git config --add remote.origin.url {URL}"
    ));
    repo.work("git checkout -q master");
    repo.commits(1);
    let item = repo.seen().item(&repo.path()).unwrap();
    assert_eq!(String::from(item.url), format!("../origin.git, {URL}"));
    assert_eq!(
        item.warning.map(String::from),
        Some(format!(
            "{LOOK}origin's 2 urls, to each of which a push goes: ../origin.git, {URL}, \
             origin's url ../origin.git, which is neither ssh nor https."
        ))
    );
}

#[test]
fn submodules_are_warned_of() {
    let repo = Repo::new();
    std::fs::create_dir(repo.path().join(".git/modules")).unwrap();
    assert_eq!(repo.warning(), Some(format!("{LOOK}.git/modules.")));
}

#[test]
fn the_remotes_name_keeps_its_case() {
    let repo = Repo::bare();
    repo.sh("git init -q --bare up.git");
    repo.work("git remote add Up ../up.git && git push -q Up develop");
    repo.commits(1);
    assert_eq!(repo.deck().as_deref(), Some("to push: develop +1"));
}
