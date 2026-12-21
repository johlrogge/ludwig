use std::ffi::OsString;
use std::path::PathBuf;

/// Where the daemon's files are, by the XDG base directory rules.
pub struct Paths {
    data: Option<PathBuf>,
    runtime: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("set XDG_DATA_HOME or HOME to an absolute path: the log and the files are kept there")]
    NoData,
    #[error("set XDG_RUNTIME_DIR to an absolute path: the daemon's socket is there")]
    NoRuntime,
}

impl Paths {
    pub fn from_env(var: impl Fn(&str) -> Option<OsString>) -> Self {
        // An empty or relative path counts as unset, as XDG asks.
        let dir = |name| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
        Self {
            data: dir("XDG_DATA_HOME").or_else(|| Some(dir("HOME")?.join(".local/share"))),
            runtime: dir("XDG_RUNTIME_DIR"),
        }
    }

    pub fn data_dir(&self) -> Result<PathBuf, PathError> {
        let data = self.data.as_ref().ok_or(PathError::NoData)?;
        Ok(data.join("ludwig"))
    }

    pub fn socket_address(&self) -> Result<String, PathError> {
        let runtime = self.runtime.as_ref().ok_or(PathError::NoRuntime)?;
        Ok(format!("ipc://{}", runtime.join("ludwig.sock").display()))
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
        assert_eq!(paths(&[]).data_dir(), Err(PathError::NoData));
        assert_eq!(paths(&[]).socket_address(), Err(PathError::NoRuntime));
    }
}
