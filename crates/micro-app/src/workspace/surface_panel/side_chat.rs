use super::*;
use crate::{
    engine,
    store::{SideChatOrigin, ThreadState},
    tabs::TabStyle,
    thread::Thread,
    workspace::{inform, tab_id},
};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct SideChats {
    pub(super) parents: HashMap<TabId, String>,
    forking: HashSet<String>,
}

impl Workspace {
    pub(super) fn can_start_side_chat(&self, cx: &gpui::App) -> bool {
        self.compare.is_none()
            && self.active.as_ref().is_some_and(|thread| {
                let state = &thread.read(cx).state;
                state.delegated_by.is_none()
                    && state.side_chat.is_none()
                    && !self.surface_tools.side_chats.forking.contains(&state.key)
            })
    }

    pub(crate) fn side_chat_visible(&self, id: TabId, cx: &gpui::App) -> bool {
        self.compare.is_none()
            && self.threads.contains_key(&id)
            && self.active.as_ref().is_some_and(|parent| {
                tab_id(parent) != id
                    && self.surface_tools.side_chats.parents.get(&id)
                        == Some(&parent.read(cx).state.key)
            })
    }

    pub(crate) fn can_open_side_chat(&self, thread: &Entity<Thread>) -> bool {
        self.compare.is_none() && self.active.as_ref().is_some_and(|parent| parent != thread)
    }

    pub(crate) fn open_side_chat(
        &mut self,
        thread: Entity<Thread>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(parent) = self.active.as_ref() else {
            return;
        };
        if !self.can_open_side_chat(&thread) || !self.threads.contains_key(&tab_id(&thread)) {
            return;
        }
        let parent_key = parent.read(cx).state.key.clone();
        let id = tab_id(&thread);
        self.surface_tools.side_chats.parents.insert(id, parent_key);
        self.context_menu = None;
        self.details_popover_open = false;
        self.unread.remove(&thread.entity_id());
        self.select_surface(SurfaceTab::SideChat(id), window, cx);
    }

