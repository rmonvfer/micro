use super::*;
use crate::{
    components::{Label, LabelColor, ListItem, TruncateText},
    composer_menus::match_names,
    mentions::{FileIndex, FileIndexes},
    picker::{Picker, PickerDelegate},
    settings_page::navigation::{search_settings, SearchResult},
    theme::{DynamicSpacing, LabelSize},
};
use gpui::{DismissEvent, SharedString};
use std::sync::Arc;

#[derive(Clone)]
enum TargetItem {
    Action(fn(&mut Workspace, &mut Window, &mut Context<Workspace>)),
    Thread(TabId),
    Project(PathBuf),
    Setting(SearchResult),
    File(PathBuf),
}

#[derive(Clone)]
struct Item {
    title: String,
    detail: String,
    target: TargetItem,
}

struct Commands {
    owner: WeakEntity<Workspace>,
    items: Vec<Item>,
    files: Option<Arc<FileIndex>>,
    matches: Vec<Item>,
    selected: usize,
}

impl Workspace {
    pub(super) fn toggle_focus_mode(
        &mut self,
        _: &ToggleFocusMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_mode = !self.focus_mode;
        self.details_popover_open = false;
        self.context_menu = None;
        self.sidebar_hovered_thread = None;
        self.focus_active(window, cx);
        if !self.focus_mode {
            self.focus_restored_panel(window, cx);
            if self.terminal_open
                && self.terminal_maximized
                && let Some(terminal) = self.active.as_ref().and_then(|thread| {
                    self.terminal_surface(thread.entity_id(), TerminalDock::Bottom)
                })
            {
                window.focus(&terminal.focus_handle(cx), cx);
            }
        }
        cx.notify();
    }

