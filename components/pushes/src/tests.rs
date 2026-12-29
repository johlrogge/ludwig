use super::*;

const REPO: &str = "/projects/mdma";

fn repo() -> &'static Path {
    Path::new(REPO)
}

/// A repo whose develop and master are on origin at one commit.
fn pushed() -> (MemoryRefs, Oid) {
    let refs = MemoryRefs::default();
    let base = refs.commit(repo(), &[]);
    refs.remote(repo(), "origin");
    for branch in ["develop", "master"] {
        let upstream = Some(RefName(format!("refs/remotes/origin/{branch}")));
        refs.head(repo(), branch, &base, upstream);
        refs.tracking(repo(), format!("origin/{branch}"), &base);
    }
    (refs, base)
}

fn seen(refs: &MemoryRefs) -> Seen {
    look(refs, repo(), None).unwrap()
}

fn deck(refs: &MemoryRefs) -> Option<String> {
    seen(refs).deck().map(String::from)
}

#[test]
fn what_is_ahead_of_origin_is_counted_with_the_tags_and_the_command_that_pushes_it() {
    let (refs, base) = pushed();
    let develop = refs.commits(repo(), &base, Commits(3));
    let master = refs.commit(repo(), &[&base]);
    refs.head(
        repo(),
        "develop",
        &develop,
        Some("refs/remotes/origin/develop".into()),
    );
    refs.head(
        repo(),
        "master",
        &master,
        Some("refs/remotes/origin/master".into()),
    );
    refs.tag(repo(), "0.69.1", &master);
    let seen = seen(&refs);
    assert_eq!(
        seen.deck().map(String::from).as_deref(),
        Some("to push: develop +3, master +1, tag 0.69.1")
    );
    let item = seen.item(Path::new("/projects/my mdma")).unwrap();
    assert_eq!(
        String::from(item.text),
        "To push to origin: master +1, tag 0.69.1"
    );
    assert_eq!(
        String::from(item.command),
        "git -C '/projects/my mdma' push origin master 0.69.1"
    );
    assert_eq!(item.warning, None);
}

#[test]
fn a_branch_without_an_upstream_counts_against_the_same_name_on_origin() {
    let (refs, base) = pushed();
    let develop = refs.commits(repo(), &base, Commits(2));
    refs.head(repo(), "develop", &develop, None);
    assert_eq!(deck(&refs).as_deref(), Some("to push: develop +2"));
}

#[test]
fn a_release_branch_that_origin_lacks_counts_against_all_of_origin_and_is_new() {
    let (refs, base) = pushed();
    let ahead = refs.commits(repo(), &base, Commits(2));
    refs.tracking(repo(), "origin/feature/x", &ahead);
    let release = refs.commits(repo(), &ahead, Commits(1));
    refs.head(repo(), "release/0.70", &release, None);
    assert_eq!(
        deck(&refs).as_deref(),
        Some("to push: release/0.70 +1, new")
    );
    let item = seen(&refs).item(repo()).unwrap();
    assert_eq!(
        String::from(item.command),
        "git -C /projects/mdma push origin release/0.70"
    );
}

#[test]
fn a_feature_branch_is_none_of_ludwigs_business() {
    let (refs, base) = pushed();
    let feature = refs.commits(repo(), &base, Commits(4));
    refs.head(repo(), "feature/pushes", &feature, None);
    assert_eq!(deck(&refs), None);
    assert_eq!(seen(&refs).item(repo()), None);
}

#[test]
fn a_tag_on_a_pushed_or_a_feature_only_commit_is_not_listed() {
    let (refs, base) = pushed();
    refs.tag(repo(), "0.69.0", &base);
    let feature = refs.commit(repo(), &[&base]);
    refs.head(repo(), "feature/x", &feature, None);
    refs.tag(repo(), "0.70.0-rc", &feature);
    assert_eq!(deck(&refs), None);
}

#[test]
fn once_origin_has_it_nothing_is_left_and_what_was_pushed_is_said() {
    let (refs, base) = pushed();
    let develop = refs.commits(repo(), &base, Commits(3));
    let master = refs.commit(repo(), &[&base]);
    refs.head(repo(), "develop", &develop, None);
    refs.head(repo(), "master", &master, None);
    refs.tag(repo(), "0.69.1", &master);
    let before = seen(&refs);
    refs.tracking(repo(), "origin/develop", &develop);
    refs.tracking(repo(), "origin/master", &master);
    let after = look(&refs, repo(), Some(&before)).unwrap();
    assert_eq!(after.deck(), None);
    assert_eq!(after.item(repo()), None);
    assert_eq!(
        after.pushed_since(&before).map(String::from).as_deref(),
        Some("Pushed to origin: develop, master, tag 0.69.1.")
    );
    let again = look(&refs, repo(), Some(&after)).unwrap();
    assert_eq!(again.pushed_since(&after), None, "nothing new was pushed");
}

