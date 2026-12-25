use super::*;

impl Workspace {
    pub(super) fn active_worktree(&self, cx: &App) -> Option<(Entity<Thread>, Worktree)> {
        let thread = self.active.clone()?;
        let worktree = thread.read(cx).state.worktree.clone()?;
        Some((thread, worktree))
    }

    /// Commit the thread's work and merge its branch back.
    pub(crate) fn merge_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some((thread, worktree)) = self.active_worktree(cx) else {
            return;
        };
        let title = self.thread_title(&thread, cx);
        let answer = window.prompt(
            PromptLevel::Info,
            &format!("Merge {} into {}?", worktree.branch, worktree.base),
            Some("The worktree's changes are committed, then merged into the repository."),
            &["Merge", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let merging = worktree.clone();
            let merged = cx
                .background_executor()
                .spawn(async move { git::merge_worktree(&merging, &title) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match merged {
                Ok(()) => {
                    if let Some(diff) = &this.diff {
                        diff.update(cx, |diff, cx| diff.refresh(cx));
                    }
                    this.offer_worktree_removal(thread, worktree, window, cx);
                }
                Err(error) => inform(window, cx, "Couldn't merge", &error),
            });
        })
        .detach();
    }

    /// After merging, offer to delete the worktree and move the thread back
    /// to the repository itself.
    pub(super) fn offer_worktree_removal(
        &mut self,
        thread: Entity<Thread>,
        worktree: Worktree,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = window.prompt(
            PromptLevel::Info,
            "Merged",
            Some("Remove the worktree? The thread carries on in the repository."),
            &["Remove", "Keep"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.leave_worktree(&thread, window, cx);
            });
            let removed = cx
                .background_executor()
                .spawn(async move { git::discard_worktree(&worktree) })
                .await;
            if let Err(error) = removed {
                let _ = this.update_in(cx, |_, window, cx| {
                    inform(window, cx, "Couldn't remove the worktree", &error)
                });
            }
        })
        .detach();
    }

    /// Point a thread back at its project and restart its session there.
    pub(super) fn leave_worktree(
        &mut self,
        thread: &Entity<Thread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = thread.entity_id();
        thread.update(cx, |thread, cx| {
            thread.shut_down();
            thread.state.worktree = None;
            if thread.state.session_id.is_some() {
                thread.ensure_started(cx);
            } else {
                thread.refresh_model_metadata(cx);
            }
        });
        self.terminals.retain(|(owner, _), _| *owner != id);
        self.retarget_panels(window, cx);
        self.state_changed(cx);
    }

    pub(crate) fn open_pull_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some((thread, worktree)) = self.active_worktree(cx) else {
            return;
        };
        let title = self.thread_title(&thread, cx);
        cx.spawn_in(window, async move |_, cx| {
            let opened = cx
                .background_executor()
                .spawn(async move { git::open_pull_request(&worktree, &title) })
                .await;
            let _ = cx.update(|window, cx| match opened {
                Ok(url) => cx.open_url(&url),
                Err(error) => inform(window, cx, "Couldn't open a pull request", &error),
            });
        })
        .detach();
    }

    /// Delete the thread's worktree and branch, and the thread with them.
    pub(crate) fn discard_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        let Some((thread, worktree)) = self.active_worktree(cx) else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard this worktree?",
            Some(&format!(
                "{}\n\nThe folder, its branch {}, and every change in it are deleted, and the thread is archived.",
                shorten_home(&worktree.path),
                worktree.branch
            )),
            &["Discard", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.forget_thread(&thread, window, cx);
            });
            let removed = cx
                .background_executor()
                .spawn(async move { git::discard_worktree(&worktree) })
                .await;
            if let Err(error) = removed {
                let _ = this.update_in(cx, |_, window, cx| {
                    inform(window, cx, "Couldn't discard the worktree", &error)
                });
            }
        })
        .detach();
    }
}

/// Tell the user an operation failed; no answer is needed.
pub(super) fn inform(window: &mut Window, cx: &mut App, title: &str, error: &anyhow::Error) {
    let detail = format!("{error:#}");
    let _acknowledged = window.prompt(PromptLevel::Warning, title, Some(&detail), &["OK"], cx);
}
