use std::sync::{Arc, Mutex};

use crate::{Listed, Sessions, SessionsError};

/// Sessions without processes, for tests. Clones share the same state. Nothing runs at
/// first.
#[derive(Clone, Default)]
pub struct MemorySessions(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    listed: Listed,
    broken: Option<SessionsError>,
}

impl MemorySessions {
    /// This is what runs from now on.
    pub fn now_run(&self, listed: Listed) {
        self.0
            .lock()
            .expect("a user of the sessions panicked")
            .listed = listed;
    }

    /// Until this is `None` again, it can't be told what runs.
    pub fn fail(&self, error: Option<SessionsError>) {
        self.0
            .lock()
            .expect("a user of the sessions panicked")
            .broken = error;
    }
}

impl Sessions for MemorySessions {
    fn list(&self) -> Result<Listed, SessionsError> {
        let state = self.0.lock().expect("a user of the sessions panicked");
        match &state.broken {
            Some(error) => Err(error.clone()),
            None => Ok(state.listed.clone()),
        }
    }
}