#[test]
fn a_branch_deleted_here_was_not_pushed() {
    let (refs, base) = pushed();
    let release = refs.commit(repo(), &[&base]);
    refs.head(repo(), "release/0.70", &release, None);
    let before = seen(&refs);
    refs.delete_head(repo(), "release/0.70");
    assert_eq!(seen(&refs).pushed_since(&before), None);
}

#[test]
fn an_upstream_on_another_remote_falls_back_to_the_same_name_on_origin() {
    let (refs, base) = pushed();
    refs.remote(repo(), "fork");
    let develop = refs.commits(repo(), &base, Commits(2));
    refs.tracking(repo(), "fork/develop", &develop);
    refs.head(
        repo(),
        "develop",
        &develop,
        Some("refs/remotes/fork/develop".into()),
    );
    assert_eq!(deck(&refs).as_deref(), Some("to push: develop +2"));
}

#[test]
fn the_only_remote_is_the_one_when_there_is_no_origin() {
    let refs = MemoryRefs::default();
    let base = refs.commit(repo(), &[]);
    refs.remote(repo(), "github");
    refs.tracking(repo(), "github/develop", &base);
    let develop = refs.commit(repo(), &[&base]);
    refs.head(repo(), "develop", &develop, None);
    refs.head(repo(), "main", &develop, None);
    let item = seen(&refs).item(repo()).unwrap();
    assert_eq!(String::from(item.text), "To push to github: main +1, new");
}

#[test]
fn a_repo_without_refs_of_its_remote_was_never_pushed() {
    let refs = MemoryRefs::default();
    let base = refs.commit(repo(), &[]);
    refs.remote(repo(), "origin");
    refs.head(repo(), "develop", &base, None);
    let seen = seen(&refs);
    assert_eq!(
        seen.unpushed,
        Unpushed::NeverPushed {
            remote: "origin".parse().unwrap()
        }
    );
    assert_eq!(
        seen.deck().map(String::from).as_deref(),
        Some("never pushed to origin")
    );
    assert_eq!(seen.item(repo()), None, "no waiting item for it");
}

#[test]
fn a_repo_without_a_remote_has_nowhere_to_push() {
    let refs = MemoryRefs::default();
    let base = refs.commit(repo(), &[]);
    refs.head(repo(), "develop", &base, None);
    assert_eq!(seen(&refs).unpushed, Unpushed::NoRemote);
    assert_eq!(deck(&refs).as_deref(), Some("no remote to push to"));
}

#[test]
fn several_remotes_without_origin_are_none_to_pick() {
    let refs = MemoryRefs::default();
    let base = refs.commit(repo(), &[]);
    refs.remote(repo(), "a").remote(repo(), "b");
    refs.head(repo(), "develop", &base, None);
    assert_eq!(seen(&refs).unpushed, Unpushed::NoRemote);
}

#[test]
fn more_than_a_thousand_commits_are_a_thousand_or_more() {
    let (refs, base) = pushed();
    let develop = refs.commits(repo(), &base, Commits(1001));
    refs.head(repo(), "develop", &develop, None);
    assert_eq!(
        deck(&refs).as_deref(),
        Some("to push: develop +1000 or more")
    );
    let exact = refs.commits(repo(), &base, Commits(999));
    refs.head(repo(), "develop", &exact, None);
    assert_eq!(deck(&refs).as_deref(), Some("to push: develop +999"));
}

#[test]
fn the_same_refs_again_walk_no_commits() {
    let (refs, base) = pushed();
    let master = refs.commit(repo(), &[&base]);
    refs.head(repo(), "master", &master, None);
    let first = seen(&refs);
    let walked = refs.calls();
    assert!(walked.count.0 > 0 && walked.tags.0 > 0);
    let again = look(&refs, repo(), Some(&first)).unwrap();
    assert_eq!(again, first);
    let calls = refs.calls();
    assert_eq!((calls.count, calls.tags), (walked.count, walked.tags));
    assert_eq!(calls.list.0, walked.list.0 + 1, "the refs are listed again");
}

#[test]
fn a_name_that_could_do_harm_in_a_shell_is_refused_never_put_in_the_command() {
    let (refs, base) = pushed();
    let master = refs.commit(repo(), &[&base]);
    refs.head(repo(), "master", &master, None);
    refs.tag(repo(), "$(x)", &master);
    refs.head(repo(), "release/`y`", &master, None);
    let seen = seen(&refs);
    assert_eq!(
        seen.refused(),
        [RefName::from("release/`y`"), "$(x)".into()]
    );
    let item = seen.item(repo()).unwrap();
    assert_eq!(
        String::from(item.command),
        "git -C /projects/mdma push origin master"
    );
    assert!(!String::from(item.text).contains("$(x)"));
}

/// mdma with master +1 to push: the warning of its item, if any.
fn warning(refs: &MemoryRefs, base: &Oid) -> Option<String> {
    let master = refs.commit(repo(), &[base]);
    refs.head(repo(), "master", &master, None);
    seen(refs).item(repo()).unwrap().warning.map(String::from)
}

const LOOK: &str = "Before you push, look at what a session could have set that the push obeys: ";