    pub(super) fn start_side_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_start_side_chat(cx) {
            return;
        }
        let Some(parent) = self.active.clone() else {
            return;
        };
        let owner = parent.read(cx);
        let parent_key = owner.state.key.clone();
        if let Some(existing) = self
            .threads
            .values()
            .find(|thread| {
                thread
                    .read(cx)
                    .state
                    .side_chat
                    .as_ref()
                    .is_some_and(|origin| origin.parent_key == parent_key && !origin.started)
            })
            .cloned()
        {
            self.open_side_chat(existing, window, cx);
            return;
        }
        let mut state = side_chat_state(owner);
        let project = owner.project.clone();
        let Some(session_id) = owner.state.session_id.clone() else {
            let child = self.add_side_chat(project, state, cx);
            self.open_side_chat(child, window, cx);
            return;
        };
        let cwd = owner.cwd();
        let store = engine::session_store(cx).clone();
        let cleanup_store = store.clone();
        self.surface_tools
            .side_chats
            .forking
            .insert(parent_key.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = crate::tokio_bridge::Tokio::spawn(cx, async move {
                fork_at_head(&store, &session_id, &cwd).await
            })
            .await
            .map_err(anyhow::Error::from)
            .and_then(|result| result);
            let mut unclaimed = result.as_ref().ok().cloned();
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace
                    .surface_tools
                    .side_chats
                    .forking
                    .remove(&parent_key);
                match result {
                    Ok(_) if !workspace.threads.contains_key(&tab_id(&parent)) => {}
                    Ok(_) => {
                        state.session_id = unclaimed.take();
                        let child = workspace.add_side_chat(project, state, cx);
                        if workspace.active.as_ref() == Some(&parent)
                            && workspace.panel_display != PanelDisplay::Hidden
                        {
                            workspace.open_side_chat(child, window, cx);
                        } else if let Some(panel) =
                            workspace.inactive_thread_panels.get_mut(&parent_key)
                            && panel.display != PanelDisplay::Hidden
                        {
                            let tab = SavedSurface::SideChat {
                                parent: parent_key,
                                thread: child.read(cx).state.key.clone(),
                            };
                            panel.tabs.push(tab.clone());
                            panel.selected = Some(tab);
                            panel.display = PanelDisplay::Tabs;
                        }
                    }
                    Err(error) => inform(window, cx, "Couldn't open side chat", &error),
                }
                workspace.state_changed(cx);
            });
            if let Some(id) = unclaimed {
                crate::tokio_bridge::Tokio::spawn(cx, discard_unused_fork(cleanup_store, id))
                    .await
                    .ok();
            }
        })
        .detach();
    }

    pub(crate) fn start_side_question(
        &mut self,
        parent: &Entity<Thread>,
        text: String,
        images: Vec<usize>,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active.as_ref() != Some(parent) || !self.can_start_side_chat(cx) {
            return;
        }
        let Some((view, _)) = self.views.get(&parent.entity_id()) else {
            return;
        };
        let view = view.clone();
        let owner = parent.read(cx);
        let parent_key = owner.state.key.clone();
        let mut state = side_chat_state(owner);
        let project = owner.project.clone();
        let session_id = owner.state.session_id.clone();
        let cwd = owner.cwd();
        let store = engine::session_store(cx).clone();
        let cleanup_store = store.clone();
        let parent = parent.clone();
        self.surface_tools
            .side_chats
            .forking
            .insert(parent_key.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = match session_id {
                Some(session_id) => crate::tokio_bridge::Tokio::spawn(cx, async move {
                    fork_at_head(&store, &session_id, &cwd).await
                })
                .await
                .map_err(anyhow::Error::from)
                .and_then(|result| result)
                .map(Some),
                None => Ok(None),
            };
            let mut unclaimed = result.as_ref().ok().cloned().flatten();
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace
                    .surface_tools
                    .side_chats
                    .forking
                    .remove(&parent_key);
                match result {
                    Ok(_) => {
                        if !workspace.threads.contains_key(&tab_id(&parent)) {
                            workspace.state_changed(cx);
                            return;
                        }
                        let prompt = view.update(cx, |view, cx| {
                            view.take_side_question(&text, &images, &files, cx)
                        });
                        if let Some(prompt) = prompt {
                            state.session_id = unclaimed.take();
                            let child = workspace.add_side_chat(project, state, cx);
                            if let Some(prompt) = prompt {
                                child.update(cx, |thread, cx| thread.send_prompt(prompt, cx));
                            }
                            if workspace.active.as_ref() == Some(&parent) {
                                workspace.open_side_chat(child, window, cx);
                            } else if let Some(panel) =
                                workspace.inactive_thread_panels.get_mut(&parent_key)
                            {
                                let tab = SavedSurface::SideChat {
                                    parent: parent_key.clone(),
                                    thread: child.read(cx).state.key.clone(),
                                };
                                panel.tabs.push(tab.clone());
                                panel.selected = Some(tab);
                                panel.display = PanelDisplay::Tabs;
                            }
                        }
                    }
                    Err(error) => inform(window, cx, "Couldn't open side chat", &error),
                }
                workspace.state_changed(cx);
            });
            if let Some(id) = unclaimed {
                crate::tokio_bridge::Tokio::spawn(cx, discard_unused_fork(cleanup_store, id))
                    .await
                    .ok();
            }
        })
        .detach();
    }

    fn add_side_chat(
        &mut self,
        project: PathBuf,
        state: ThreadState,
        cx: &mut Context<Self>,
    ) -> Entity<Thread> {
        let child = self.add_thread_entity(project, state, cx);
        self.layout
            .add_tab(tab_id(&child), TabStyle::default(), None);
        child
    }

    pub(crate) fn drop_thread_surfaces(&mut self, thread: &Entity<Thread>, cx: &gpui::App) {
        let id = tab_id(thread);
        let key = &thread.read(cx).state.key;
        self.inactive_thread_panels.remove(key);
        for panel in self.inactive_thread_panels.values_mut() {
            panel.remove_tabs(
                |tab| matches!(tab, SavedSurface::SideChat { thread, .. } if thread == key),
            );
        }
        let chats = &mut self.surface_tools.side_chats;
        chats
            .parents
            .retain(|child, parent| *child != id && parent != key);
        self.surface_tools.order.retain(|tab| match tab {
            SurfaceTab::SideChat(child) => chats.parents.contains_key(child),
            _ => true,
        });
        if self.surface_tab == SurfaceTab::SideChat(id) {
            let remaining = self.open_surfaces(cx);
            self.surface_tab = remaining.first().copied().unwrap_or(SurfaceTab::Diff);
            if remaining.is_empty() && self.panel_display == PanelDisplay::Tabs {
                self.surface_tools.maximized = false;
            }
        }
    }
}

fn side_chat_state(parent: &Thread) -> ThreadState {
    let mut state = ThreadState::new("Side chat", None);
    state.side_chat = Some(SideChatOrigin {
        parent_key: parent.state.key.clone(),
        cwd: parent.cwd(),
        started: false,
    });
    state.chat = parent.state.chat;
    state.model = parent.state.model.clone().or_else(|| {
        parent
            .info
            .as_ref()
            .map(|info| (info.provider.clone(), info.model_id.clone()))
    });
    state.model_name = state
        .model
        .as_ref()
        .map(|_| parent.model_label().to_owned());
    state.thinking = parent
        .state
        .thinking
        .or_else(|| parent.info.as_ref().map(|info| info.thinking));
    state.access = parent.access();
    state
}