    fn palette_items(&self, window: &Window, cx: &App) -> Vec<Item> {
        let mut items = Vec::new();
        let mut command = |title: &str, shortcut: Option<&dyn gpui::Action>, action| {
            items.push(Item {
                title: title.into(),
                detail: shortcut
                    .and_then(|action| window.highest_precedence_binding_for_action(action))
                    .map(|binding| {
                        binding
                            .keystrokes()
                            .iter()
                            .map(|key| key.unparse(cx.platform_info().os))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default(),
                target: TargetItem::Action(action),
            })
        };
        command(
            if self.focus_mode {
                "Exit focus mode"
            } else {
                "Enter focus mode"
            },
            Some(&ToggleFocusMode),
            |w, window, cx| w.toggle_focus_mode(&ToggleFocusMode, window, cx),
        );
        if self.active_project(cx).is_some() {
            command(
                if self.conversation_layout(cx).is_some() {
                    "Show one conversation"
                } else {
                    "Split conversations"
                },
                Some(&ToggleConversationSplit),
                |w, window, cx| w.toggle_conversation_split(&ToggleConversationSplit, window, cx),
            );
        }
        command("New thread", Some(&NewThread), |w, window, cx| {
            w.new_thread(&NewThread, window, cx)
        });
        command("Add project", Some(&AddProject), |w, window, cx| {
            w.add_project(&AddProject, window, cx)
        });
        command("Settings", Some(&OpenSettings), |w, window, cx| {
            w.open_settings(&OpenSettings, window, cx)
        });
        command(
            "Browse earlier sessions",
            Some(&OpenEarlierSession),
            |w, window, cx| w.open_session_picker(&OpenEarlierSession, window, cx),
        );
        command(
            "Filter threads",
            Some(&FocusSidebarFilter),
            |w, window, cx| w.focus_sidebar_filter(&FocusSidebarFilter, window, cx),
        );
        command("Next thread", Some(&NextThread), |w, window, cx| {
            w.next_thread(&NextThread, window, cx)
        });
        command("Previous thread", Some(&PreviousThread), |w, window, cx| {
            w.previous_thread(&PreviousThread, window, cx)
        });
        command("Open browser", None, |w, window, cx| {
            w.select_surface(SurfaceTab::Browser(0), window, cx)
        });
        command("Toggle sidebar", Some(&ToggleSidebar), |w, window, cx| {
            w.toggle_sidebar(&ToggleSidebar, window, cx)
        });
        command(
            "Toggle thread details",
            Some(&ToggleThreadDetails),
            Workspace::toggle_thread_details,
        );
        command(
            "Toggle right panel",
            Some(&ToggleRightPanel),
            Workspace::toggle_surface_panel,
        );
        command("Toggle terminal", Some(&ToggleTerminal), |w, window, cx| {
            w.toggle_terminal(&ToggleTerminal, window, cx)
        });
        if self.active_project(cx).is_some() {
            command("Review changes", None, |w, window, cx| {
                w.select_surface(SurfaceTab::Diff, window, cx)
            });
            command("Browse files", None, |w, window, cx| {
                w.select_surface(SurfaceTab::Files, window, cx)
            });
            command(
                "New worktree thread",
                Some(&NewWorktreeThread),
                |w, window, cx| w.new_worktree_thread(&NewWorktreeThread, window, cx),
            );
        }
        items.extend(self.layout.ordered_tabs().into_iter().filter_map(|id| {
            let thread = self.threads.get(&id)?;
            Some(Item {
                title: self.thread_title(thread, cx),
                detail: format!("Thread · {}", place_name(thread.read(cx))),
                target: TargetItem::Thread(id),
            })
        }));
        items.extend(self.recent_projects.iter().map(|path| Item {
            title: store::project_name(path),
            detail: format!("New thread · {}", shorten_home(path)),
            target: TargetItem::Project(path.clone()),
        }));
        items
    }

    pub(crate) fn open_palette(
        &mut self,
        _: &OpenPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let return_focus = self.menu_return_focus(window, cx);
        self.context_menu = None;
        self.details_popover_open = false;
        if let Some((view, _)) = self
            .active
            .as_ref()
            .and_then(|thread| self.views.get(&thread.entity_id()))
        {
            view.update(cx, |view, cx| view.close_menu(window, cx));
        }
        let root = self
            .active_project(cx)
            .and_then(|_| self.active.as_ref().map(|t| t.read(cx).cwd()));
        let commands = Commands {
            owner: cx.weak_entity(),
            items: self.palette_items(window, cx),
            files: root
                .as_ref()
                .and_then(|path| cx.default_global::<FileIndexes>().get(path)),
            matches: Vec::new(),
            selected: 0,
        };
        let picker = cx.new(|cx| Picker::new(commands, window, cx));
        if let Some(path) = root.filter(|path| cx.default_global::<FileIndexes>().begin_build(path))
        {
            let weak = picker.downgrade();
            cx.spawn_in(window, async move |_, cx| {
                let root = path.clone();
                let index = cx
                    .background_executor()
                    .spawn(async move { FileIndex::build(&root) })
                    .await;
                let files = cx.update(|_, cx| {
                    let cache = cx.default_global::<FileIndexes>();
                    cache.finish_build(path.clone(), index);
                    cache.get(&path)
                });
                let _ = weak.update_in(cx, |picker, window, cx| {
                    let selected = picker
                        .delegate
                        .matches
                        .get(picker.delegate.selected)
                        .filter(|_| picker.delegate.selected > 0)
                        .map(|item| (item.title.clone(), item.detail.clone()));
                    picker.delegate.files = files.ok().flatten();
                    picker.refresh_preserving_scroll(window, cx);
                    if let Some((title, detail)) = selected
                        && let Some(ix) = picker
                            .delegate
                            .matches
                            .iter()
                            .position(|item| item.title == title && item.detail == detail)
                    {
                        picker.set_selected_index(ix, None, true, window, cx);
                    }
                });
            })
            .detach();
        }
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |this, _, _: &DismissEvent, window, cx| {
                this.session_picker = None;
                this.restore_navigation_focus(return_focus.as_ref(), window, cx);
                cx.notify();
            },
        );
        window.focus(&picker.focus_handle(cx), cx);
        self.session_picker = Some((picker.into(), subscription));
        cx.notify();
    }

    fn choose_command(&mut self, target: TargetItem, window: &mut Window, cx: &mut Context<Self>) {
        self.session_picker = None;
        self.focus_active(window, cx);
        match target {
            TargetItem::Action(run) => run(self, window, cx),
            TargetItem::Thread(id) => {
                if let Some(thread) = self.threads.get(&id).cloned() {
                    self.activate(thread, window, cx);
                }
            }
            TargetItem::Project(path) => self.start_default_thread(Some(path), window, cx),
            TargetItem::Setting(result) => {
                self.open_settings(&OpenSettings, window, cx);
                if let Some((page, _)) = &self.settings_page {
                    page.update(cx, |page, cx| page.open_search_result(result, window, cx));
                }
            }
            TargetItem::File(path) => {
                if let Some(thread) = self.active.as_ref() {
                    let root = thread.read(cx).cwd();
                    self.retarget_files(&root, window, cx);
                    if let Some(tab) = self.install_preview(root.join(path), cx) {
                        self.select_surface(tab, window, cx);
                    }
                }
            }
        }
        cx.notify();
    }
}

impl PickerDelegate for Commands {
    type ListItem = AnyElement;
    fn match_count(&self) -> usize {
        self.matches.len()
    }
    fn selected_index(&self) -> usize {
        self.selected
    }
    fn set_selected_index(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.selected = ix;
        cx.notify();
    }
    fn placeholder_text(&self) -> SharedString {
        "Search actions, threads, projects, settings and files".into()
    }
    fn search_icon(&self) -> bool {
        true
    }
    fn update_matches(&mut self, query: &str, _: &mut Window, _: &mut Context<Picker<Self>>) {
        let query = query.trim();
        self.selected = 0;
        if query.is_empty() {
            self.matches.clone_from(&self.items);
            return;
        }
        self.matches = match_names(self.items.iter().map(|i| i.title.as_str()), query)
            .into_iter()
            .map(|m| self.items[m.index].clone())
            .collect();
        self.matches
            .extend(search_settings(query).into_iter().map(|result| Item {
                title: result.label.into(),
                detail: format!("Settings · {}", result.section.label()),
                target: TargetItem::Setting(result),
            }));
        if let Some(files) = &self.files {
            self.matches
                .extend(files.search(query, 50).into_iter().filter_map(|found| {
                    let entry = &files.entries()[found.index];
                    (!entry.is_dir).then(|| Item {
                        title: entry.name().into(),
                        detail: if entry.dir().is_empty() {
                            "File".into()
                        } else {
                            format!("File · {}", entry.dir())
                        },
                        target: TargetItem::File(entry.path.clone().into()),
                    })
                }));
        }
        let lower = query.to_lowercase();
        self.matches.sort_by_key(|item| {
            let title = item.title.to_lowercase();
            (
                title != lower,
                !title.starts_with(&lower),
                !title.contains(&lower),
            )
        });
    }
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        if let Some(item) = self.matches.get(self.selected) {
            let _ = self.owner.update(cx, |workspace, cx| {
                workspace.choose_command(item.target.clone(), window, cx)
            });
        }
    }
    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        let theme = cx.theme();
        let item = self.matches.get(ix)?;
        Some(
            ListItem::new(("command", ix))
                .inset(true)
                .selected(selected)
                .start_slot(icon(
                    match item.target {
                        TargetItem::Action(_) => "zap",
                        TargetItem::Project(_) => "folder",
                        TargetItem::Setting(_) => "settings",
                        TargetItem::File(_) => "file",
                        TargetItem::Thread(_) => "message-square-text",
                    },
                    crate::theme::IconSize::Small.rems(),
                    theme.text_muted,
                ))
                .content(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate_text()
                                .child(item.title.clone()),
                        )
                        .when(matches!(item.target, TargetItem::Action(_)), |row| {
                            row.child(
                                crate::components::KeyBinding::new(item.detail.clone())
                                    .render(theme),
                            )
                        })
                        .when(!matches!(item.target, TargetItem::Action(_)), |row| {
                            row.child(
                                Label::new(item.detail.clone())
                                    .size(LabelSize::Small)
                                    .color(LabelColor::Muted)
                                    .render(theme)
                                    .max_w(gpui::relative(0.45))
                                    .truncate_text(),
                            )
                        }),
                )
                .render(theme)
                .role(gpui::Role::ListBoxOption)
                .aria_label(item.title.clone())
                .aria_selected(selected)
                .into_any_element(),
        )
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{automations, bind_keys, engine};

    #[test]
    fn palette_opens_files_and_settings_and_focus_preserves_panel_layout() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("needle.rs"), "fn main() {}").unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(dir.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
            bind_keys(cx);
            cx.set_reduce_motion(true);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        cx.simulate_resize(gpui::size(px(1320.), px(840.)));
        workspace.update_in(cx, |w, window, cx| {
            w.start_thread(Some(dir.path().into()), false, window, cx);
            w.sidebar_open = true;
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-shift-p");
        cx.run_until_parked();
        cx.simulate_keystrokes("n e e d l e enter");
        cx.run_until_parked();
        workspace.read_with(cx, |w, _| {
            assert!(matches!(w.surface_tab, SurfaceTab::File(_)))
        });
        assert!(cx.debug_bounds("surface-drawer").is_some());
        cx.simulate_keystrokes("cmd-alt-f");
        cx.run_until_parked();
        workspace.read_with(cx, |w, _| assert!(w.focus_mode && w.sidebar_open));
        assert!(cx.debug_bounds("surface-drawer").is_none());
        assert!(cx.debug_bounds("sidebar-drawer").is_none());
        assert!(cx.debug_bounds("resize-sidebar").is_none());
        cx.simulate_keystrokes("cmd-shift-p e x i t space f o c u s enter");
        cx.run_until_parked();
        assert!(cx.debug_bounds("surface-drawer").is_some());
        assert!(cx.debug_bounds("sidebar-drawer").is_some());
        cx.simulate_keystrokes("cmd-shift-p escape");
        workspace.read_with(cx, |w, _| assert!(w.session_picker.is_none()));
        cx.simulate_keystrokes("cmd-shift-p a p p e a r a n c e enter");
        cx.run_until_parked();
        workspace.read_with(cx, |w, _| {
            assert!(w.settings_open() && w.session_picker.is_none())
        });
    }
}
