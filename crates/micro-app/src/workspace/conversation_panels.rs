use gpui::{Role, SharedString};

use super::surface_panel::DraggedSurface;
use super::*;
use crate::{
    components::{focus_ring, tooltip, DragPreview, FadeText, IconButton},
    sidebar::DraggedThread,
    store::ConversationPanel,
    theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize, TAB_BAR_HEIGHT},
};

const MIN_PANEL_WIDTH: Pixels = px(320.);

#[derive(Clone)]
struct DraggedConversation {
    thread: TabId,
    title: SharedString,
}

impl ConversationPanel {
    fn remove(&mut self, key: &str) {
        let Some(index) = self.tabs.iter().position(|tab| tab == key) else {
            return;
        };
        self.tabs.remove(index);
        if self.selected.as_deref() == Some(key) {
            self.selected = self.tabs.get(index).or_else(|| self.tabs.last()).cloned();
        }
    }

    fn select(&mut self, key: &str) {
        if !self.tabs.iter().any(|tab| tab == key) {
            self.tabs.push(key.to_owned());
        }
        self.selected = Some(key.to_owned());
    }
}

impl ProjectConversations {
    pub(super) fn contains(&self, key: &str) -> bool {
        self.panels
            .iter()
            .any(|panel| panel.tabs.iter().any(|tab| tab == key))
    }

    pub(super) fn remove(&mut self, key: &str) {
        for panel in &mut self.panels {
            panel.remove(key);
        }
    }

    pub(super) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.focused = self.focused.min(self.panels.len() - 1);
        let mut seen = HashSet::new();
        for panel in &mut self.panels {
            panel
                .tabs
                .retain(|key| keep(key) && seen.insert(key.clone()));
            if panel
                .selected
                .as_ref()
                .is_none_or(|key| !panel.tabs.contains(key))
            {
                panel.selected = panel.tabs.first().cloned();
            }
        }
    }

    fn select(&mut self, key: &str) {
        if let Some(index) = self
            .panels
            .iter()
            .position(|panel| panel.tabs.iter().any(|tab| tab == key))
        {
            self.focused = index;
        }
        self.panels[self.focused].select(key);
    }

    fn move_tab(&mut self, key: &str, target: usize, target_key: Option<&str>) {
        if target_key == Some(key) {
            return;
        }
        let index = target_key.and_then(|target_key| {
            self.panels[target]
                .tabs
                .iter()
                .position(|tab| tab == target_key)
        });
        self.remove(key);
        let panel = &mut self.panels[target];
        let index = index.unwrap_or(panel.tabs.len()).min(panel.tabs.len());
        panel.tabs.insert(index, key.to_owned());
        self.select(key);
    }
}

impl Workspace {
    pub(super) fn conversation_layout(&self, cx: &App) -> Option<&ProjectConversations> {
        let thread = self.active.as_ref()?.read(cx);
        if thread.state.chat {
            return None;
        }
        self.project_conversations
            .get(&thread.project)
            .filter(|layout| layout.split)
    }

    fn conversation_thread(&self, key: &str, cx: &App) -> Option<Entity<Thread>> {
        self.threads
            .values()
            .find(|thread| thread.read(cx).state.key == key)
            .cloned()
    }

    pub(super) fn conversation_shown(&self, thread: &Entity<Thread>, cx: &App) -> bool {
        !self.focus_mode
            && !self.surface_tools.maximized
            && !self.terminal_maximized
            && self.conversation_layout(cx).is_some_and(|layout| {
                let key = thread.read(cx).state.key.as_str();
                layout
                    .panels
                    .iter()
                    .any(|panel| panel.selected.as_deref() == Some(key))
            })
    }

    pub(super) fn select_conversation(&mut self, thread: &Entity<Thread>, cx: &App) {
        let thread = thread.read(cx);
        if let Some(layout) = self.project_conversations.get_mut(&thread.project)
            && layout.split
            && !thread.state.chat
        {
            layout.select(&thread.state.key);
        }
    }

    pub(super) fn conversation_kept(&self, thread: &Entity<Thread>, cx: &App) -> bool {
        let thread = thread.read(cx);
        self.project_conversations
            .get(&thread.project)
            .is_some_and(|layout| layout.contains(&thread.state.key))
    }

