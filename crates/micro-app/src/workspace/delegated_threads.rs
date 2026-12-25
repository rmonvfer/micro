use super::*;
use crate::components::menu_item;
use crate::engine;
use crate::settings::SideThreadOpenTarget;

enum ChildDestination {
    Preferred { alternate: bool },
    Panel,
    Main,
}

impl Workspace {
    pub(crate) fn thread_for_session(&self, id: &str, cx: &App) -> Option<Entity<Thread>> {
        self.threads
            .values()
            .find(|thread| thread.read(cx).state.session_id.as_deref() == Some(id))
            .cloned()
    }

    pub(crate) fn open_delegated_thread(
        &mut self,
        parent: &Entity<Thread>,
        id: String,
        alternate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_child_session(
            parent,
            id,
            ChildDestination::Preferred { alternate },
            window,
            cx,
        );
    }

    fn open_child_session(
        &mut self,
        parent: &Entity<Thread>,
        id: String,
        destination: ChildDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(parent_id) = parent.read(cx).state.session_id.clone() else {
            return;
        };
        let parent = parent.clone();
        let host = self.active.clone();
        let store = engine::session_store(cx).clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = crate::tokio_bridge::Tokio::spawn_result(cx, async move {
                store
                    .read_tree(&id)
                    .await?
                    .child_activity(&id)
                    .filter(|activity| activity.parent_session_id == parent_id)
                    .context("This session does not belong to the parent thread.")
            })
            .await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                if workspace.active != host || workspace.settings_open() {
                    return;
                }
                let activity = match result {
                    Ok(activity) => activity,
                    Err(error) => return inform(window, cx, "Couldn't open subagent", &error),
                };
                let child = workspace
                    .thread_for_session(&activity.session_id, cx)
                    .unwrap_or_else(|| {
                        let owner = parent.read(cx);
                        let project = owner.project.clone();
                        let mut state = ThreadState::new(
                            activity.task.lines().next().unwrap_or("Subagent"),
                            None,
                        );
                        state.chat = owner.state.chat;
                        state.session_id = Some(activity.session_id);
                        state.delegated_by = Some(activity.parent_session_id);
                        state.model = Some((activity.provider, activity.model));
                        state.thinking = activity.thinking;
                        let thread = workspace.add_thread_entity(project, state, cx);
                        workspace
                            .layout
                            .add_tab(tab_id(&thread), TabStyle::default(), None);
                        thread
                    });
                match destination {
                    ChildDestination::Preferred { alternate } => {
                        workspace.open_side_thread(child, alternate, window, cx);
                    }
                    ChildDestination::Panel => {
                        child.update(cx, |child, cx| child.ensure_started(cx));
                        workspace.open_side_chat(child, window, cx);
                    }
                    ChildDestination::Main => {
                        child.update(cx, |child, cx| child.ensure_started(cx));
                        workspace.activate(child, window, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn open_child_session_menu(
        &mut self,
        parent: TabId,
        session_id: String,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenu {
            kind: MenuKind::ChildSession(parent, session_id),
            position,
            return_focus: window.focused(cx),
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn render_child_session_menu(
        &self,
        parent: TabId,
        session_id: &str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let parent = self.threads.get(&parent)?.clone();
        let panel_parent = parent.clone();
        let panel_id = session_id.to_owned();
        let main_id = panel_id.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .when(self.active.is_some(), |menu| {
                    menu.child(
                        menu_item(
                            "open-child-in-panel",
                            "messages-square",
                            "Open in side panel",
                            theme,
                        )
                        .debug_selector(|| "open-child-in-panel".into())
                        .on_click(cx.listener(
                            move |workspace, _, window, cx| {
                                workspace.close_context_menu(cx);
                                workspace.open_child_session(
                                    &panel_parent,
                                    panel_id.clone(),
                                    ChildDestination::Panel,
                                    window,
                                    cx,
                                );
                            },
                        )),
                    )
                })
                .child(
                    menu_item(
                        "open-child-in-main",
                        "arrow-up-right",
                        "Open in main view",
                        theme,
                    )
                    .debug_selector(|| "open-child-in-main".into())
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        workspace.close_context_menu(cx);
                        workspace.open_child_session(
                            &parent,
                            main_id.clone(),
                            ChildDestination::Main,
                            window,
                            cx,
                        );
                    })),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn open_side_thread(
        &mut self,
        thread: Entity<Thread>,
        alternate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if thread.read(cx).state.delegated_by.is_some() {
            thread.update(cx, |thread, cx| thread.ensure_started(cx));
        }
        let prefer_panel =
            SettingsStore::get(cx).side_thread_open_target == SideThreadOpenTarget::Panel;
        if prefer_panel != alternate && self.can_open_side_chat(&thread) {
            self.open_side_chat(thread, window, cx);
        } else {
            self.activate(thread, window, cx);
        }
    }

    pub(crate) fn open_parent_thread(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(parent) = self.thread_for_session(&id, cx) {
            if Some(&parent) == self.active.as_ref()
                && matches!(self.surface_tab, SurfaceTab::SideChat(_))
            {
                self.close_surface(self.surface_tab, window, cx);
            }
            self.activate(parent, window, cx);
            return;
        }
        let store = engine::session_store(cx).clone();
        cx.spawn_in(window, async move |this, cx| {
            let meta =
                crate::tokio_bridge::Tokio::spawn_result(
                    cx,
                    async move { Ok(store.meta(&id).await?) },
                )
                .await;
            let _ = this.update_in(cx, |workspace, window, cx| match meta {
                Ok(meta) => workspace.open_saved_session(SavedSession::from(&meta), window, cx),
                Err(error) => inform(window, cx, "Couldn't open parent thread", &error),
            });
        })
        .detach();
    }

    pub(super) fn resolve_saved_thread(
        &mut self,
        saved: SavedSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = engine::session_store(cx).clone();
        let id = saved.id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = crate::tokio_bridge::Tokio::spawn_result(cx, async move {
                Ok(store
                    .read_tree(&id)
                    .await?
                    .child_activity(&id)
                    .map(|child| child.parent_session_id))
            })
            .await;
            let _ = this.update_in(cx, |workspace, window, cx| match result {
                Ok(parent) => workspace.show_saved_thread(saved, parent, window, cx),
                Err(error) => inform(window, cx, "Couldn't open session", &error),
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Entry;
    use gpui::VisualTestContext;
    use micro_session::SessionStore;
    use micro_types::{ChildAgentActivity, ChildAgentStatus, Message};

    fn wait_for(cx: &mut VisualTestContext, mut ready: impl FnMut(&mut VisualTestContext) -> bool) {
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            if ready(cx) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "Session reader timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn externally_running_child_opens_beside_parent_and_stays_read_only_when_reopened() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("sessions"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (parent_id, child_id, saved) = rt.block_on(async {
            let mut parent = store.create(directory.path(), "test/model").await.unwrap();
            parent
                .append(&Message::user("Parent question"))
                .await
                .unwrap();
            let mut child = store
                .create_child(parent.id(), directory.path(), "test/model")
                .await
                .unwrap();
            child
                .append(&Message::user("Read the test report"))
                .await
                .unwrap();
            let activity = ChildAgentActivity {
                session_id: child.id().to_owned(),
                parent_session_id: parent.id().to_owned(),
                tool_call_id: "delegate-tool".into(),
                task: "Read the test report".into(),
                provider: "test".into(),
                model: "model".into(),
                thinking: None,
                started_at: 1000,
                finished_at: None,
                status: ChildAgentStatus::Running,
                error: None,
            };
            child
                .append_custom(
                    ChildAgentActivity::CHILD_RECORD,
                    serde_json::to_value(activity).unwrap(),
                )
                .await
                .unwrap();
            (
                parent.id().to_owned(),
                child.id().to_owned(),
                SavedSession::from(child.meta()),
            )
        });

        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(store.clone(), cx);
            crate::bind_keys(cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        let source = workspace.update_in(cx, |workspace, window, cx| {
            let mut state = ThreadState::new("Parent question", None);
            state.session_id = Some(parent_id.clone());
            workspace.push_thread(directory.path().to_owned(), state, window, cx);
            let thread = workspace.active.clone().unwrap();
            workspace.open_delegated_thread(&thread, child_id.clone(), false, window, cx);
            thread
        });
        wait_for(cx, |cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .thread_for_session(&child_id, cx)
                    .is_some_and(|thread| thread.read(cx).child_activity.is_some())
            })
        });
        let child = workspace.read_with(cx, |workspace, cx| {
            let thread = workspace.thread_for_session(&child_id, cx).unwrap();
            assert_eq!(workspace.surface_tab, SurfaceTab::SideChat(tab_id(&thread)));
            assert_eq!(workspace.active.as_ref(), Some(&source));
            assert!(workspace.show_in_sidebar(tab_id(&source), cx));
            assert!(!workspace.show_in_sidebar(tab_id(&thread), cx));
            assert!(matches!(thread.read(cx).transcript.entries.first(), Some(Entry::User {text, ..}) if text == "Read the test report"));
            thread
        });
        workspace.update_in(cx, |workspace, _, cx| {
            workspace
                .thread_search
                .update(cx, |search, cx| search.set_text("Read the test report", cx));
            assert!(workspace.visible_rows(cx).is_empty());
            workspace
                .thread_search
                .update(cx, |search, cx| search.set_text("", cx));
        });
        assert!(cx.debug_bounds("subagent-composer").is_none());
        crate::panel_motion::settle_panels(cx);
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.close_surface(SurfaceTab::SideChat(tab_id(&child)), window, cx);
        });
        crate::panel_motion::settle_panels(cx);
        assert!(
            workspace.read_with(cx, |workspace, _| workspace.active.as_ref()
                == Some(&source))
        );
        let open_menu =
            |workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
                workspace.open_child_session_menu(
                    tab_id(&source),
                    child_id.clone(),
                    gpui::point(px(100.), px(100.)),
                    window,
                    cx,
                );
            };
        workspace.update_in(cx, open_menu);
        cx.run_until_parked();
        assert!(cx.debug_bounds("open-child-in-main").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(workspace.read_with(cx, |workspace, _| workspace.context_menu.is_none()));
        assert!(cx.debug_bounds("open-child-in-main").is_none());
        workspace.update_in(cx, open_menu);
        cx.run_until_parked();
        let panel = cx.debug_bounds("open-child-in-panel").unwrap().center();
        cx.simulate_click(panel, gpui::Modifiers::default());
        wait_for(cx, |cx| {
            workspace.read_with(cx, |workspace, _| {
                workspace.active.as_ref() == Some(&source)
                    && workspace.panel_display == PanelDisplay::Tabs
                    && workspace.surface_tab == SurfaceTab::SideChat(tab_id(&child))
            }) && cx.debug_bounds("open-parent-thread").is_none()
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.close_surface(SurfaceTab::SideChat(tab_id(&child)), window, cx);
        });
        crate::panel_motion::settle_panels(cx);
        workspace.update_in(cx, open_menu);
        cx.run_until_parked();
        let main = cx.debug_bounds("open-child-in-main").unwrap().center();
        cx.simulate_click(main, gpui::Modifiers::default());
        wait_for(cx, |cx| {
            workspace.read_with(cx, |workspace, _| workspace.active.as_ref() == Some(&child))
        });
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.sidebar_selection(cx), Some(tab_id(&source)));
            assert!(!workspace.show_in_sidebar(tab_id(&child), cx));
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.forget_thread(&child, window, cx);
            workspace.open_saved_session(saved, window, cx);
        });
        wait_for(cx, |cx| {
            workspace.read_with(cx, |workspace, cx| {
                workspace
                    .active
                    .as_ref()
                    .is_some_and(|active| active.read(cx).child_activity.is_some())
            })
        });
        workspace.update_in(cx, |workspace, _, cx| {
            let active = workspace.active.clone().unwrap();
            assert_eq!(
                active.read(cx).state.delegated_by.as_deref(),
                Some(parent_id.as_str())
            );
            assert!(!workspace.show_in_sidebar(tab_id(&active), cx));
            active.update(cx, |thread, cx| {
                thread.send("Should never be enqueued".into(), cx)
            });
            assert!(!active.read(cx).child_accepts_input());
            assert!(active.read(cx).is_running());
        });
        assert_eq!(
            rt.block_on(store.read_tree(&child_id))
                .unwrap()
                .entries()
                .len(),
            1
        );
    }
}
