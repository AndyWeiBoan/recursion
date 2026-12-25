//! Other processes: which there are, and closing the windows of the app from before CPUI. Such a window
//! finds the new daemon to be another than its own, ends it and starts its own again.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

const APP: &str = "recursion-app";

pub struct Process {
    pub exe: Option<PathBuf>,
    pub dead: bool,
}

fn what() -> ProcessRefreshKind {
    ProcessRefreshKind::nothing().with_exe(UpdateKind::Always)
}

/// An updated program's file is gone, and Linux says so after its name.
fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    PathBuf::from(s.strip_suffix(" (deleted)").unwrap_or(&s))
}

pub fn process(pid: u32) -> Option<Process> {
    let mut sys = System::new();
    let pid = Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, what());
    let p = sys.process(pid)?;
    Some(Process { exe: p.exe().map(plain), dead: matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead) })
}

/// The data folder a process uses, by the variables it was started with.
fn home_of(p: &sysinfo::Process) -> Option<PathBuf> {
    let var = |k: &str| p.environ().iter().find_map(|v| v.to_str()?.strip_prefix(k)?.strip_prefix('=').map(PathBuf::from));
    var("RECURSION_HOME").or_else(|| var("HOME").map(|h| h.join(".recursion")))
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// What mounts an AppImage and stays while it runs, named as the file is: with the file called
/// `recursion-app` it looks like the old app, and ending it takes the new window's own program from
/// under it. An old window's goes by itself once that is closed.
fn mounts(pid: Pid) -> bool {
    use std::io::Read;
    let mut head = [0; 11];
    std::fs::File::open(format!("/proc/{pid}/exe")).and_then(|mut f| f.read_exact(&mut head)).is_ok_and(|()| head[8..].starts_with(b"AI"))
}

/// The old app's windows on this data folder. One on another (a test's) is left, and so is one that
/// doesn't let its folder be read.
fn old(home: &Path, spare: u32) -> Vec<Pid> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, what().with_environ(UpdateKind::Always).without_tasks());
    sys.processes()
        .iter()
        .filter(|(pid, p)| {
            pid.as_u32() != spare
                && p.thread_kind().is_none()
                && !matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead)
                && p.exe().map(plain).is_some_and(|e| e.file_name() == Some(OsStr::new(APP)))
                && !mounts(**pid)
                && home_of(p).is_some_and(|h| same(&h, home))
        })
        .map(|(pid, _)| *pid)
        .collect()
}

pub fn close(home: &Path, spare: u32) {
    let start = Instant::now();
    let mut asked = false;
    loop {
        let left = old(home, spare);
        if left.is_empty() || start.elapsed() > Duration::from_secs(8) {
            return;
        }
        let force = start.elapsed() > Duration::from_secs(5);
        if !asked || force {
            asked = true;
            for pid in left {
                unsafe { libc::kill(pid.as_u32() as i32, if force { libc::SIGKILL } else { libc::SIGTERM }) };
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The window that asked, when it is to give way to the app from before it.
pub fn end(pid: u32) {
    let is = || pid != 0 && process(pid).is_some_and(|p| !p.dead && p.exe.is_some_and(|e| e.file_name().is_some_and(|n| n.to_string_lossy().starts_with("recursion-"))));
    if is() {
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        let start = Instant::now();
        while is() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// An AppImage may be called `recursion-app`; ended, the new window loses its files.
    #[test]
    fn what_holds_the_new_window_is_not_an_old_one() {
        let home = std::env::temp_dir().join(format!("updater-windows-{}", std::process::id()));
        let start = |name: &str, image: bool| {
            let at = home.join(name);
            std::fs::create_dir_all(&at).unwrap();
            let mut bytes = std::fs::read(std::fs::canonicalize("/bin/bash").unwrap()).unwrap();
            if image {
                bytes[8..11].copy_from_slice(b"AI\x02");
            }
            let at = at.join(APP);
            std::fs::write(&at, bytes).unwrap();
            std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            std::process::Command::new(at).args(["-c", "read x"]).stdin(std::process::Stdio::piped()).env("RECURSION_HOME", &home).spawn().unwrap()
        };
        let (mut image, mut window) = (start("image", true), start("window", false));
        std::thread::sleep(Duration::from_millis(200));
        close(&home, 0);
        let left = (image.try_wait().unwrap().is_none(), window.try_wait().unwrap().is_none());
        for c in [&mut image, &mut window] {
            let _ = c.kill();
            let _ = c.wait();
        }
        std::fs::remove_dir_all(home).unwrap();
        assert_eq!(left, (true, false));
    }
}
