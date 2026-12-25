//! One writer at a time, per file.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::Weak;

/// The active locks handed out so far, one per canonical path.
fn locks() -> &'static Mutex<HashMap<PathBuf, Weak<tokio::sync::Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(Default::default)
}

fn canonical_key(path: &Path) -> PathBuf {
    if path.is_absolute() {
        micro_sandbox::resolve_path(Path::new("/"), path)
    } else {
        let cwd = std::env::current_dir().unwrap_or_default();
        micro_sandbox::resolve_path(&cwd, path)
    }
}

/// Wait for this file to be nobody else's, and hold it until the guard is dropped.
pub async fn hold(path: &Path) -> tokio::sync::OwnedMutexGuard<()> {
    let key = canonical_key(path);
    let lock = {
        let mut held = locks()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        held.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = held.get(&key).and_then(Weak::upgrade) {
            existing
        } else {
            let fresh = Arc::new(tokio::sync::Mutex::new(()));
            held.insert(key, Arc::downgrade(&fresh));
            fresh
        }
    };
    lock.lock_owned().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_writer_at_a_time_per_file() {
        let path = std::env::temp_dir().join("micro-mutations-shared.txt");
        let counter = Arc::new(tokio::sync::Mutex::new(0u32));
        let mut running = Vec::new();

        for _ in 0..8 {
            let path = path.clone();
            let counter = Arc::clone(&counter);
            running.push(tokio::spawn(async move {
                let _held = hold(&path).await;

                let seen = *counter.lock().await;
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                *counter.lock().await = seen + 1;
            }));
        }

        for task in running {
            task.await.unwrap();
        }
        assert_eq!(*counter.lock().await, 8, "no write was lost");
    }

    /// Different files are not held up by each other.
    #[tokio::test]
    async fn different_files_do_not_wait_on_each_other() {
        let first = hold(Path::new("/tmp/micro-mutations-a")).await;

        let second = hold(Path::new("/tmp/micro-mutations-b")).await;
        drop((first, second));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_aliases_share_the_same_lock() {
        let base = std::env::temp_dir().join("micro-mutations-symlink");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let target = base.join("target.txt");
        let alias = base.join("alias.txt");
        std::fs::write(&target, "hi").unwrap();
        std::os::unix::fs::symlink(&target, &alias).unwrap();

        let guard = hold(&target).await;
        let waiting = tokio::spawn(async move {
            let _second = hold(&alias).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(!waiting.is_finished(), "alias must wait on target's lock");
        drop(guard);
        waiting.await.unwrap();
    }

    #[tokio::test]
    async fn idle_lock_entries_are_pruned() {
        let unique = std::env::temp_dir().join("micro-mutations-prune-me.txt");
        let key = canonical_key(&unique);
        let guard = hold(&unique).await;
        drop(guard);

        let other = hold(&std::env::temp_dir().join("micro-mutations-prune-trigger.txt")).await;
        let still_present = locks()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(&key);
        drop(other);
        assert!(!still_present, "idle entry should be pruned");
    }
}