    pub(super) fn next_conversation(&self, cx: &App) -> Option<Entity<Thread>> {
        let layout = self.conversation_layout(cx)?;
        [layout.focused, 1 - layout.focused]
            .into_iter()
            .find_map(|index| {
                self.conversation_thread(layout.panels[index].selected.as_deref()?, cx)
            })
    }

    pub(super) fn focus_conversation_panel(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open() || self.focus_mode {
            return;
        }
        if let Some(layout) = self.conversation_layout(cx)
            && let Some(key) = &layout.panels[index].selected
            && let Some(thread) = self.conversation_thread(key, cx)
            && self.active.as_ref() != Some(&thread)
        {
            self.activate_conversation(thread, false, window, cx);
        }
    }

    pub(super) fn toggle_conversation_split(
        &mut self,
        _: &ToggleConversationSplit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.active.clone() else {
            return;
        };
        let Some(project) = self.active_project(cx) else {
            return;
        };
        let layout = self.project_conversations.entry(project).or_default();
        layout.split = !layout.split || self.focus_mode;
        if layout.split {
            layout.select(&thread.read(cx).state.key);
            self.focus_mode = false;
            self.terminal_maximized = false;
            self.surface_tools.maximized = false;
        }
        self.focus_active(window, cx);
        self.state_changed(cx);
    }

    fn new_panel_conversation(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.active_project(cx) else {
            return;
        };
        let Some(layout) = self.project_conversations.get_mut(&project) else {
            return;
        };
        layout.focused = index;
        self.start_default_thread(Some(project), window, cx);
    }

    fn move_conversation(
        &mut self,
        id: TabId,
        target: usize,
        target_key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.threads.get(&id).cloned() else {
            return;
        };
        let Some(project) = self.active_project(cx) else {
            return;
        };
        let owner = thread.read(cx);
        if owner.project != project || owner.state.chat {
            return;
        }
        let Some(layout) = self.project_conversations.get_mut(&project) else {
            return;
        };
        layout.move_tab(&owner.state.key, target, target_key);
        self.activate(thread, window, cx);
    }

    fn move_side_conversation(
        &mut self,
        id: TabId,
        target: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.side_chat_visible(id, cx)
            || self.threads.get(&id).is_none_or(|thread| {
                let thread = thread.read(cx);
                thread.state.chat || self.active_project(cx).as_ref() != Some(&thread.project)
            })
        {
            return;
        }
        self.close_surface(SurfaceTab::SideChat(id), window, cx);
        self.move_conversation(id, target, None, window, cx);
    }

