use std::ffi::OsString;
use std::path::{Path, PathBuf};

use runner::Instance;

/// Where the daemon's files and the operator's settings are, by the XDG base directory rules.
pub struct Paths {
    home: Option<PathBuf>,
    config: Option<PathBuf>,
    data: Option<PathBuf>,
    state: Option<PathBuf>,
    runtime: Option<PathBuf>,
}

/// Which place is unknown.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("set XDG_DATA_HOME or HOME to an absolute path: the log and the files are kept there")]
    Data,
    #[error("set XDG_RUNTIME_DIR to an absolute path: the daemon's socket is there")]
    Runtime,
    #[error(
        "set XDG_STATE_HOME or HOME to an absolute path: the version of the guide that a \
         session read is kept there"
    )]
    State,
    #[error("set XDG_CONFIG_HOME or HOME to an absolute path: the list of repos is there")]
    Config,
}

impl Paths {
    pub fn from_env(var: impl Fn(&str) -> Option<OsString>) -> Self {
        // An empty or relative path counts as unset, as XDG asks.
        let dir = |name| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let home = dir("HOME");
        let in_home = |sub: &str| home.as_ref().map(|home| home.join(sub));
        Self {
            data: dir("XDG_DATA_HOME").or_else(|| in_home(".local/share")),
            state: dir("XDG_STATE_HOME").or_else(|| in_home(".local/state")),
            config: dir("XDG_CONFIG_HOME").or_else(|| in_home(".config")),
            runtime: dir("XDG_RUNTIME_DIR"),
            home,
        }
    }

    pub fn data_dir(&self) -> Result<PathBuf, PathError> {
        let data = self.data.as_ref().ok_or(PathError::Data)?;
        Ok(data.join("ludwig"))
    }

    /// What the commands of a session keep for it, in the session's own home: never the
    /// daemon's data.
    pub fn state_dir(&self) -> Result<PathBuf, PathError> {
        let state = self.state.as_ref().ok_or(PathError::State)?;
        Ok(state.join("ludwig"))
    }

    pub fn socket_address(&self) -> Result<String, PathError> {
        let socket = self.runtime()?.join("ludwig.sock");
        Ok(format!("ipc://{}", socket.display()))
    }

    /// The operator's list of repos.
    pub fn repos_file(&self) -> Result<PathBuf, PathError> {
        let config = self.config.as_ref().ok_or(PathError::Config)?;
        Ok(config.join("ludwig/repos.json"))
    }

    /// Whether, and where, the page is on the network.
    pub fn page_file(&self) -> Result<PathBuf, PathError> {
        let config = self.config.as_ref().ok_or(PathError::Config)?;
        Ok(config.join("ludwig/page.json"))
    }

    pub fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    /// Which Ludwig this is: the daemon and the commands that go with it agree.
    pub fn instance(&self) -> Result<Instance, PathError> {
        Ok(Instance::new(&self.data_dir()?, self.runtime()?))
    }

    pub fn runtime_dir(&self) -> Result<PathBuf, PathError> {
        self.runtime().map(Path::to_owned)
    }

    fn runtime(&self) -> Result<&Path, PathError> {
        self.runtime.as_deref().ok_or(PathError::Runtime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(vars: &[(&str, &str)]) -> Paths {
        Paths::from_env(|name| {
            let (_, value) = vars.iter().find(|(var, _)| *var == name)?;
            Some(value.into())
        })
    }

    #[test]
    fn the_xdg_directories_come_first() {
        let paths = paths(&[
            ("HOME", "/home/j"),
            ("XDG_DATA_HOME", "/data"),
            ("XDG_RUNTIME_DIR", "/run/user/1"),
        ]);
        assert_eq!(paths.data_dir(), Ok("/data/ludwig".into()));
        assert_eq!(
            paths.socket_address(),
            Ok("ipc:///run/user/1/ludwig.sock".into())
        );
        assert_eq!(
            paths.repos_file(),
            Ok("/home/j/.config/ludwig/repos.json".into())
        );
    }

    #[test]
    fn a_ludwig_on_other_directories_is_another_one() {
        let of = |data, runtime| {
            let vars = [("XDG_DATA_HOME", data), ("XDG_RUNTIME_DIR", runtime)];
            paths(&[&vars[..], &[("HOME", "/home/j")]].concat()).instance()
        };
        let real = of("/home/j/.local/share", "/run/user/1");
        assert_eq!(of("", "/run/user/1"), real, "the default is the same place");
        assert_eq!(of("/home/j/.local/share/", "/run/user/1/"), real);
        assert_ne!(of("/tmp/a", "/tmp/b"), real);
    }

    #[test]
    fn the_data_falls_back_to_the_home_directory() {
        for unset in ["", "relative"] {
            let paths = paths(&[("HOME", "/home/j"), ("XDG_DATA_HOME", unset)]);
            assert_eq!(paths.data_dir(), Ok("/home/j/.local/share/ludwig".into()));
        }
    }

    #[test]
    fn missing_directories_are_errors() {
        assert_eq!(paths(&[]).data_dir(), Err(PathError::Data));
        assert_eq!(paths(&[]).socket_address(), Err(PathError::Runtime));
        assert_eq!(paths(&[]).repos_file(), Err(PathError::Config));
        assert_eq!(paths(&[]).state_dir(), Err(PathError::State));
        let home = paths(&[("HOME", "/home/j")]).state_dir();
        assert_eq!(home, Ok("/home/j/.local/state/ludwig".into()));
        let state = paths(&[("HOME", "/home/j"), ("XDG_STATE_HOME", "/state")]).state_dir();
        assert_eq!(state, Ok("/state/ludwig".into()));
    }
}
