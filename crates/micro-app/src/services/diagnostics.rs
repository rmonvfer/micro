//! macOS process & power diagnostic helpers kept out of GPUI view modules.

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Read AC power status via `/usr/bin/pmset` (cached for 60s). Run on a background worker.
pub(crate) fn on_external_power() -> bool {
    static POWER: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    if let Ok(cache) = POWER.lock()
        && let Some((at, ac)) = *cache
        && at.elapsed() < Duration::from_secs(60)
    {
        return ac;
    }
    let ac = Command::new("/usr/bin/pmset")
        .args(["-g", "batt"])
        .output()
        .ok()
        .is_some_and(|result| {
            result.status.success()
                && String::from_utf8_lossy(&result.stdout)
                    .lines()
                    .next()
                    .is_some_and(|line| line.contains("'AC Power'"))
        });
    if let Ok(mut cache) = POWER.lock() {
        *cache = Some((Instant::now(), ac));
    }
    ac
}

/// Holds a `/usr/bin/caffeinate` assertion while agents are actively running.
#[derive(Default)]
pub(crate) struct AwakeWhileWorking {
    assertion: Option<Child>,
    desired: bool,
}

impl AwakeWhileWorking {
    pub(crate) fn set(&mut self, needed: bool) {
        if self.desired == needed {
            return;
        }
        self.desired = needed;
        if !needed {
            self.release();
            return;
        }
        match Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(assertion) => self.assertion = Some(assertion),
            Err(error) => log::warn!("Could not prevent idle sleep while agents work: {error}"),
        }
    }

    #[cfg(test)]
    pub(crate) fn assertion_pid(&self) -> Option<u32> {
        self.assertion.as_ref().map(Child::id)
    }

    fn release(&mut self) {
        if let Some(mut assertion) = self.assertion.take() {
            let _ = assertion.kill();
            let _ = assertion.wait();
        }
    }
}

impl Drop for AwakeWhileWorking {
    fn drop(&mut self) {
        self.release();
    }
}

/// Snapshot raw process metrics via `/bin/ps`, returning `(stdout, probe_pid)`.
pub(crate) fn read_ps_table() -> Result<(String, u32), String> {
    let handle = Command::new("/bin/ps")
        .args(["-axo", "pid=,ppid=,%cpu=,rss=,comm="])
        .env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let probe = handle.id();
    let output = handle
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok((String::from_utf8_lossy(&output.stdout).into_owned(), probe))
}
