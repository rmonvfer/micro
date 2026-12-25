use super::*;

impl Workspace {
    pub(crate) fn render_context_menu(
        &self,
        viewport_height: Pixels,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let body = match &menu.kind {
            MenuKind::ProjectScope => self.render_project_scope(theme, cx),
            MenuKind::ProjectFolder(project) => self.render_folder_menu(project, theme, cx),
            MenuKind::ProjectSettings(project) => self
                .project_settings_item(project.clone(), theme, cx)
                .into_any_element(),
            MenuKind::NewThread => self.render_new_thread_menu(theme, cx),
            MenuKind::Thread(id) | MenuKind::ThreadTitle(id) => {
                self.render_thread_menu(*id, theme, cx)?
            }
            MenuKind::ChildSession(parent, session_id) => {
                self.render_child_session_menu(*parent, session_id, theme, cx)?
            }
            MenuKind::Group(id) => self.render_group_menu(*id, theme, cx)?,
        };
        Some(context_menu(
            menu.position,
            viewport_height,
            body,
            theme,
            cx,
        ))
    }

    pub(super) fn project_settings_item(
        &self,
        project: PathBuf,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        menu_item("project-settings", "settings", "Project settings", theme)
            .debug_selector(|| "project-settings".into())
            .on_click(cx.listener(move |workspace, _, window, cx| {
                workspace.open_project_settings(project.clone(), window, cx);
            }))
    }

