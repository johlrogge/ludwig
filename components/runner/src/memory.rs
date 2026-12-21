use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use bus::RepoName;
use chrono::{DateTime, Utc};
use repos::Repo;

use crate::{Conversation, Run, RunId, Units, UnitsError, Usage, Why};

/// Units without processes, for tests. Clones share the same state.
#[derive(Clone)]
pub struct MemoryUnits(Arc<Mutex<State>>);

struct State {
    runs: HashMap<RepoName, Run>,
    started: Vec<(RepoName, Conversation)>,
    broken: Option<UnitsError>,
    now: Box<dyn Fn() -> DateTime<Utc> + Send>,
}

impl MemoryUnits {
    pub fn new(now: impl Fn() -> DateTime<Utc> + Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(State {
            runs: HashMap::new(),
            started: Vec::new(),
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
        if let Some(Run::Running { usage, .. }) = self.state().runs.get_mut(repo) {
            *usage = now;
        }
    }

    /// The repo's session ends by itself.
    pub fn end(&self, repo: &RepoName, why: Option<Why>) {
        let mut state = self.state();
        let at = (state.now)();
        let run = why.map_or(Run::Stopped, |why| Run::Failed { at, why });
        state.runs.insert(repo.clone(), run);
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
        };
        state.runs.insert(repo.name.clone(), run);
        Ok(())
    }

    fn stop(&self, repo: &RepoName) -> Result<(), UnitsError> {
        self.working()?.runs.remove(repo);
        Ok(())
    }

    fn list(&self, repos: &[Repo]) -> Result<Vec<Run>, UnitsError> {
        let state = self.working()?;
        let run = |repo: &Repo| state.runs.get(&repo.name).cloned();
        let runs = repos.iter().map(|repo| run(repo).unwrap_or(Run::Stopped));
        Ok(runs.collect())
    }
}
