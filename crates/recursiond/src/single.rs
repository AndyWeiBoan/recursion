//! One daemon per data folder. Two on the same one each kept a state of their own and wrote it over
//! the other's; it came to that when the first was only slow to answer (a computer short of memory)
//! and was taken for gone.
//!
//! `daemon.lock` is held for as long as a daemon runs, and let go of by the system however it ends.

use crate::{home, Discovery, PROTOCOL};
use std::fs::File;
use std::time::{Duration, Instant};

/// How long a daemon that runs but doesn't answer is waited for.
const PATIENCE: Duration = Duration::from_secs(30);

/// Asked to stop: `/health` says so, so none takes this daemon for one to join.
pub static STOPPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether process `pid` is running and is a recursiond (the number may have gone to another).
pub fn runs(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 only asks whether the process is there.
        if unsafe { libc::kill(pid as i32, 0) } != 0 {
            return false;
        }
        // Not to be read (its file is gone after an update, say): there, and taken for one.
        exe_name(pid).is_none_or(|n| n.starts_with("recursiond"))
    }
    #[cfg(not(unix))]
    false
}

#[cfg(target_os = "linux")]
fn exe_name(pid: u32) -> Option<String> {
    let p = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some(p.file_name()?.to_string_lossy().into_owned())
}

#[cfg(target_os = "macos")]
fn exe_name(pid: u32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is as long as said.
    let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    let p = std::path::PathBuf::from(String::from_utf8_lossy(buf.get(..usize::try_from(n).ok().filter(|n| *n > 0)?)?).into_owned());
    Some(p.file_name()?.to_string_lossy().into_owned())
}

#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
fn exe_name(_: u32) -> Option<String> {
    None
}

pub fn discovery() -> Option<Discovery> {
    serde_json::from_slice(&std::fs::read(home().join("daemon.json")).ok()?).ok()
}

/// Whether `daemon.json` names another daemon that runs: this one was replaced, and neither its
/// state nor its removing the file is wanted any more.
pub fn replaced() -> bool {
    discovery().is_some_and(|d| d.pid != std::process::id() && runs(d.pid))
}

async fn answers(d: &Discovery) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let ask = async {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", d.port)).await.ok()?;
        s.write_all(format!("GET /health?token={} HTTP/1.0\r\nHost: localhost\r\n\r\n", d.token).as_bytes()).await.ok()?;
        let mut buf = vec![0u8; 256];
        let n = s.read(&mut buf).await.ok()?;
        Some(String::from_utf8_lossy(&buf[..n]).contains(" 200 "))
    };
    tokio::time::timeout(Duration::from_secs(2), ask).await.ok().flatten().unwrap_or(false)
}

/// The data folder for this daemon alone, or None when another serves it already (or still runs and
/// can't be told to be done): then this one is to end. One of an older protocol is asked to stop,
/// and one stopping is waited for: it writes its state last thing, which this one then reads.
pub async fn take() -> std::io::Result<Option<File>> {
    let lock = File::options().create(true).truncate(false).write(true).open(home().join("daemon.lock"))?;
    let start = Instant::now();
    let mut asked = 0;
    loop {
        // Daemons from before the lock don't hold it: `daemon.json` tells of those.
        let other = discovery().filter(|d| d.pid != std::process::id() && runs(d.pid));
        if let Some(d) = &other {
            if d.protocol != PROTOCOL {
                if asked != d.pid {
                    asked = d.pid;
                    #[cfg(unix)]
                    // SAFETY: a recursiond, asked to stop as the system would.
                    unsafe {
                        libc::kill(d.pid as i32, libc::SIGTERM);
                    }
                }
            } else if answers(d).await {
                return Ok(None);
            }
        } else {
            match lock.try_lock() {
                Ok(()) => return Ok(Some(lock)),
                Err(std::fs::TryLockError::WouldBlock) => {} // Starting, or on its last writes.
                // A file system without locks: as it was before there was one.
                Err(std::fs::TryLockError::Error(_)) => return Ok(Some(lock)),
            }
        }
        if start.elapsed() > PATIENCE {
            tracing::warn!(pid = other.map(|d| d.pid), "another recursiond runs and doesn't answer: not starting beside it");
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn a_process_that_is_no_recursiond_is_not_taken_for_one() {
        assert!(!runs(0));
        // The one that runs cargo (or a shell): there, but another program.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert!(!runs(std::os::unix::process::parent_id()));
        let mut c = std::process::Command::new("true").spawn().unwrap();
        let pid = c.id();
        c.wait().unwrap();
        assert!(!runs(pid));
    }
}