    fn close_conversation_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.get(&id).cloned() else {
            return;
        };
        let Some(project) = self.active_project(cx) else {
            return;
        };
        let Some(layout) = self.project_conversations.get_mut(&project) else {
            return;
        };
        layout.remove(&thread.read(cx).state.key);
        if self.active.as_ref() == Some(&thread) {
            if let Some(next) = self.next_conversation(cx) {
                self.activate(next, window, cx);
            } else if let Some(layout) = self.project_conversations.get_mut(&project) {
                layout.split = false;
            }
        }
        self.state_changed(cx);
    }

    pub(super) fn render_conversation_panels(
        &mut self,
        width: Pixels,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.focus_mode {
            return None;
        }
        let layout = self.conversation_layout(cx)?.clone();
        let stacked = width < MIN_PANEL_WIDTH * 2.;
        let pane_width = if stacked { width } else { width / 2. };
        let project = self.active_project(cx)?;
        let keys: HashSet<_> = layout
            .panels
            .iter()
            .flat_map(|panel| panel.tabs.iter().map(String::as_str))
            .collect();
        let threads: HashMap<_, _> = self
            .threads
            .values()
            .filter_map(|thread| {
                let owner = thread.read(cx);
                (owner.project == project && keys.contains(owner.state.key.as_str()))
                    .then(|| (owner.state.key.clone(), thread.clone()))
            })
            .collect();
        let mut panels = div()
            .id("conversation-panels")
            .size_full()
            .flex()
            .when(stacked, |panels| panels.flex_col());
        for (index, panel) in layout.panels.into_iter().enumerate() {
            let selected = panel.selected.as_ref().and_then(|key| threads.get(key));
            let view = selected.map(|thread| {
                let view = self.thread_view(thread, window, cx);
                view.update(cx, |chat, cx| chat.set_canvas_width(pane_width, false, cx));
                view
            });
            let active_tab = panel
                .tabs
                .iter()
                .position(|key| panel.selected.as_ref() == Some(key));
            let hover = theme.ghost_hover;
            let mut tabs = div()
                .id(("conversation-tabs", index))
                .role(Role::TabList)
                .aria_label("Conversation tabs")
                .flex()
                .flex_1()
                .h_full()
                .min_w_0()
                .items_center()
                .gap(theme.spacing(DynamicSpacing::Base04))
                .overflow_x_scroll();
            for (position, key) in panel.tabs.into_iter().enumerate() {
                let Some(thread) = threads.get(&key) else {
                    continue;
                };
                let id = tab_id(thread);
                let title: SharedString = self.thread_title(thread, cx).into();
                let selected = active_tab == Some(position);
                let group = SharedString::from(format!("conversation-{index}-{position}"));
                let bar_background = theme.tab_bar_background;
                let background = if selected {
                    theme.tab_active_background
                } else {
                    bar_background
                };
                let hover_background = bar_background.blend(theme.ghost_hover);
                let pressed_background = bar_background.blend(theme.ghost_element_active);
                let ring = theme.border_focused;
                let close = IconButton::new("close", "x")
                    .size(ButtonSize::Compact)
                    .icon_size(IconSize::XSmall)
                    .render(theme)
                    .aria_label("Close conversation tab")
                    .tooltip(tooltip("Close conversation tab"))
                    .when(!selected, |button| {
                        button
                            .opacity(0.55)
                            .group_hover(group.clone(), |style| style.opacity(1.))
                    })
                    .on_click(cx.listener(move |workspace, _, window, cx| {
                        cx.stop_propagation();
                        workspace.close_conversation_tab(id, window, cx);
                    }));
                tabs = tabs.child(
                    div()
                        .id(("conversation-tab", position))
                        .group(group.clone())
                        .role(Role::Tab)
                        .aria_selected(selected)
                        .aria_label(title.clone())
                        .tab_index(0)
                        .debug_selector(move || format!("conversation-tab-{index}-{position}"))
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(ButtonSize::Default.rems())
                        .max_w(gpui::rems(12.5))
                        .pl(theme.spacing(DynamicSpacing::Base06))
                        .pr(theme.spacing(DynamicSpacing::Base02))
                        .gap(theme.spacing(DynamicSpacing::Base04))
                        .rounded(theme::sizes::RADIUS_SM)
                        .border_1()
                        .border_color(if selected {
                            theme.hairline()
                        } else {
                            background.opacity(0.)
                        })
                        .bg(background)
                        .text_size(LabelSize::Small.rems())
                        .text_color(if selected {
                            theme.text
                        } else {
                            theme.text_muted
                        })
                        .cursor_pointer()
                        .focus_visible(move |style| style.shadow(focus_ring(ring, 1.)))
                        .when(!selected, |tab| {
                            tab.hover(move |style| style.bg(hover_background))
                                .active(move |style| style.bg(pressed_background))
                        })
                        .child(
                            FadeText::new(title.clone(), background)
                                .group(
                                    group,
                                    if selected {
                                        background
                                    } else {
                                        hover_background
                                    },
                                    if selected {
                                        background
                                    } else {
                                        pressed_background
                                    },
                                )
                                .render(),
                        )
                        .child(close)
                        .tooltip(tooltip(title.clone()))
                        .on_click(cx.listener(move |workspace, _, window, cx| {
                            if let Some(thread) = workspace.threads.get(&id).cloned() {
                                workspace.activate(thread, window, cx);
                            }
                        }))
                        .on_mouse_up(
                            MouseButton::Middle,
                            cx.listener(move |workspace, _, window, cx| {
                                cx.stop_propagation();
                                workspace.close_conversation_tab(id, window, cx);
                            }),
                        )
                        .on_drag(
                            DraggedConversation { thread: id, title },
                            |drag, _, _, cx| {
                                cx.new(|_| DragPreview {
                                    label: drag.title.clone(),
                                    icon: "message-square-text".into(),
                                })
                            },
                        )
                        .drag_over::<DraggedConversation>(move |tab, _, _, _| tab.bg(hover))
                        .on_drop(cx.listener(
                            move |workspace, drag: &DraggedConversation, window, cx| {
                                cx.stop_propagation();
                                workspace.move_conversation(
                                    drag.thread,
                                    index,
                                    Some(&key),
                                    window,
                                    cx,
                                );
                            },
                        )),
                );
            }
            panels = panels.child(
                div()
                    .id(("conversation-panel", index))
                    .role(Role::Region)
                    .aria_label(if index == 0 {
                        "First conversation panel"
                    } else {
                        "Second conversation panel"
                    })
                    .debug_selector(move || format!("conversation-panel-{index}"))
                    .track_focus(&self.conversation_focus[index])
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .border_color(theme.border)
                    .when(index == 1, |panel| {
                        if stacked {
                            panel.border_t_1()
                        } else {
                            panel.border_l_1()
                        }
                    })
                    .drag_over::<DraggedConversation>(move |panel, _, _, _| panel.bg(hover))
                    .on_drop(cx.listener(
                        move |workspace, drag: &DraggedConversation, window, cx| {
                            workspace.move_conversation(drag.thread, index, None, window, cx);
                        },
                    ))
                    .on_drop(
                        cx.listener(move |workspace, drag: &DraggedThread, window, cx| {
                            workspace.move_conversation(drag.id, index, None, window, cx);
                        }),
                    )
                    .on_drop(
                        cx.listener(move |workspace, drag: &DraggedSurface, window, cx| {
                            if let SurfaceTab::SideChat(id) = drag.tab {
                                workspace.move_side_conversation(id, index, window, cx);
                            }
                        }),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("conversation-tab-bar-{index}"))
                            .w_full()
                            .h(theme.spacing(TAB_BAR_HEIGHT))
                            .flex()
                            .flex_none()
                            .items_center()
                            .px(theme.spacing(DynamicSpacing::Base06))
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .bg(theme.tab_bar_background)
                            .border_b_1()
                            .border_color(theme.hairline())
                            .child(tabs)
                            .child(
                                IconButton::new("new-conversation", "plus")
                                    .size(ButtonSize::Default)
                                    .icon_size(IconSize::Small)
                                    .render(theme)
                                    .debug_selector(move || format!("new-conversation-{index}"))
                                    .aria_label("New thread in this panel")
                                    .tooltip(tooltip("New thread in this panel"))
                                    .on_click(cx.listener(move |workspace, _, window, cx| {
                                        workspace.new_panel_conversation(index, window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .when_some(view, |body, view| {
                                body.capture_any_mouse_down(cx.listener(
                                    move |workspace, _, window, cx| {
                                        workspace.focus_conversation_panel(index, window, cx);
                                    },
                                ))
                                .child(view)
                            })
                            .when(selected.is_none(), |body| {
                                body.flex()
                                    .items_center()
                                    .justify_center()
                                    .p(theme.spacing(DynamicSpacing::Base12))
                                    .text_color(theme.text_muted)
                                    .child("Drag a project thread here or start a new one.")
                            }),
                    ),
            );
        }
        Some(panels.into_any_element())
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use gpui::{Modifiers, TestAppContext};

    use super::*;
    use crate::{automations, engine};

    #[test]
    fn conversation_tabs_move_between_panels_and_restore_by_project() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path();
        let other_project = project.join("another-project");
        std::fs::create_dir(&other_project).unwrap();
        let sessions = micro_session::SessionStore::new(project.join("sessions"));
        let first = ThreadState::new("First conversation", None);
        let second = ThreadState::new("Second conversation", None);
        let other = ThreadState::new("Other project conversation", None);
        let state = AppState {
            active_thread: Some(first.key.clone()),
            entries: [
                (&first, project),
                (&second, project),
                (&other, &other_project),
            ]
            .into_iter()
            .map(|(state, project)| {
                EntryState::Thread(SavedThread {
                    project: project.to_path_buf(),
                    state: state.clone(),
                    style: TabStyle::default(),
                })
            })
            .collect(),
            ..Default::default()
        };
        store::save(&sessions, &state).unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.join("settings.json"), cx);
            SettingsStore::update(cx, |settings| {
                settings.panel_animation_duration_ms = 0;
                settings.shell_integration = false;
            });
            theme::init(cx);
            automations::init(cx);
            engine::init(sessions, cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        cx.simulate_resize(gpui::size(px(1320.), px(900.)));
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.toggle_conversation_split(&ToggleConversationSplit, window, cx);
            let thread = workspace.conversation_thread(&second.key, cx).unwrap();
            workspace.activate(thread, window, cx);
        });
        let left_bar = cx.debug_bounds("conversation-tab-bar-0").unwrap();
        let right_bar = cx.debug_bounds("conversation-tab-bar-1").unwrap();
        let left_add = cx.debug_bounds("new-conversation-0").unwrap();
        let right_add = cx.debug_bounds("new-conversation-1").unwrap();
        assert_eq!(left_bar.size.height, right_bar.size.height);
        assert!(
            ((left_bar.right() - left_add.right()) - (right_bar.right() - right_add.right())).abs()
                <= px(1.)
        );
        let source = cx.debug_bounds("conversation-tab-0-1").unwrap().center();
        let target = cx.debug_bounds("conversation-panel-1").unwrap().center();
        let modifiers = Modifiers::default();
        cx.simulate_mouse_down(source, MouseButton::Left, modifiers);
        cx.simulate_mouse_move(
            source + gpui::point(px(20.), px(0.)),
            MouseButton::Left,
            modifiers,
        );
        cx.simulate_mouse_move(target, MouseButton::Left, modifiers);
        cx.simulate_mouse_up(target, MouseButton::Left, modifiers);
        workspace.read_with(cx, |workspace, cx| {
            let layout = workspace.conversation_layout(cx).unwrap();
            assert_eq!(layout.panels[0].tabs, std::slice::from_ref(&first.key));
            assert_eq!(layout.panels[1].tabs, std::slice::from_ref(&second.key));
            assert_eq!(layout.focused, 1);
        });
        workspace.update_in(cx, |workspace, window, cx| {
            let first = workspace.conversation_thread(&first.key, cx).unwrap();
            let second = workspace.conversation_thread(&second.key, cx).unwrap();
            workspace.select_surface(SurfaceTab::Browser(0), window, cx);
            let browser = workspace.snapshot_thread_panel(cx).selected;
            assert!(matches!(browser, Some(store::SavedSurface::Browser { .. })));
            workspace.focus_conversation_panel(0, window, cx);
            assert_eq!(workspace.active.as_ref(), Some(&first));
            assert!(workspace.snapshot_thread_panel(cx).selected.is_none());
            workspace.toggle_terminal(&ToggleTerminal, window, cx);
            let terminal = workspace
                .terminal_surface(first.entity_id(), TerminalDock::Bottom)
                .expect("first conversation terminal");
            let TerminalSurface::Ready(terminal) = terminal else {
                panic!("could not start the first conversation terminal");
            };
            workspace.focus_conversation_panel(1, window, cx);
            assert_eq!(workspace.active.as_ref(), Some(&second));
            assert!(!workspace.terminal_open);
            assert_eq!(workspace.snapshot_thread_panel(cx).selected, browser);
            workspace.focus_conversation_panel(0, window, cx);
            assert!(workspace.terminal_open);
            assert!(matches!(
                workspace.terminal_surface(first.entity_id(), TerminalDock::Bottom),
                Some(TerminalSurface::Ready(restored)) if restored == terminal
            ));
            workspace.focus_conversation_panel(1, window, cx);
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.toggle_focus_mode(&ToggleFocusMode, window, cx);
        });
        assert!(cx.debug_bounds("conversation-panel-1").is_none());
        assert!(cx.debug_bounds("exit-focus-mode").is_some());
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.toggle_focus_mode(&ToggleFocusMode, window, cx);
        });
        cx.simulate_resize(gpui::size(px(600.), px(900.)));
        let first_panel = cx.debug_bounds("conversation-panel-0").unwrap();
        let second_panel = cx.debug_bounds("conversation-panel-1").unwrap();
        assert_eq!(first_panel.bottom(), second_panel.top());
        workspace.update_in(cx, |workspace, window, cx| {
            let thread = workspace.conversation_thread(&other.key, cx).unwrap();
            workspace.activate(thread, window, cx);
            assert!(workspace.conversation_layout(cx).is_none());
            let thread = workspace.conversation_thread(&second.key, cx).unwrap();
            workspace.activate(thread, window, cx);
            workspace.save_state(cx);
        });
        let (restored, cx) = app.add_window_view(Workspace::new);
        restored.read_with(cx, |workspace, cx| {
            let layout = workspace.conversation_layout(cx).unwrap();
            assert_eq!(layout.panels[0].selected.as_ref(), Some(&first.key));
            assert_eq!(layout.panels[1].selected.as_ref(), Some(&second.key));
            assert_eq!(layout.focused, 1);
        });
    }
}
