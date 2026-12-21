use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use bus::RepoName;
use chrono::{DateTime, Utc};
use repos::Repo;

use crate::{Conversation, Found, Run, RunId, Units, UnitsError, Usage};

/// Units without processes, for tests. Clones share the same state.
#[derive(Clone)]
pub struct MemoryUnits(Arc<Mutex<State>>);

struct State {
    runs: BTreeMap<String, Run>,
    started: Vec<(RepoName, Conversation)>,
    hidden: BTreeMap<String, UnitsError>,
    broken: Option<UnitsError>,
    now: Box<dyn Fn() -> DateTime<Utc> + Send>,
}

impl MemoryUnits {
    pub fn new(now: impl Fn() -> DateTime<Utc> + Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(State {
            runs: BTreeMap::new(),
            started: Vec::new(),
            hidden: BTreeMap::new(),
            broken: None,
            now: Box::new(now),
        })))
    }

    /// Everything that was started so far. The first one is `run-1`.
    pub fn started(&self) -> Vec<(RepoName, Conversation)> {
        self.state().started.clone()
    }

    /// The repo's session uses this much now.
    pub fn uses(&self, repo: &RepoName, now: Usage) {
        if let Some(Run::Running { usage, .. }) = self.state().runs.get_mut(&repo.to_string()) {
            *usage = now;
        }
    }

    /// The repo's session is from before there were sandboxes.
    pub fn is_not_isolated(&self, repo: &RepoName) {
        if let Some(Run::Running { isolated, .. }) = self.state().runs.get_mut(&repo.to_string()) {
            *isolated = false;
        }
    }

    /// This is what became of the repo's session.
    pub fn becomes(&self, repo: &RepoName, run: Run) {
        self.state().runs.insert(repo.to_string(), run);
    }

    /// Until this is `None` again, it can't be told what runs for the repo.
    pub fn hide(&self, repo: &RepoName, error: Option<UnitsError>) {
        let mut state = self.state();
        match error {
            Some(error) => state.hidden.insert(repo.to_string(), error),
            None => state.hidden.remove(&repo.to_string()),
        };
    }

    /// Until this is `None` again, everything fails.
    pub fn fail(&self, error: Option<UnitsError>) {
        self.state().broken = error;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().expect("a user of the units panicked")
    }

    fn working(&self) -> Result<MutexGuard<'_, State>, UnitsError> {
        let state = self.state();
        match &state.broken {
            Some(error) => Err(error.clone()),
            None => Ok(state),
        }
    }
}

impl Units for MemoryUnits {
    fn start(&self, repo: &Repo, conversation: Conversation) -> Result<(), UnitsError> {
        let mut state = self.working()?;
        state.started.push((repo.name.clone(), conversation));
        let run = Run::Running {
            id: RunId(format!("run-{}", state.started.len())),
            since: (state.now)(),
            usage: Usage::default(),
            dir: repo.dir.clone(),
            limit: repo.memory,
            isolated: true,
        };
        state.runs.insert(repo.name.to_string(), run);
        Ok(())
    }

    fn stop(&self, repo: &RepoName) -> Result<(), UnitsError> {
        self.working()?.runs.remove(&repo.to_string());
        Ok(())
    }

    fn list(&self, repos: &[Repo]) -> Result<Vec<Found>, UnitsError> {
        let state = self.working()?;
        let found = |repo: RepoName| {
            let name = repo.to_string();
            let run = match state.hidden.get(&name) {
                Some(error) => Err(error.clone()),
                None => Ok(state.runs.get(&name).cloned().unwrap_or(Run::Stopped)),
            };
            Found { repo, run }
        };
        let has_process = |run: &Run| matches!(run, Run::Running { .. } | Run::LeftBehind { .. });
        let others = state.runs.iter().filter(|(_, run)| has_process(run));
        let others = others.filter_map(|(name, _)| name.parse().ok());
        let others = others.filter(|name| !repos.iter().any(|repo| repo.name == *name));
        let listed = repos.iter().map(|repo| repo.name.clone());
        Ok(listed.chain(others).map(found).collect())
    }
}
