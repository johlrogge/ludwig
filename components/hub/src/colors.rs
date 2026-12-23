//! The color of each listed repo, given out once, when the list is read, and remembered
//! across restarts so that it stays: progress, not a fact.

use bus::view::Colors;
use chrono::{DateTime, Utc};
use palette::Remembered;
use runner::Runner;

use crate::store::{self, Store};

/// The name of the file that the daemon remembers them in.
const FILE: &str = "colors.json";

/// The colors of the repos that `runner` lists, after what `store` remembers, and what is
/// wrong with them for as long as the daemon runs. What was given is remembered, if it
/// changed and `store` may be written.
pub(crate) fn give(
    runner: &Runner,
    store: &dyn Store,
    now: DateTime<Utc>,
) -> (Colors, Vec<String>) {
    let opened = store::open::<Remembered>(store, now, "remembered colors", FILE);
    let mut problems: Vec<String> = opened.problem.into_iter().collect();
    let listed = runner.repos();
    let names: Vec<_> = listed.iter().map(|repo| repo.name.to_string()).collect();
    let wishes = names.iter().map(String::as_str);
    let wishes: Vec<_> = wishes.zip(listed.iter().map(|repo| repo.color)).collect();
    let given = palette::assign(&wishes, &opened.value);
    problems.extend(given.refused.iter().map(|refused| {
        let color = refused.color;
        let (repo, holder) = (&names[refused.repo], &names[refused.holder]);
        format!("{repo} wishes for {color}; {holder} has it")
    }));
    if opened.stuck.is_none() && given.remembered != opened.value {
        let bytes = serde_json::to_vec(&given.remembered).expect("colors are plain data");
        if let Err(e) = store.write(&bytes) {
            problems.push(format!(
                "cannot remember the repos' colors, so they may move at the next start: {e}"
            ));
        }
    }
    let names = listed.iter().map(|repo| repo.name.clone());
    (names.zip(given.colors).collect(), problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{MemoryStore, SetAside};
    use bus::RepoName;
    use palette::Color::{self, Amber, Red, Sky, Teal};
    use repos::{Bytes, Repo};
    use runner::MemoryUnits;
    use std::io;
    use std::sync::{Arc, Mutex};

    fn now() -> DateTime<Utc> {
        "2026-12-23T10:00:00Z".parse().unwrap()
    }

    fn name(name: &str) -> RepoName {
        name.parse().unwrap()
    }

    fn repo(of: &str, color: Option<Color>) -> Repo {
        Repo {
            name: name(of),
            dir: format!("/projects/{of}").into(),
            read: vec![],
            memory: Bytes::gb(8),
            ssh: vec![],
            color,
            commands: Default::default(),
        }
    }

    /// A start of the daemon with these repos listed, without wishes.
    fn start(store: &dyn Store, names: &[&str]) -> (Colors, Vec<String>) {
        let repos = names.iter().map(|of| repo(of, None)).collect();
        give(&Runner::new(repos, MemoryUnits::new(now)), store, now())
    }

    fn kept(store: &MemoryStore) -> Remembered {
        serde_json::from_slice(&store.read().unwrap().unwrap()).unwrap()
    }

    #[test]
    fn a_repo_added_with_a_color_that_is_taken_moves_nobody_at_the_next_start() {
        let store = MemoryStore::named("colors");
        let (before, problems) = start(&store, &["ludwig", "utsikt", "mdma"]);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(before[&name("utsikt")], Teal);
        // delta's own color is utsikt's, and beacon's is ludwig's.
        let (after, problems) = start(&store, &["delta", "beacon", "ludwig", "utsikt", "mdma"]);
        assert_eq!(problems, Vec::<String>::new());
        for (repo, color) in &before {
            assert_eq!(after[repo], *color, "{repo} moved: {after:?}");
        }
        assert!(![Amber, Teal, Sky].contains(&after[&name("delta")]));
        assert_eq!(kept(&store).len(), 5);
    }

    #[test]
    fn a_wish_still_wins_and_is_remembered() {
        let store = MemoryStore::named("colors");
        start(&store, &["ludwig", "utsikt", "mdma"]);
        let repos = vec![
            repo("ludwig", None),
            repo("utsikt", Some(Sky)),
            repo("mdma", None),
        ];
        let (colors, problems) = give(&Runner::new(repos, MemoryUnits::new(now)), &store, now());
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(colors[&name("utsikt")], Sky);
        assert_ne!(colors[&name("mdma")], Sky);
        assert_eq!(kept(&store)["utsikt"], Sky);
        let (later, _) = start(&store, &["ludwig", "utsikt", "mdma"]);
        assert_eq!(later, colors, "without the wish, nothing moves");
    }

    #[test]
    fn a_wish_for_a_color_that_another_has_is_a_problem() {
        let repos = vec![
            repo("ludwig", Some(Teal)),
            repo("utsikt", Some(Teal)),
            repo("mdma", Some(Red)),
        ];
        let store = MemoryStore::named("colors");
        let (colors, problems) = give(&Runner::new(repos, MemoryUnits::new(now)), &store, now());
        assert_eq!(problems, ["utsikt wishes for teal; ludwig has it"]);
        assert_eq!(colors[&name("ludwig")], Teal);
        assert_eq!(colors[&name("mdma")], Red);
        assert!(![Teal, Red].contains(&colors[&name("utsikt")]));
    }

    /// Counts the writes, may refuse them, and never sets aside.
    struct Counting {
        kept: MemoryStore,
        writes: Arc<Mutex<usize>>,
        fails: bool,
    }

    impl Counting {
        fn new(fails: bool) -> Self {
            Self {
                kept: MemoryStore::named("colors"),
                writes: Arc::default(),
                fails,
            }
        }
    }

    impl Store for Counting {
        fn read(&self) -> io::Result<Option<Vec<u8>>> {
            self.kept.read()
        }

        fn write(&self, bytes: &[u8]) -> io::Result<()> {
            *self.writes.lock().unwrap() += 1;
            if self.fails {
                return Err(io::Error::other("disk full"));
            }
            self.kept.write(bytes)
        }

        fn set_aside(&self, _: DateTime<Utc>) -> io::Result<SetAside> {
            Err(io::Error::other("read-only"))
        }
    }

    #[test]
    fn colors_are_written_only_when_they_change() {
        let store = Counting::new(false);
        start(&store, &["ludwig", "utsikt"]);
        start(&store, &["ludwig", "utsikt"]);
        assert_eq!(*store.writes.lock().unwrap(), 1);
        start(&store, &["ludwig", "utsikt", "mdma"]);
        assert_eq!(*store.writes.lock().unwrap(), 2);
        start(&store, &["ludwig", "mdma"]);
        assert_eq!(
            *store.writes.lock().unwrap(),
            2,
            "utsikt keeps its color while away"
        );
    }

    #[test]
    fn colors_that_cannot_be_remembered_are_given_all_the_same() {
        let store = Counting::new(true);
        let (colors, problems) = start(&store, &["ludwig"]);
        assert_eq!(colors[&name("ludwig")], Amber);
        assert_eq!(
            problems,
            ["cannot remember the repos' colors, so they may move at the next start: disk full"]
        );
    }

    #[test]
    fn remembered_colors_that_cannot_be_read_are_set_aside() {
        let store = MemoryStore::named("colors");
        store.write(b"{\"ludwig\":\"mauve\"}").unwrap();
        let (colors, problems) = start(&store, &["ludwig"]);
        assert_eq!(colors[&name("ludwig")], Amber);
        let name = "colors.unreadable-20261223T100000Z";
        assert_eq!(
            store.set_aside_so_far(),
            [(name.into(), b"{\"ludwig\":\"mauve\"}".to_vec())]
        );
        let [problem] = &problems[..] else {
            panic!("{problems:?}")
        };
        let said = format!(
            "the remembered colors could not be read, so Ludwig started without them; they are kept as {name}: "
        );
        assert!(problem.starts_with(&said), "{problem}");
        assert_eq!(kept(&store)["ludwig"], Amber, "remembered anew");
    }

    #[test]
    fn remembered_colors_that_can_neither_be_read_nor_set_aside_are_never_replaced() {
        let store = Counting::new(false);
        store.kept.write(b"not json").unwrap();
        let (colors, problems) = start(&store, &["ludwig"]);
        assert_eq!(colors[&name("ludwig")], Amber);
        assert_eq!(*store.writes.lock().unwrap(), 0);
        assert_eq!(
            store.kept.read().unwrap().as_deref(),
            Some(&b"not json"[..])
        );
        let [problem] = &problems[..] else {
            panic!("{problems:?}")
        };
        assert!(
            problem.ends_with(
                "so Ludwig keeps no remembered colors: move colors.json out of Ludwig's data directory and restart Ludwig"
            ),
            "{problem}"
        );
    }

    #[test]
    fn a_hub_starts_with_colors_it_cannot_read_and_says_so_while_it_runs() {
        use crate::{Hub, Stores, Watch};
        use file_store::{FileStore, MemoryStorage};
        let colors = MemoryStore::named("colors");
        colors.write(b"[").unwrap();
        let repos = vec![repo("ludwig", Some(Teal)), repo("utsikt", Some(Teal))];
        let hub = Hub::open(
            fact_log::MemoryLog::default(),
            FileStore::new(MemoryStorage::default()),
            now,
            Utc,
            Runner::new(repos, MemoryUnits::new(now)),
            Watch::new(::sessions::MemorySessions::default(), |_| Ok(None)),
            issue::MemoryFiles::default(),
            goals::MemoryFiles::default(),
            Stores {
                colors: Box::new(colors.clone()),
                ..Stores::in_memory()
            },
            vec![],
        )
        .unwrap();
        hub.refresh();
        let view = hub.subscribe().unwrap().borrow().clone();
        let problem = view.problem.clone().unwrap_or_default();
        let lines: Vec<_> = problem.lines().collect();
        assert_eq!(lines.len(), 2, "{problem}");
        assert!(lines[0].starts_with("the remembered colors could not be read"));
        assert_eq!(lines[1], "utsikt wishes for teal; ludwig has it");
        assert_eq!(view.decks[0].color, Some(Teal));
        assert_eq!(colors.set_aside_so_far().len(), 1);
        assert_eq!(kept(&colors)["ludwig"], Teal);
    }
}
