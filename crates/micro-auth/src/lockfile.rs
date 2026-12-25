//! An OS advisory lock held across processes while a credential file is rewritten.

use fs2::FileExt as _;
use std::fs;
use std::io;
use std::path::Path;
use std::path::PathBuf;

/// A held OS advisory file lock. Released automatically when dropped (or if the process exits).
pub struct FileLock {
    file: fs::File,
}

impl FileLock {
    /// Take the exclusive OS advisory lock guarding `target`, blocking until it is available.
    pub fn acquire(target: &Path) -> io::Result<Self> {
        let path = lock_path(target);
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        file.lock_exclusive()?;
        Ok(FileLock { file })
    }

    /// Take the exclusive OS advisory lock guarding `target` without blocking Tokio worker threads.
    pub async fn acquire_async(target: impl Into<PathBuf>) -> io::Result<Self> {
        let target = target.into();
        tokio::task::spawn_blocking(move || Self::acquire(&target))
            .await
            .map_err(io::Error::other)?
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn lock_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "auth.json".to_string());
    let directory = target.parent().unwrap_or_else(|| Path::new("."));
    directory.join(format!(".{name}.lock"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::sleep;
    use std::time::Duration;
    use std::time::Instant;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("micro-lockfile-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("auth.json")
    }

    #[test]
    fn the_lock_is_released_when_it_is_dropped() {
        let target = scratch("release");
        let held = FileLock::acquire(&target).expect("first take");
        assert!(lock_path(&target).exists());
        drop(held);
        FileLock::acquire(&target).expect("and it can be taken again");
    }

    #[test]
    fn a_second_holder_waits_rather_than_walking_in() {
        let target = scratch("contended");
        let held = FileLock::acquire(&target).expect("first take");

        let releasing = std::thread::spawn(move || {
            sleep(Duration::from_millis(120));
            drop(held);
        });

        let waited = Instant::now();
        let second = FileLock::acquire(&target).expect("the waiter gets in");
        assert!(waited.elapsed() >= Duration::from_millis(100), "it waited");
        drop(second);
        releasing.join().unwrap();
    }

    #[tokio::test]
    async fn async_acquire_does_not_deadlock_and_releases_on_drop() {
        let target = scratch("async");
        let held = FileLock::acquire_async(&target).await.expect("first take");
        drop(held);
        let second = FileLock::acquire_async(&target).await.expect("second take");
        drop(second);
    }
}
