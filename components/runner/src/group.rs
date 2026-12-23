//! What the processes of a unit use, from its control group.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use repos::Bytes;

use crate::{Instance, Usage};

/// Where systemd keeps the control groups of an instance's units. The place is worked out
/// and not asked for: systemd says nothing of it for a unit that has ended, and an empty
/// answer would mean the whole computer.
pub fn groups(uid: u32, instance: &Instance) -> PathBuf {
    let manager = format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service");
    Path::new(&manager)
        .join("ludwig.slice")
        .join(instance.slice())
}

/// `None` if there is no such group.
pub fn usage(group: &Path) -> io::Result<Option<Usage>> {
    let Some(stat) = unless_gone(fs::read_to_string(group.join("memory.stat")))? else {
        return Ok(None);
    };
    let memory = anon(&stat).ok_or_else(|| io::Error::other("it doesn't say what is used"))?;
    let Some(stat) = unless_gone(fs::read_to_string(group.join("cpu.stat")))? else {
        if unless_gone(fs::metadata(group))?.is_none() {
            return Ok(None);
        }
        return Err(io::Error::other("its group has no cpu.stat"));
    };
    let cpu = cpu(&stat).ok_or_else(|| io::Error::other("it doesn't say what time is used"))?;
    let processes = processes(group)?;
    Ok(Some(Usage {
        memory,
        processes,
        cpu,
    }))
}

/// The processor time used, which the kernel counts for every group, whichever
/// controllers it has.
fn cpu(cpu_stat: &str) -> Option<Duration> {
    let used = cpu_stat.lines().find_map(|l| l.strip_prefix("usage_usec "));
    used?.parse().ok().map(Duration::from_micros)
}

/// How many processes there are in the group and in those inside it.
pub fn processes(group: &Path) -> io::Result<usize> {
    let Some(own) = unless_gone(fs::read_to_string(group.join("cgroup.procs")))? else {
        return Ok(0);
    };
    let mut count = own.lines().count();
    for entry in unless_gone(fs::read_dir(group))?.into_iter().flatten() {
        let Some(entry) = unless_gone(entry)? else {
            continue;
        };
        if unless_gone(entry.file_type())?.is_some_and(|t| t.is_dir()) {
            count += processes(&entry.path())?;
        }
    }
    Ok(count)
}

/// What processes asked for. The files they read are in memory too, but that is only a
/// cache.
fn anon(memory_stat: &str) -> Option<Bytes> {
    let anon = memory_stat.lines().find_map(|l| l.strip_prefix("anon "));
    anon?.parse().ok().map(Bytes)
}

fn unless_gone<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    /// The group was removed while its file was open.
    const ENODEV: i32 = 19;
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) if e.raw_os_error() == Some(ENODEV) => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_counts_what_is_inside_it() {
        let root = tempfile::tempdir().unwrap();
        let group = root.path();
        assert_eq!(usage(&group.join("none")).unwrap(), None);
        assert_eq!(processes(&group.join("none")).unwrap(), 0);

        fs::create_dir(group.join("inner")).unwrap();
        fs::write(group.join("cgroup.procs"), "1\n2\n").unwrap();
        fs::write(group.join("inner/cgroup.procs"), "3\n").unwrap();
        let stat = "file 999999999\nanon 1048576\nanon_thp 5\n";
        fs::write(group.join("memory.stat"), stat).unwrap();
        let cpu = "usage_usec 2500000\nuser_usec 2000000\nsystem_usec 500000\n";
        fs::write(group.join("cpu.stat"), cpu).unwrap();
        let used = Usage {
            memory: Bytes(1 << 20),
            processes: 3,
            cpu: Duration::from_millis(2500),
        };
        assert_eq!(usage(group).unwrap(), Some(used));

        fs::remove_file(group.join("cpu.stat")).unwrap();
        let error = usage(group).unwrap_err().to_string();
        assert_eq!(error, "its group has no cpu.stat");
        fs::write(group.join("cpu.stat"), "user_usec 1\n").unwrap();
        assert!(usage(group).is_err(), "no time known is not no time used");
        fs::write(group.join("cpu.stat"), cpu).unwrap();
        fs::write(group.join("memory.stat"), "file 1\n").unwrap();
        assert!(usage(group).is_err(), "nothing known is not nothing used");
    }

    #[test]
    fn the_groups_are_never_the_whole_computer() {
        let instance = Instance::new(Path::new("/data"), Path::new("/run"));
        let groups = groups(1000, &instance);
        let own = "/sys/fs/cgroup/user.slice/user-1000.slice/user@1000.service/ludwig.slice";
        assert_eq!(groups.parent(), Some(Path::new(own)));
        assert!(groups.ends_with(instance.slice()));
    }
}
