//! Runs futures on the agent's Tokio runtime and hands their results back as GPUI tasks.
//!
//! Adapted from the `gpui_tokio` crate in Zed (Copyright Zed Industries, Inc., Apache-2.0).

use std::future::Future;

use gpui::{App, AppContext, Global, Task};
use tokio::{runtime::Handle, task::AbortHandle};

pub use tokio::task::JoinError;

/// Makes `handle` the runtime that `Tokio::spawn` runs futures on.
pub fn init_from_handle(cx: &mut App, handle: Handle) {
    // Under GPUI's `TestScheduler`, waking a `background_spawn` task from a Tokio worker thread
    // triggers `Backtrace::new()` while holding the scheduler lock unless parking is allowed.
    #[cfg(test)]
    cx.background_executor().allow_parking();
    cx.set_global(GlobalTokio { handle });
}

struct GlobalTokio {
    handle: Handle,
}

impl Global for GlobalTokio {}

/// Aborts the Tokio task when the GPUI task awaiting it is dropped.
struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub struct Tokio;

impl Tokio {
    /// Spawns `future` on Tokio's thread pool and returns its result through a GPUI task.
    /// Dropping the GPUI task cancels the Tokio task.
    pub fn spawn<C, Fut, R>(cx: &C, future: Fut) -> Task<Result<R, JoinError>>
    where
        C: AppContext,
        Fut: Future<Output = R> + Send + 'static,
        R: Send + 'static,
    {
        cx.read_global(|tokio: &GlobalTokio, cx| {
            let join_handle = tokio.handle.spawn(future);
            let cancel = AbortOnDrop(join_handle.abort_handle());
            cx.background_spawn(async move {
                let result = join_handle.await;
                // Aborting a finished task does nothing.
                drop(cancel);
                result
            })
        })
    }

    /// Like `spawn`, for futures that return an `anyhow::Result`; a panicked or
    /// cancelled task becomes an error.
    pub fn spawn_result<C, Fut, R>(cx: &C, future: Fut) -> Task<anyhow::Result<R>>
    where
        C: AppContext,
        Fut: Future<Output = anyhow::Result<R>> + Send + 'static,
        R: Send + 'static,
    {
        cx.read_global(|tokio: &GlobalTokio, cx| {
            let join_handle = tokio.handle.spawn(future);
            let cancel = AbortOnDrop(join_handle.abort_handle());
            cx.background_spawn(async move {
                let result = join_handle.await?;
                drop(cancel);
                result
            })
        })
    }
}