async fn discard_unused_fork(store: micro_session::SessionStore, id: String) {
    if let Err(error) = store.delete(&id).await {
        log::warn!("could not discard unused side chat: {error}");
    }
}

/// Copy the active path into a separately resumable session. The source checkout is never mutated.
async fn fork_at_head(
    store: &micro_session::SessionStore,
    id: &str,
    cwd: &Path,
) -> anyhow::Result<String> {
    let parent = store.load(id).await?.session;
    let fork = store
        .fork_loaded(&parent, cwd, parent.tree().head())
        .await?;
    Ok(fork.id().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Worktree;
    use crate::store::Access;
    #[cfg(feature = "dev-control")]
    use gpui::VisualTestContext;
    use micro_types::{Message, ThinkingLevel};
    #[cfg(feature = "dev-control")]
    use std::{
        io::Cursor,
        time::{Duration, Instant},
    };

    #[cfg(feature = "dev-control")]
    #[test]
    fn closing_and_reopening_the_secondary_view_preserves_the_main_thread_and_child_draft() {
        let directory = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let parent = ThreadState::new("Main thread", None);
        let child = side_chat_state(&Thread::new(directory.path().into(), parent.clone()));
        let saved = crate::store::AppState {
            active_thread: Some(parent.key.clone()),
            entries: [parent, child]
                .into_iter()
                .map(|thread| {
                    crate::store::EntryState::Thread(crate::store::SavedThread {
                        project: directory.path().into(),
                        state: thread,
                        style: TabStyle::default(),
                    })
                })
                .collect(),
            ..Default::default()
        };
        crate::store::save(&store, &saved).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            crate::theme::init(cx);
            crate::automations::init(cx);
            engine::init(store, cx);
            crate::bind_keys(cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        let (main, child) = workspace.read_with(cx, |workspace, cx| {
            let main = workspace.active.as_ref().unwrap().clone();
            let child = workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.side_chat.is_some())
                .unwrap()
                .clone();
            (main, child)
        });
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.open_side_chat(child.clone(), window, cx);
                assert_eq!(workspace.active.as_ref(), Some(&main));
                assert_eq!(workspace.surface_tab, SurfaceTab::SideChat(tab_id(&child)));
            })
        });
        cx.simulate_keystrokes("s i d e");
        let draft = workspace.read_with(cx, |workspace, cx| {
            workspace.views[&child.entity_id()]
                .0
                .read(cx)
                .draft_text(cx)
                .to_owned()
        });
        assert_eq!(draft, "side");
        cx.simulate_keystrokes("cmd-w");
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                assert_eq!(workspace.active.as_ref(), Some(&main));
                assert!(!workspace
                    .open_surfaces(cx)
                    .contains(&SurfaceTab::SideChat(tab_id(&child))));
                assert_eq!(workspace.threads.len(), 2);
                workspace.open_side_chat(child.clone(), window, cx);
                assert_eq!(
                    workspace.views[&child.entity_id()]
                        .0
                        .read(cx)
                        .draft_text(cx),
                    "side"
                );
                assert!(workspace.views[&main.entity_id()]
                    .0
                    .read(cx)
                    .draft_text(cx)
                    .is_empty());
                let other_project = tempfile::tempdir().unwrap();
                let other = workspace.add_thread_entity(
                    other_project.path().into(),
                    ThreadState::new("Another project", None),
                    cx,
                );
                workspace.open_side_chat(other.clone(), window, cx);
                assert_eq!(workspace.surface_tab, SurfaceTab::SideChat(tab_id(&other)));
                assert_eq!(workspace.active.as_ref(), Some(&main));
                assert!(!workspace.can_open_side_chat(&main));
            })
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn side_question_keeps_draft_on_fork_failure_and_transfers_it_on_success() {
        fn wait_for(
            cx: &mut VisualTestContext,
            stage: &str,
            mut ready: impl FnMut(&mut VisualTestContext) -> bool,
        ) {
            let start = Instant::now();
            loop {
                cx.run_until_parked();
                if ready(cx) {
                    return;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(8),
                    "side question timed out: {stage}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let original = Message::user("Parent context");
        let parent_id = runtime.block_on(async {
            let mut session = store.create(directory.path(), "test/model").await.unwrap();
            session.append(&original).await.unwrap();
            session.id().to_owned()
        });
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            crate::theme::init(cx);
            crate::automations::init(cx);
            engine::init(store.clone(), cx);
            crate::bind_keys(cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        let (parent, view) = workspace.update_in(cx, |workspace, window, cx| {
            let mut state = ThreadState::new("Parent", None);
            state.session_id = Some(parent_id.clone());
            workspace.push_thread(
                directory.path().join("missing-workspace"),
                state,
                window,
                cx,
            );
            let parent = workspace.active.clone().unwrap();
            let view = workspace.views[&parent.entity_id()].0.clone();
            (parent, view)
        });
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        view.update(cx, |view, cx| {
            view.side_question_test_draft("/side explain", Some(png.into_inner()), cx)
        });
        wait_for(cx, "image preparation", |cx| {
            view.read_with(cx, |view, _| view.side_question_test_ready())
        });
        parent.update(cx, |thread, _| {
            thread.state.session_id = Some("missing-session".into())
        });
        view.update(cx, |view, cx| view.side_question_test_submit(cx));
        wait_for(cx, "failed fork", |cx| {
            workspace.read_with(cx, |workspace, _| {
                workspace.surface_tools.side_chats.forking.is_empty()
            })
        });
        view.read_with(cx, |view, cx| {
            assert_eq!(view.draft_text(cx), "/side explain");
            assert_eq!(view.side_question_test_images(), 1);
        });
        parent.update(cx, |thread, _| {
            thread.state.session_id = Some(parent_id.clone())
        });
        view.update(cx, |view, cx| view.side_question_test_submit(cx));
        wait_for(cx, "child creation", |cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .threads
                    .values()
                    .any(|thread| thread.read(cx).state.side_chat.is_some())
            })
        });
        let child = workspace.read_with(cx, |workspace, cx| {
            workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.side_chat.is_some())
                .unwrap()
                .clone()
        });
        view.read_with(cx, |view, cx| {
            assert_eq!(view.draft_text(cx), "");
            assert_eq!(view.side_question_test_images(), 0);
        });
        let child_id = child.read_with(cx, |thread, _| thread.state.session_id.clone().unwrap());
        let fork = runtime.block_on(store.load(&child_id)).unwrap();
        assert_eq!(
            fork.session.meta().parent.as_deref(),
            Some(parent_id.as_str())
        );
        assert_eq!(fork.messages.first(), Some(&original));
        wait_for(cx, "child unsent draft", |cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .views
                    .get(&child.entity_id())
                    .is_some_and(|(view, _)| {
                        let view = view.read(cx);
                        view.draft_text(cx) == "explain" && view.side_question_test_images() == 1
                    })
            })
        });
    }

    #[test]
    fn child_uses_the_parent_checkout_without_owning_its_worktree() {
        let checkout = PathBuf::from("/example/checkout");
        let mut source = ThreadState::new(
            "Parent",
            Some(Worktree {
                path: checkout.clone(),
                branch: "topic".into(),
                base: "main".into(),
                repository: "/example/repo".into(),
            }),
        );
        source.model = Some(("anthropic".into(), "opus".into()));
        source.thinking = Some(ThinkingLevel::High);
        source.access = Some(Access::ReadOnly);
        let thread = Thread::new("/example/repo".into(), source);
        let state = side_chat_state(&thread);
        assert_ne!(thread.state.key, state.key);
        assert_eq!(thread.state.model, state.model);
        assert_eq!(thread.state.thinking, state.thinking);
        assert_eq!(thread.state.access, state.access);
        assert!(state.worktree.is_none());
        assert_eq!(
            state.side_chat.as_ref().unwrap().parent_key,
            thread.state.key
        );
        assert_eq!(Thread::new(thread.project.clone(), state).cwd(), checkout);
    }

    #[tokio::test]
    async fn side_chat_keeps_parent_context_and_writes_its_own_messages() {
        let dir = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(dir.path().join("sessions"));
        let mut parent = store.create(dir.path(), "test-model").await.unwrap();
        let original = Message::user("parent text");
        parent.append(&original).await.unwrap();
        let id = fork_at_head(&store, parent.id(), dir.path()).await.unwrap();
        let mut child = store.load(&id).await.unwrap();
        assert_eq!(child.messages, vec![original]);
        assert_eq!(child.session.meta().parent.as_deref(), Some(parent.id()));
        child
            .session
            .append(&Message::user("child text"))
            .await
            .unwrap();
        assert_eq!(store.load(parent.id()).await.unwrap().messages.len(), 1);
        assert_eq!(store.load(&id).await.unwrap().messages.len(), 2);
    }
}