    pub(super) fn render_folder_menu(
        &self,
        path: &Path,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = path.to_path_buf();
        let pinned = self.pinned_projects.contains(&project);
        div()
            .flex()
            .flex_col()
            .child(
                menu_item("project-new-thread", "square-pen", "New thread", theme).on_click(
                    cx.listener({
                        let project = project.clone();
                        move |this, _: &ClickEvent, window, cx| {
                            this.start_default_thread(Some(project.clone()), window, cx);
                        }
                    }),
                ),
            )
            .child(
                menu_item("project-copy-path", "copy", "Copy path", theme).on_click(cx.listener({
                    let path = path.display().to_string();
                    move |this, _: &ClickEvent, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
                        this.close_context_menu(cx);
                    }
                })),
            )
            .child(
                menu_item(
                    "project-pin",
                    "pin",
                    if pinned {
                        "Unpin project"
                    } else {
                        "Pin project"
                    },
                    theme,
                )
                .on_click(cx.listener({
                    let project = project.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        if !this.pinned_projects.remove(&project) {
                            this.pinned_projects.insert(project.clone());
                        }
                        this.close_context_menu(cx);
                        this.state_changed(cx);
                    }
                })),
            )
            .child(
                menu_item("project-reveal", "folder", "Reveal in Finder", theme).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.reveal_path(&project);
                        this.close_context_menu(cx);
                    }),
                ),
            )
            .into_any_element()
    }

    pub(crate) fn matching_projects(&self, cx: &gpui::App) -> Vec<PathBuf> {
        let mut projects = self.folder_list(&self.recent_projects);
        for path in self
            .pinned_projects
            .iter()
            .chain(&self.sidebar_project_scope)
        {
            let folder = self.project_folder(path);
            if !projects.contains(&folder) {
                projects.push(folder);
            }
        }
        for thread in self.threads.values() {
            let thread = thread.read(cx);
            if !thread.state.chat {
                let folder = self.project_folder(&thread.project);
                if !projects.contains(&folder) {
                    projects.push(folder);
                }
            }
        }
        let query = self.project_search.read(cx).text().trim().to_lowercase();
        projects.retain(|project| project.to_string_lossy().to_lowercase().contains(&query));
        if SettingsStore::get(cx).project_order == ProjectOrder::Alphabetical {
            projects.sort_by_cached_key(|project| project_name(project).to_lowercase());
        }
        projects.sort_by_key(|project| !self.pinned_projects.contains(project));
        projects
    }

    pub(super) fn render_project_scope(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let projects = self.matching_projects(cx);
        let searching = !self.project_search.read(cx).text().trim().is_empty();
        let all_selected = self.sidebar_project_scope.is_empty();
        let tick = || icon("check", theme::ICON_SMALL, theme.text_muted);
        div()
            .flex()
            .flex_col()
            .w(px(272.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(32.))
                    .mx(px(4.))
                    .mt(px(4.))
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(theme::RADIUS_MD)
                    .border_1()
                    .border_color(theme.control_border())
                    .bg(theme.control_fill())
                    .child(icon("search", px(16.), theme.text_muted))
                    .child(div().flex_1().min_w_0().child(self.project_search.clone())),
            )
            .child(menu_separator(theme))
            .when(!searching, |menu| {
                menu.child(
                    menu_item("project-scope-all", "layers", "All projects", theme)
                        .child(div().flex_1())
                        .when(all_selected, |item| item.child(tick()))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.sidebar_project_scope.clear();
                            this.sidebar_scroll.set_offset(point(px(0.), px(0.)));
                            this.close_context_menu(cx);
                            this.focus_active(window, cx);
                            this.state_changed(cx);
                        })),
                )
            })
            .when(projects.is_empty() && searching, |menu| {
                menu.child(
                    div()
                        .px(px(8.))
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child("No projects found"),
                )
            })
            .child(
                div()
                    .id("scope-projects")
                    .flex()
                    .flex_col()
                    .max_h(px(232.))
                    .overflow_y_scroll()
                    .children(projects.into_iter().enumerate().map(|(index, project)| {
                        let name = project_name(&project);
                        let selected = self.sidebar_project_scope.contains(&project);
                        let hover = theme.control_hover();
                        let active = theme.control_active();
                        let hairline = theme.hairline();
                        div()
                            .id(("scope-project", index))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(theme::RADIUS_MD)
                            .border_1()
                            .border_color(if selected {
                                hairline
                            } else {
                                gpui::transparent_black()
                            })
                            .cursor_pointer()
                            .text_size(theme::TEXT_SMALL)
                            .when(selected, |item| item.bg(active))
                            .when(!selected, |item| item.hover(move |style| style.bg(hover)))
                            .active(move |style| style.bg(active))
                            .tooltip(tooltip(project.display().to_string()))
                            .child(project_monogram(&name, theme))
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .when(selected, |item| item.child(tick()))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                if event.modifiers().shift {
                                    if let Some(index) = this
                                        .sidebar_project_scope
                                        .iter()
                                        .position(|scope| scope == &project)
                                    {
                                        this.sidebar_project_scope.remove(index);
                                    } else {
                                        this.sidebar_project_scope.push(project.clone());
                                    }
                                } else {
                                    this.sidebar_project_scope = vec![project.clone()];
                                    this.close_context_menu(cx);
                                    this.focus_active(window, cx);
                                }
                                this.sidebar_scroll.set_offset(point(px(0.), px(0.)));
                                this.state_changed(cx);
                            }))
                    })),
            )
            .child(menu_separator(theme))
            .child(
                menu_item("scope-add-project", "folder-plus", "Add project…", theme).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_context_menu(cx);
                        this.add_project(&AddProject, window, cx);
                    }),
                ),
            )
            .child(
                menu_item(
                    "scope-earlier-session",
                    "history",
                    "Open earlier session…",
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_session_picker(&OpenEarlierSession, window, cx);
                })),
            )
            .into_any_element()
    }

    pub(super) fn render_new_thread_menu(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let projects: Vec<_> = self
            .folder_list(&self.recent_projects)
            .into_iter()
            .filter(|project| is_present(project))
            .take(MENU_PROJECTS)
            .collect();
        let has_projects = !projects.is_empty();
        div()
            .flex()
            .flex_col()
            .when(has_projects, |menu| {
                menu.child(menu_caption("Projects", theme))
            })
            .children(projects.into_iter().enumerate().map(|(index, project)| {
                let repository = git::is_repository(&project);
                let in_project = project.clone();
                menu_item(
                    ("menu-project", index),
                    "folder",
                    project_name(&project),
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.start_thread(Some(in_project.clone()), false, window, cx);
                }))
                .child(div().flex_1())
                .when(repository, |item| {
                    item.child(
                        icon_button(("menu-project-worktree", index), "git-branch", theme)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.start_thread(Some(project.clone()), true, window, cx);
                            })),
                    )
                })
            }))
            .when(has_projects, |menu| menu.child(menu_separator(theme)))
            .child(
                menu_item(
                    "menu-chat",
                    "message-square-text",
                    "Chat without a project",
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.start_thread(None, false, window, cx);
                })),
            )
            .child(
                menu_item(
                    "menu-earlier-session",
                    "history",
                    "Open earlier session…",
                    theme,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_session_picker(&OpenEarlierSession, window, cx);
                })),
            )
            .child(
                menu_item("menu-add-project", "folder-plus", "Add project…", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.add_project(&AddProject, window, cx);
                    }))
                    .child(div().flex_1())
                    .child(
                        div()
                            .pl(px(16.))
                            .text_color(theme.text_placeholder)
                            .child("⌘O"),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_thread_menu(
        &self,
        id: TabId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thread = self.threads.get(&id)?.clone();
        let style = self.layout.style(id);
        let current_group = self.layout.group_of(id);
        let other_groups: Vec<(GroupId, String)> = self
            .layout
            .groups()
            .iter()
            .filter(|group| Some(group.id) != current_group)
            .map(|group| (group.id, group.name.clone()))
            .collect();
        let pinned = style.pinned;
        let settled = style.settled;
        let can_mark_unread = !thread.read(cx).is_running() && !thread.read(cx).state.unread;
        let cwd = thread.read(cx).cwd();
        let path = cwd.to_string_lossy().into_owned();
        let session_id = thread.read(cx).state.session_id.clone();
        let branch = thread
            .read(cx)
            .state
            .worktree
            .as_ref()
            .map(|worktree| worktree.branch.clone());
        let project = (!thread.read(cx).state.chat).then(|| thread.read(cx).project.clone());

        Some(
            div()
                .flex()
                .flex_col()
                .when_some(project, |menu, project| {
                    menu.child(self.project_settings_item(project, theme, cx))
                })
                .when(self.can_open_side_chat(&thread), |menu| {
                    let thread = thread.clone();
                    menu.child(
                        menu_item(
                            "open-thread-in-panel",
                            "messages-square",
                            "Open in side panel",
                            theme,
                        )
                        .on_click(cx.listener(
                            move |workspace, _, window, cx| {
                                workspace.open_side_chat(thread.clone(), window, cx);
                            },
                        )),
                    )
                })
                .when(can_mark_unread, |menu| {
                    let thread = thread.clone();
                    menu.child(
                        menu_item("menu-mark-unread", "mail", "Mark unread", theme)
                            .debug_selector(|| "menu-mark-unread".into())
                            .on_click(cx.listener(move |workspace, _, _, cx| {
                                workspace.unread.insert(thread.entity_id());
                                thread.update(cx, |thread, _| thread.state.unread = true);
                                workspace.close_context_menu(cx);
                                workspace.state_changed(cx);
                            })),
                    )
                })
                .child(
                    menu_item("menu-rename", "pencil", "Rename", theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.start_rename(Target::Thread(id), window, cx);
                        },
                    )),
                )
                .child(
                    menu_item(
                        "menu-pin",
                        "pin",
                        if pinned { "Unpin" } else { "Pin" },
                        theme,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu(cx);
                            this.update_style(
                                id,
                                |style| {
                                    style.pinned = !style.pinned;
                                    if style.pinned {
                                        style.settled = false;
                                    }
                                },
                                cx,
                            );
                        },
                    )),
                )
                .child(
                    menu_item(
                        "menu-settle",
                        if settled {
                            "rotate-ccw"
                        } else {
                            "circle-check"
                        },
                        if settled {
                            "Un-settle thread"
                        } else {
                            "Settle thread"
                        },
                        theme,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.set_thread_settled(id, !settled, cx);
                        },
                    )),
                )
                .child(menu_separator(theme))
                .child(menu_caption("Color", theme))
                .child(self.render_color_choices(Target::Thread(id), style.color, theme, cx))
                .child(menu_caption("Icon", theme))
                .child(self.render_icon_choices(id, style.icon, theme, cx))
                .child(menu_separator(theme))
                .child(
                    menu_item("menu-new-group", "layers", "New group with thread", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.new_group_with(id, window, cx);
                        }),
                    ),
                )
                .children(other_groups.into_iter().map(|(group, name)| {
                    menu_item(
                        ("menu-move", group.element_id()),
                        "folder",
                        format!("Move to {name}"),
                        theme,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu(cx);
                            this.layout.move_tab(id, TabDestination::IntoGroup(group));
                            this.state_changed(cx);
                        },
                    ))
                }))
                .when(current_group.is_some(), |menu| {
                    menu.child(
                        menu_item("menu-ungroup-thread", "minus", "Remove from group", theme)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.close_context_menu(cx);
                                this.layout.move_tab(id, TabDestination::End);
                                this.state_changed(cx);
                            })),
                    )
                })
                .child(menu_separator(theme))
                .child(
                    menu_item(
                        "menu-copy-thread-path",
                        "copy",
                        "Copy workspace path",
                        theme,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
                            this.close_context_menu(cx);
                        },
                    )),
                )
                .when_some(session_id, |menu, session_id| {
                    menu.child(
                        menu_item("menu-copy-thread-id", "copy", "Copy thread ID", theme).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    session_id.clone(),
                                ));
                                this.close_context_menu(cx);
                            }),
                        ),
                    )
                })
                .when_some(branch, |menu, branch| {
                    menu.child(
                        menu_item("menu-copy-thread-branch", "copy", "Copy branch", theme)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    branch.clone(),
                                ));
                                this.close_context_menu(cx);
                            })),
                    )
                })
                .child(
                    menu_item("menu-reveal-thread", "folder", "Reveal in Finder", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.reveal_path(&cwd);
                            this.close_context_menu(cx);
                        }),
                    ),
                )
                .child(
                    menu_item("menu-archive-thread", "archive", "Archive", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.archive_threads(vec![thread.clone()], window, cx)
                        }),
                    ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_group_menu(
        &self,
        id: GroupId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let group = self.layout.group(id)?;
        let collapsed = group.collapsed;
        let all_pinned = group
            .tabs()
            .iter()
            .all(|tab| self.layout.style(*tab).pinned);
        let run = self
            .group_run(id, cx)
            .filter(|run| self.run_threads(run, cx).len() > 1);

        Some(
            div()
                .flex()
                .flex_col()
                .children(run.map(|run| {
                    menu_item("menu-compare", "git-fork", "Compare attempts", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_compare(run.clone(), window, cx);
                        }),
                    )
                }))
                .child(
                    menu_item("menu-rename-group", "pencil", "Rename", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.start_rename(Target::Group(id), window, cx);
                        }),
                    ),
                )
                .child(
                    menu_item(
                        "menu-pin-group",
                        "pin",
                        if all_pinned {
                            "Unpin group"
                        } else {
                            "Pin group"
                        },
                        theme,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu(cx);
                            this.layout.set_group_pinned(id, !all_pinned);
                            this.state_changed(cx);
                        },
                    )),
                )
                .child(
                    menu_item(
                        "menu-collapse",
                        if collapsed {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        if collapsed { "Expand" } else { "Collapse" },
                        theme,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if let Some(group) = this.layout.group_mut(id) {
                                group.collapsed = !group.collapsed;
                            }
                            this.close_context_menu(cx);
                            this.state_changed(cx);
                        },
                    )),
                )
                .child(menu_separator(theme))
                .child(menu_caption("Color", theme))
                .child(self.render_color_choices(Target::Group(id), group.color, theme, cx))
                .child(menu_separator(theme))
                .child(
                    menu_item("menu-ungroup", "layers", "Ungroup", theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.close_context_menu(cx);
                            this.layout.ungroup(id);
                            this.state_changed(cx);
                        },
                    )),
                )
                .child(
                    menu_item("menu-archive-group", "archive", "Archive all", theme).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.archive_group(id, window, cx);
                        }),
                    ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_color_choices(
        &self,
        target: Target,
        current: Option<TabColor>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let choices = std::iter::once(None).chain(TabColor::ALL.into_iter().map(Some));
        div()
            .flex()
            .gap(px(2.))
            .px(px(4.))
            .pb(px(4.))
            .children(choices.enumerate().map(|(index, color)| {
                menu_choice(("menu-color", index), color == current, theme)
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| match target {
                            Target::Thread(id) => {
                                this.update_style(id, |style| style.color = color, cx)
                            }
                            Target::Group(id) => {
                                if let Some(group) = this.layout.group_mut(id) {
                                    group.color = color;
                                }
                                this.state_changed(cx);
                            }
                        }),
                    )
                    .child(swatch(accent_color(color, theme), theme))
            }))
    }

    pub(super) fn render_icon_choices(
        &self,
        id: TabId,
        current: Option<TabIcon>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let choices = std::iter::once(None).chain(TabIcon::ALL.into_iter().map(Some));
        div()
            .flex()
            .flex_wrap()
            .gap(px(2.))
            // Seven choices to a line.
            .w(px(190.))
            .px(px(4.))
            .pb(px(4.))
            .children(choices.enumerate().map(|(index, choice)| {
                menu_choice(("menu-icon", index), choice == current, theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.update_style(id, |style| style.icon = choice, cx);
                    }))
                    .child(match choice {
                        Some(choice) => {
                            icon(choice.asset(), theme::ICON_SMALL, theme.text).into_any_element()
                        }
                        None => swatch(None, theme).into_any_element(),
                    })
            }))
    }
}

/// A color choice; "none" is drawn as an empty ring.
pub(super) fn swatch(fill: Option<Hsla>, theme: &Theme) -> impl IntoElement {
    let ring = div().size(px(12.)).rounded_full();
    match fill {
        Some(fill) => ring.bg(fill),
        None => ring.border_1().border_color(theme.text_muted),
    }
}

/// A menu floating at `position`, closed by clicking anywhere else.
pub(super) fn context_menu(
    position: Point<Pixels>,
    viewport_height: Pixels,
    body: AnyElement,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    deferred(crate::components::window_popover(
        gpui::Anchor::TopLeft,
        Some(position),
        px(0.),
        menu_surface(theme)
            .id("context-menu")
            .occlude()
            .max_h(viewport_height - theme::TITLEBAR_HEIGHT - px(8.))
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)))
            .child(div().flex_none().child(body)),
    ))
    .with_priority(2)
    .into_any_element()
}