#[test]
fn what_stands_out_in_git_is_warned_of() {
    let (refs, base) = pushed();
    refs.file(repo(), "hooks/pre-push");
    refs.setting(repo(), "core.sshcommand", "ssh -i x");
    assert_eq!(
        warning(&refs, &base),
        Some(format!(
            "{LOOK}.git/hooks/pre-push, core.sshcommand in .git/config."
        ))
    );
}

#[test]
fn settings_that_only_git_init_clone_and_flow_write_are_no_warning() {
    let (refs, base) = pushed();
    for (key, value) in [
        ("core.repositoryformatversion", "0"),
        ("core.filemode", "true"),
        ("core.bare", "false"),
        ("core.logallrefupdates", "true"),
        ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
        ("branch.develop.remote", "origin"),
        ("branch.develop.merge", "refs/heads/develop"),
        ("gitflow.branch.master", "master"),
        ("gitflow.prefix.feature", "feature/"),
        ("user.name", "n"),
    ] {
        refs.setting(repo(), key, value);
    }
    assert_eq!(warning(&refs, &base), None);
}

#[test]
fn any_other_setting_is_warned_of_by_its_key() {
    let (refs, base) = pushed();
    refs.setting(repo(), "credential.https://example.com.helper", "!sh");
    refs.setting(repo(), "core.gitproxy", "x");
    assert_eq!(
        warning(&refs, &base),
        Some(format!(
            "{LOOK}credential.https://example.com.helper in .git/config, core.gitproxy in \
             .git/config."
        ))
    );
}

#[test]
fn the_item_says_where_the_push_goes_and_warns_unless_by_ssh_or_https() {
    for (url, shown, plain) in [
        (
            "git@github.com:n/mdma.git",
            "git@github.com:n/mdma.git",
            true,
        ),
        ("ssh://git@host/mdma", "ssh://git@host/mdma", true),
        (
            "https://github.com/n/mdma",
            "https://github.com/n/mdma",
            true,
        ),
        (
            "https://n:token@github.com/n/mdma",
            "https://…@github.com/n/mdma",
            true,
        ),
        (".", ".", false),
        ("/srv/mdma.git", "/srv/mdma.git", false),
        ("ext::sh -c x", "ext::sh -c x", false),
        ("file:///srv/mdma", "file:///srv/mdma", false),
        (
            "ssh://-oProxyCommand=x/y",
            "ssh://-oProxyCommand=x/y",
            false,
        ),
        ("git@-x:y", "git@-x:y", false),
        ("-oFoo@host:path", "-oFoo@host:path", false),
        ("ssh://-x@host/mdma", "ssh://-x@host/mdma", false),
        ("ssh://git@-host/mdma", "ssh://git@-host/mdma", false),
        ("ssh://n:secret@host/mdma", "ssh://n:…@host/mdma", true),
        ("ssh://host:2222/mdma", "ssh://host:2222/mdma", true),
        ("http://n:token@host/mdma", "http://…@host/mdma", false),
        (
            "git+ssh://n:token@host/mdma",
            "git+ssh://…@host/mdma",
            false,
        ),
    ] {
        let (refs, base) = pushed();
        refs.setting(repo(), "remote.origin.url", url);
        let master = refs.commit(repo(), &[&base]);
        refs.head(repo(), "master", &master, None);
        let item = seen(&refs).item(repo()).unwrap();
        assert_eq!(String::from(item.url), shown, "{url}");
        let warned = format!("{LOOK}origin's url {shown}, which is neither ssh nor https.");
        let expected = (!plain).then_some(warned);
        assert_eq!(item.warning.map(String::from), expected, "{url}");
    }
}

#[test]
fn a_remote_with_several_urls_is_warned_of_and_each_is_shown_and_checked() {
    let (refs, base) = pushed();
    refs.setting(repo(), "remote.origin.url", "/srv/mdma.git");
    refs.more_setting(repo(), "remote.origin.url", "git@github.com:n/mdma.git");
    let master = refs.commit(repo(), &[&base]);
    refs.head(repo(), "master", &master, None);
    let item = seen(&refs).item(repo()).unwrap();
    assert_eq!(
        String::from(item.url),
        "/srv/mdma.git, git@github.com:n/mdma.git"
    );
    assert_eq!(
        item.warning.map(String::from),
        Some(format!(
            "{LOOK}origin's 2 urls, to each of which a push goes: /srv/mdma.git, \
             git@github.com:n/mdma.git, origin's url /srv/mdma.git, which is neither ssh nor \
             https."
        ))
    );
}

#[test]
fn develop_alone_is_on_the_deck_and_waits_for_nobody() {
    let (refs, base) = pushed();
    let develop = refs.commits(repo(), &base, Commits(5));
    refs.head(repo(), "develop", &develop, None);
    assert_eq!(deck(&refs).as_deref(), Some("to push: develop +5"));
    assert_eq!(seen(&refs).item(repo()), None);
}

#[test]
fn a_repo_that_cant_be_read_is_an_error() {
    let (refs, _) = pushed();
    refs.fails(repo(), Some(RefsError("no .git".into())));
    assert_eq!(look(&refs, repo(), None), Err(RefsError("no .git".into())));
}
