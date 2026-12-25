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

    /// Send `prompt` to a fresh thread per model, each in a worktree of its
    /// own off the project's repository, gathered in a group named after
    /// the prompt. The thread it was written in is left as it is.
    pub(super) fn run_attempts(
        &mut self,
        origin: &Entity<Thread>,
        prompt: Prompt,
        models: Vec<Option<(String, String)>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let origin = origin.read(cx);
        let project = origin.project.clone();
        let access = origin.state.access;
        let title = run_title(&prompt.text);
        let labels: Vec<String> = (0..models.len())
            .map(|index| worktree_label(&title, attempt_letter(index)))
            .collect();
        let worktree_options = WorktreeOptions::from(SettingsStore::get(cx));
        self.creating_worktree = Some(project.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let repository = project.clone();
            let created = cx
                .background_executor()
                .spawn(async move { create_worktrees(&repository, &labels, &worktree_options) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.creating_worktree = None;
                match created {
                    Ok(worktrees) => {
                        let mut attempts = Vec::new();
                        for (index, (model, worktree)) in
                            models.into_iter().zip(worktrees).enumerate()
                        {
                            let letter = attempt_letter(index);
                            let mut state =
                                ThreadState::new(attempt_title(&title, letter), Some(worktree));
                            state.access = access;
                            attempts.push((state, letter, model));
                        }
                        this.start_attempts(project, title, prompt, attempts, window, cx);
                    }
                    Err(error) => inform(window, cx, "Couldn't create the attempts", &error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Add the threads of a run to a group of their own at the top of the
    /// sidebar, send each the prompt with its model, and open the first.
    #[allow(clippy::type_complexity)]
    pub(super) fn start_attempts(
        &mut self,
        project: PathBuf,
        title: String,
        prompt: Prompt,
        attempts: Vec<(ThreadState, char, Option<(String, String)>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let run = compare_view::new_run_id();
        let mut group = None;
        let mut first = None;
        for (mut state, letter, model) in attempts {
            state.attempt = Some(Attempt {
                run: run.clone(),
                letter,
            });
            let thread = self.add_thread_entity(project.clone(), state, cx);
            let id = tab_id(&thread);
            self.layout.add_tab(id, TabStyle::default(), group);
            if group.is_none() {
                self.layout.move_tab(id, TabDestination::Start);
                group = Some(self.layout.group_tab(id, title.clone()));
            }
            thread.update(cx, |thread, cx| {
                if let Some((provider, id)) = model {
                    thread.set_model(provider, id, cx);
                }
                thread.send_prompt(prompt.clone(), cx);
            });
            first.get_or_insert(thread);
        }
        if let Some(first) = first {
            self.activate(first, window, cx);
        }
    }

    /// The threads of a run, in letter order.
    pub(crate) fn run_threads(&self, run: &str, cx: &App) -> Vec<Entity<Thread>> {
        let threads: Vec<(Entity<Thread>, Option<Attempt>)> = self
            .layout
            .ordered_tabs()
            .into_iter()
            .filter_map(|id| self.threads.get(&id))
            .map(|thread| (thread.clone(), thread.read(cx).state.attempt.clone()))
            .collect();
        run_members(&threads, run)
    }

    /// The run whose attempts a group holds.
    pub(crate) fn group_run(&self, group: GroupId, cx: &App) -> Option<String> {
        let group = self.layout.group(group)?;
        compare_view::group_run(
            group
                .tabs()
                .iter()
                .filter_map(|id| self.threads.get(id))
                .map(|thread| thread.read(cx).state.attempt.as_ref()),
        )
    }

    /// The run the compare page shows, while it is open.
    pub(crate) fn compared_run(&self, cx: &App) -> Option<String> {
        self.compare
            .as_ref()
            .map(|(compare, _)| compare.read(cx).run().to_string())
    }

    /// Lay the attempts of `run` side by side in place of the thread.
    pub(crate) fn open_compare(
        &mut self,
        run: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        if self.compared_run(cx).as_deref() == Some(run.as_str()) {
            return;
        }
        let threads = self.run_threads(&run, cx);
        let Some(first) = threads.first() else {
            return;
        };
        let title = self
            .layout
            .group_of(tab_id(first))
            .and_then(|group| self.layout.group(group))
            .map(|group| group.name.clone())
            .unwrap_or_else(|| self.thread_title(first, cx));
        let compare = cx.new(|cx| CompareView::new(run, title, threads, cx));
        let subscription =
            cx.subscribe_in(&compare, window, |this, _, event, window, cx| match event {
                CompareEvent::Pick(thread) => this.pick_attempt(thread.clone(), window, cx),
                CompareEvent::Open(thread) => this.activate(thread.clone(), window, cx),
                CompareEvent::Close => this.close_compare(window, cx),
            });
        window.focus(&compare.focus_handle(cx), cx);
        self.settings_page = None;
        self.compare = Some((compare, subscription));
        cx.notify();
    }

    pub(crate) fn close_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.compare.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Merge one attempt into the branch its run started from, then delete
    /// the other attempts: their threads, worktrees, and branches.
    pub(super) fn pick_attempt(
        &mut self,
        picked: Entity<Thread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &picked.read(cx).state;
        let (Some(worktree), Some(attempt)) = (state.worktree.clone(), state.attempt.clone())
        else {
            return;
        };
        let others: Vec<Entity<Thread>> = self
            .run_threads(&attempt.run, cx)
            .into_iter()
            .filter(|thread| *thread != picked)
            .collect();
        let title = self.thread_title(&picked, cx);
        let merged = "Its changes are committed, then merged into the repository.";
        let detail = match others.len() {
            0 => merged.to_string(),
            1 => format!(
                "{merged} The other attempt is discarded: its thread, worktree, and branch are deleted."
            ),
            count => format!(
                "{merged} The other {count} attempts are discarded: their threads, worktrees, and branches are deleted."
            ),
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Merge attempt {} into {}?", attempt.letter, worktree.base),
            Some(&detail),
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
            if let Err(error) = merged {
                let _ = this.update_in(cx, |_, window, cx| {
                    inform(window, cx, "Couldn't merge", &error)
                });
                return;
            }
            let discarded = this.update_in(cx, |this, window, cx| {
                picked.update(cx, |thread, cx| {
                    thread.state.attempt = None;
                    cx.emit(ThreadEvent::StateChanged);
                });
                this.activate(picked.clone(), window, cx);
                if let Some(diff) = &this.diff {
                    diff.update(cx, |diff, cx| diff.refresh(cx));
                }
                let worktrees: Vec<Worktree> = others
                    .iter()
                    .filter_map(|thread| thread.read(cx).state.worktree.clone())
                    .collect();
                for thread in &others {
                    this.forget_thread(thread, window, cx);
                }
                worktrees
            });
            let Ok(worktrees) = discarded else {
                return;
            };
            let removed = cx
                .background_executor()
                .spawn(async move {
                    worktrees
                        .iter()
                        .map(git::discard_worktree)
                        .collect::<anyhow::Result<Vec<()>>>()
                })
                .await;
            if let Err(error) = removed {
                let _ = this.update_in(cx, |_, window, cx| {
                    inform(window, cx, "Couldn't remove an attempt's worktree", &error)
                });
            }
        })
        .detach();
    }
}

/// Create a worktree of `repository` per label, or none: a failure removes
/// those already made.
pub(super) fn create_worktrees(
    repository: &Path,
    labels: &[String],
    options: &WorktreeOptions,
) -> anyhow::Result<Vec<Worktree>> {
    let mut created = Vec::new();
    for label in labels {
        match git::create_worktree(repository, label, options) {
            Ok(worktree) => created.push(worktree),
            Err(error) => {
                for worktree in &created {
                    if let Err(cleanup) = git::discard_worktree(worktree) {
                        log::warn!("failed to remove {}: {cleanup:#}", worktree.path.display());
                    }
                }
                return Err(error);
            }
        }
    }
    Ok(created)
}

/// Tell the user an operation failed; no answer is needed.
pub(super) fn inform(window: &mut Window, cx: &mut App, title: &str, error: &anyhow::Error) {
    let detail = format!("{error:#}");
    let _acknowledged = window.prompt(PromptLevel::Warning, title, Some(&detail), &["OK"], cx);
}
