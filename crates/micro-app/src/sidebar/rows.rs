use super::*;

impl Workspace {
    pub(super) fn append_tree_rows(
        &self,
        children: Vec<Row>,
        variant: ThreadRow,
        selected: Option<TabId>,
        rows: &mut Vec<AnyElement>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) {
        for row in children {
            match row {
                Row::Group(id) => rows.push(self.render_group_header(id, selected, theme, cx)),
                Row::Tab { id, group } => {
                    if group
                        .and_then(|id| self.layout.group(id))
                        .is_some_and(|group| group.collapsed)
                    {
                        continue;
                    }
                    rows.push(self.render_thread_row(id, group, variant, selected, theme, cx));
                }
            }
        }
    }

    pub(super) fn render_folder_header(
        &self,
        path: &Path,
        collapsed: bool,
        hidden: &[TabId],
        follows_row: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = path.to_path_buf();
        let name = project_name(path);
        let key = SharedString::from(format!("folder:{}", path.display()));
        let dot = hidden
            .iter()
            .filter_map(|id| {
                let thread = self.threads.get(id)?;
                let state = thread.read(cx);
                if state.needs_answer() {
                    Some(0)
                } else if state.turn_outcome == crate::thread::TurnOutcome::Failed {
                    Some(1)
                } else if self.unread.contains(&thread.entity_id()) {
                    Some(2)
                } else if state.is_running() {
                    Some(3)
                } else {
                    None
                }
            })
            .min()
            .map(|rank| {
                [
                    theme.warning(),
                    theme.error(),
                    theme.success(),
                    theme.text_accent,
                ][rank]
            });
        let hover = theme.control_hover();
        let active = theme.control_active();
        div()
            .id(key.clone())
            .role(gpui::Role::Button)
            .aria_label(name.clone())
            .aria_expanded(!collapsed)
            .debug_selector(|| "sidebar-project-folder".into())
            .tab_index(0)
            .group(key.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .mx(px(8.))
            .when(follows_row, |row| row.mt(px(8.)))
            .h(px(32.))
            .gap(px(10.))
            .px(px(10.))
            .rounded(theme::RADIUS_MD)
            .cursor_pointer()
            .hover(move |row| row.bg(hover))
            .active(move |row| row.bg(active))
            .tooltip(tooltip(path.display().to_string()))
            .on_click(cx.listener({
                let project = project.clone();
                move |this, _: &ClickEvent, _, cx| {
                    if !this.collapsed_projects.remove(&project) {
                        this.collapsed_projects.insert(project.clone());
                    }
                    this.state_changed(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let project = project.clone();
                    move |this, event: &MouseDownEvent, _, cx| {
                        this.open_context_menu(
                            MenuKind::ProjectFolder(project.clone()),
                            event.position,
                            cx,
                        );
                    }
                }),
            )
            .child(project_monogram(&name, theme))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.text.opacity(0.9))
                    .child(name.clone()),
            )
            .children(dot.map(|color| div().flex_none().size(px(6.)).rounded_full().bg(color)))
            .child(
                div()
                    .flex_none()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(20.))
                    .when(collapsed && !hidden.is_empty(), |slot| {
                        slot.min_w(px(16.)).child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.text_muted)
                                .group_hover(key.clone(), |count| count.invisible())
                                .child(hidden.len().to_string()),
                        )
                    })
                    .group_hover(key.clone(), |slot| slot.min_w(px(16.)))
                    .child(
                        icon_button(
                            SharedString::from(format!("folder-new:{}", path.display())),
                            "plus",
                            theme,
                        )
                        .absolute()
                        .right_0()
                        .size(px(20.))
                        .invisible()
                        .group_hover(key, |button| button.visible())
                        .tooltip(tooltip(format!("New thread in {name}")))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.start_default_thread(Some(project.clone()), window, cx);
                            },
                        )),
                    ),
            )
            .child(icon(
                if collapsed {
                    "chevron-right"
                } else {
                    "chevron-down"
                },
                px(12.),
                theme.text_muted,
            ))
            .into_any_element()
    }

    pub(super) fn render_folder_reveal(
        &self,
        path: &Path,
        hidden: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let project = path.to_path_buf();
        let hover = theme.control_hover();
        let active = theme.control_active();
        div()
            .id(SharedString::from(format!(
                "folder-reveal:{}",
                path.display()
            )))
            .flex()
            .flex_none()
            .items_center()
            .h(px(28.))
            .gap(px(6.))
            .mx(px(8.))
            .px(px(10.))
            .rounded(theme::RADIUS_MD)
            .cursor_pointer()
            .hover(move |row| row.bg(hover))
            .active(move |row| row.bg(active))
            .text_size(px(12.))
            .text_color(theme.text_muted)
            .child(
                icon("chevron-down", px(16.), theme.text_muted).when(hidden == 0, |icon| {
                    icon.with_transformation(gpui::Transformation::rotate(gpui::percentage(0.5)))
                }),
            )
            .child(if hidden == 0 {
                "Show less".into()
            } else {
                format!("Show {hidden} more")
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if hidden == 0 {
                    this.show_all_projects.remove(&project);
                } else {
                    this.show_all_projects.insert(project.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn render_settled_header(
        &self,
        count: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = theme.control_hover();
        let active = theme.control_active();
        div()
            .id("settled-shelf")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .mx(px(8.))
            .px(px(10.))
            .h(px(32.))
            .rounded(theme::RADIUS_MD)
            .cursor_pointer()
            .hover(move |row| row.bg(hover))
            .active(move |row| row.bg(active))
            .text_color(theme.text_muted)
            .text_size(px(12.))
            .child(
                div()
                    .flex_1()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Settled"),
            )
            .child(count.to_string())
            .child(icon(
                if self.settled_expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                px(12.),
                theme.text_muted,
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.settled_expanded = !this.settled_expanded;
                this.state_changed(cx);
            }))
            .on_drop(cx.listener(|this, dragged: &DraggedThread, _, cx| {
                this.set_thread_settled(dragged.id, true, cx);
            }))
            .into_any_element()
    }

    pub(super) fn set_thread_settled(&mut self, id: TabId, settled: bool, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.update_style(
            id,
            |style| {
                style.settled = settled;
                if settled {
                    style.pinned = false;
                }
            },
            cx,
        );
    }

    pub(super) fn render_group_header(
        &self,
        id: GroupId,
        selected: Option<TabId>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(group) = self.layout.group(id) else {
            return div().into_any_element();
        };
        let contains_active = selected.is_some_and(|id| group.tabs().contains(&id));
        let color = accent_color(group.color, theme);
        let hover = theme.control_hover();
        let active = theme.control_active();
        let accent = theme.text_accent;
        let hover_group = SharedString::from(format!("group-{}", id.element_id()));
        let renaming = self
            .renaming
            .as_ref()
            .filter(|renaming| renaming.target == Target::Group(id))
            .map(|renaming| renaming.input.clone());
        let collapsed = group.collapsed;
        let label = SharedString::from(group.name.clone());
        let count = group.tabs().len();
        let drop_zone = self.drop_zone(DropTarget::Group(id), cx);
        let comparable = self.comparable_run(id, cx);
        let text = theme.text;

        div()
            .id(("group", id.element_id()))
            .group(hover_group.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .mt(px(4.))
            .mx(px(6.))
            .pl(px(6.))
            .pr(px(4.))
            .rounded(theme::RADIUS_MD)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(active))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.start_rename(Target::Group(id), window, cx);
                    return;
                }
                if let Some(group) = this.layout.group_mut(id) {
                    group.collapsed = !group.collapsed;
                }
                this.state_changed(cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_context_menu(MenuKind::Group(id), event.position, cx);
                }),
            )
            .on_drag(
                DraggedGroup {
                    id,
                    label: label.clone(),
                },
                |dragged, _, _, cx| {
                    cx.new(|_| DragPreview {
                        label: dragged.label.clone(),
                        icon: "layers".into(),
                    })
                },
            )
            .on_drag_move::<DraggedThread>(cx.listener(
                move |this, event: &DragMoveEvent<DraggedThread>, _, cx| {
                    let drag = RowDrag::Thread(event.drag(cx).id);
                    this.track_drop(DropTarget::Group(id), drag, event, cx);
                },
            ))
            .on_drag_move::<DraggedGroup>(cx.listener(
                move |this, event: &DragMoveEvent<DraggedGroup>, _, cx| {
                    let drag = RowDrag::Group(event.drag(cx).id);
                    this.track_drop(DropTarget::Group(id), drag, event, cx);
                },
            ))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedThread, window, cx| {
                    this.drop_on(
                        DropTarget::Group(id),
                        RowDrag::Thread(dragged.id),
                        window,
                        cx,
                    );
                }),
            )
            .on_drop(
                cx.listener(move |this, dragged: &DraggedGroup, window, cx| {
                    this.drop_on(
                        DropTarget::Group(id),
                        RowDrag::Group(dragged.id),
                        window,
                        cx,
                    );
                }),
            )
            .children(drop_zone.map(|zone| drop_indicator(zone, accent)))
            .child(icon(
                if collapsed {
                    "chevron-right"
                } else {
                    "chevron-down"
                },
                theme::ICON_XSMALL,
                theme.text_placeholder,
            ))
            .children(color.map(|color| div().flex_none().size(px(7.)).rounded_full().bg(color)))
            .child(match renaming {
                Some(input) => div().flex_1().min_w_0().child(input).into_any_element(),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(if contains_active {
                        theme.text
                    } else {
                        theme.text_muted
                    })
                    .child(label)
                    .into_any_element(),
            })
            // Once every attempt of a run is done, the run offers to be
            // compared.
            .children(comparable.map(|run| {
                div()
                    .id(("group-compare", id.element_id()))
                    .flex_none()
                    .px(px(6.))
                    .rounded(theme::RADIUS_MD)
                    .cursor_pointer()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(theme.text_muted)
                    .hover(move |style| style.text_color(text))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_compare(run.clone(), window, cx);
                    }))
                    .child("Compare")
            }))
            // The thread count shows at rest, the menu button on hover.
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .child(
                        div()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme.text_placeholder)
                            .group_hover(hover_group.clone(), |style| style.invisible())
                            .child(SharedString::from(count.to_string())),
                    )
                    .child(
                        icon_button(("group-menu", id.element_id()), "ellipsis", theme)
                            .absolute()
                            .inset_0()
                            .size(px(20.))
                            .invisible()
                            .group_hover(hover_group.clone(), |style| style.visible())
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_context_menu(MenuKind::Group(id), event.position(), cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_thread_row(
        &self,
        id: TabId,
        group: Option<GroupId>,
        variant: ThreadRow,
        selected: Option<TabId>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(thread) = self.threads.get(&id).cloned() else {
            return div().into_any_element();
        };
        let searching = variant == ThreadRow::Search;
        let compact = variant != ThreadRow::Card;
        let multiline =
            variant == ThreadRow::Folder && SettingsStore::get(cx).sidebar_multiline_folder_rows;
        let entity_id = thread.entity_id();
        let active = selected == Some(id);
        let unread = self.unread.contains(&entity_id);
        let style = self.layout.style(id);
        let title = SharedString::from(self.thread_title(&thread, cx));
        let state = thread.read(cx);
        let place = place_name(state);
        let chat = state.state.chat;
        let age = relative_age(state.state.updated_at);
        let color = accent_color(style.color, theme);
        let icon_color = color.unwrap_or(theme.text_muted);
        let project_icon = if let Some(choice) = style.icon {
            icon(choice.asset(), px(16.), icon_color).into_any_element()
        } else if chat {
            icon("message-square-text", px(16.), icon_color).into_any_element()
        } else {
            project_monogram(&place, theme).into_any_element()
        };
        // The current status takes the place of the activity time.
        let status = if state.needs_answer() {
            Some(("circle-alert", "Input needed", theme.warning()))
        } else if state.is_running() {
            Some(("loader-circle", "Working", theme.text_accent))
        } else if state.turn_outcome == crate::thread::TurnOutcome::Failed {
            Some(("circle-x", "Failed", theme.error()))
        } else if unread {
            Some(("circle-check", "Done", theme.success()))
        } else {
            None
        };
        let provider_model = state
            .info
            .as_ref()
            .map(|info| (info.provider.as_str(), info.model_id.as_str()))
            .or_else(|| {
                state
                    .state
                    .model
                    .as_ref()
                    .map(|(provider, id)| (provider.as_str(), id.as_str()))
            });
        let model = state
            .info
            .as_ref()
            .map(|info| info.model_name.as_str())
            .or(state.state.model_name.as_deref())
            .or_else(|| state.state.model.as_ref().map(|(_, model)| model.as_str()));
        let group_color = group
            .and_then(|group| self.layout.group(group))
            .and_then(|group| accent_color(group.color, theme))
            .unwrap_or_else(|| theme.hairline());
        let indent = if !searching && group.is_some() {
            GROUP_INDENT
        } else {
            0.
        };
        let hover = theme.control_hover();
        let active_press = theme.control_active();
        let hairline = theme.hairline();
        let accent = theme.text_accent;
        let hover_group = SharedString::from(format!("thread-{}", id.element_id()));
        let renaming = self
            .renaming
            .as_ref()
            .filter(|renaming| !renaming.in_titlebar && renaming.target == Target::Thread(id))
            .map(|renaming| renaming.input.clone());
        let drop_zone = self.drop_zone(DropTarget::Thread(id), cx);

        let title_element = match renaming {
            Some(input) => div().flex_1().min_w_0().child(input).into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(14.))
                .when(active || unread || status.is_some() || searching, |title| {
                    title.font_weight(gpui::FontWeight::MEDIUM)
                })
                .text_color(if active || unread || status.is_some() || searching {
                    theme.text
                } else {
                    theme.text.opacity(0.75)
                })
                .group_hover(hover_group.clone(), {
                    let text = theme.text;
                    move |style| style.text_color(text)
                })
                .child(title.clone())
                .into_any_element(),
        };
        let accessory = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .min_w(px(32.))
            .h(px(24.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(theme.text_muted)
                    .group_hover(hover_group.clone(), |slot| slot.invisible())
                    .child(match status {
                        Some((name, label, tint)) if !searching => div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_color(tint)
                            .child(if name == "loader-circle" {
                                spinner(("thread-spin", id.element_id()), px(12.), tint)
                            } else {
                                icon(name, px(12.), tint).into_any_element()
                            })
                            .child(label)
                            .into_any_element(),
                        _ => div().child(age).into_any_element(),
                    }),
            )
            .child(
                div()
                    .absolute()
                    .right_0()
                    .flex()
                    .items_center()
                    .invisible()
                    .group_hover(hover_group.clone(), |buttons| buttons.visible())
                    .when(!searching, |buttons| {
                        let settled = style.settled;
                        buttons.child(
                            icon_button(
                                ("thread-settle", id.element_id()),
                                if settled {
                                    "rotate-ccw"
                                } else {
                                    "circle-check"
                                },
                                theme,
                            )
                            .size(px(18.))
                            .tooltip(tooltip(if settled {
                                "Un-settle thread"
                            } else {
                                "Settle thread"
                            }))
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.set_thread_settled(id, !settled, cx);
                                },
                            )),
                        )
                    })
                    .child(
                        icon_button(("thread-menu", id.element_id()), "ellipsis", theme)
                            .size(px(18.))
                            .tooltip(tooltip("Thread options"))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_context_menu(MenuKind::Thread(id), event.position(), cx);
                            })),
                    ),
            );
        let count = state
            .transcript
            .delegated_agents()
            .into_iter()
            .filter(|child| child.status == micro_types::ChildAgentStatus::Running)
            .count();
        let accessory = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(count > 0, |row| {
                let noun = if count == 1 { "subagent" } else { "subagents" };
                let label = format!("{count} {noun} running");
                row.child(
                    div()
                        .id(("running-subagents", id.element_id()))
                        .debug_selector(|| "sidebar-running-subagents".into())
                        .role(gpui::Role::Image)
                        .aria_label(label.clone())
                        .tooltip(tooltip(label))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(icon("bot", px(14.), theme.text_muted))
                        .child(count.to_string()),
                )
            })
            .child(accessory);
        let metadata = || {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .mt(px(2.))
                .h(px(16.))
                .text_size(theme::TEXT_SMALL)
                .text_color(theme.text_muted)
                .child(icon(
                    if state.state.worktree.is_some() {
                        "git-branch"
                    } else {
                        "terminal"
                    },
                    px(14.),
                    theme.text_placeholder,
                ))
                .child(
                    div().min_w_0().truncate().child(
                        state
                            .state
                            .worktree
                            .as_ref()
                            .map(|worktree| worktree.branch.clone())
                            .unwrap_or_else(|| "Local".to_string()),
                    ),
                )
                .child(div().flex_1())
                .children(provider_model.map(|(provider, model_id)| {
                    div()
                        .id(("sidebar-provider", id.element_id()))
                        .flex_none()
                        .tooltip(tooltip(model.map_or_else(
                            || provider.to_string(),
                            |model| format!("{provider} · {model}"),
                        )))
                        .child(
                            crate::components::ProviderInstanceIcon::model(provider, model_id)
                                .render(px(14.), theme),
                        )
                }))
        };
        let contents = if compact {
            let title_line = div()
                .flex()
                .w_full()
                .min_w_0()
                .h(px(if multiline { 24. } else { 36. }))
                .items_center()
                .gap(px(10.))
                .when(
                    variant != ThreadRow::Folder || style.icon.is_some(),
                    |row| row.child(project_icon),
                )
                .child(title_element)
                .when(style.pinned, |row| {
                    row.child(icon("pin", px(12.), theme.text_placeholder))
                })
                .child(accessory);
            div()
                .flex()
                .flex_col()
                .child(title_line)
                .when(multiline, |col| col.child(metadata()))
        } else {
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(20.))
                        .child(project_icon)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(theme::TEXT_SMALL)
                                .text_color(theme.text_muted)
                                .child(place),
                        )
                        .when(style.pinned, |line| {
                            line.child(icon("pin", theme::ICON_XSMALL, theme.text_placeholder))
                        })
                        .child(accessory),
                )
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .mt(px(4.))
                        .h(px(20.))
                        .child(title_element),
                )
                .child(metadata())
        };

        div()
            .id(("thread", id.element_id()))
            .when(state.state.side_chat.is_some(), |row| {
                row.debug_selector(|| "sidebar-side-thread".into())
            })
            .group(hover_group.clone())
            .relative()
            .flex()
            .flex_none()
            .mx(px(8.))
            .mb(if compact { px(1.) } else { px(4.) })
            .pl(px(indent))
            // A group's threads hang off a guide line in the group's color.
            .when(!searching && group.is_some(), |row| {
                row.child(
                    div()
                        .absolute()
                        .left(px(12.))
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .bg(group_color),
                )
            })
            .child(
                div()
                    .id(("thread-body", id.element_id()))
                    .debug_selector(move || {
                        match variant {
                            ThreadRow::Folder => "sidebar-folder-row",
                            ThreadRow::Card => "sidebar-thread-card",
                            ThreadRow::Search | ThreadRow::Slim => "sidebar-slim-row",
                        }
                        .into()
                    })
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h(px(if multiline {
                        54.
                    } else if compact {
                        36.
                    } else {
                        78.
                    }))
                    .when(multiline, |row| row.py(px(6.)))
                    .when(!compact, |row| row.py(px(8.)))
                    .px(px(10.))
                    .when(variant == ThreadRow::Folder, |row| row.pl(px(36.)))
                    .rounded(theme::RADIUS_MD)
                    .cursor_pointer()
                    .when(active, |row| {
                        row.bg(theme.sidebar_active())
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .rounded(theme::RADIUS_MD)
                                    .border_1()
                                    .border_color(hairline),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(px(3.))
                                    .top(px(11.))
                                    .h(px(14.))
                                    .w(px(2.))
                                    .rounded(theme::RADIUS_SM)
                                    .bg(accent),
                            )
                    })
                    .when(!active, |row| {
                        row.hover(move |style| style.bg(hover))
                            .active(move |style| style.bg(active_press))
                    })
                    .on_click(cx.listener({
                        let thread = thread.clone();
                        move |this, event: &ClickEvent, window, cx| {
                            if event.click_count() == 2 {
                                this.start_rename(Target::Thread(id), window, cx);
                            } else {
                                if searching {
                                    this.thread_search
                                        .update(cx, |input, cx| input.set_text("", cx));
                                    this.reveal_search_result(id);
                                }
                                let state = &thread.read(cx).state;
                                if state.side_chat.is_some() {
                                    this.open_side_thread(
                                        thread.clone(),
                                        event.modifiers().secondary(cx),
                                        window,
                                        cx,
                                    );
                                } else {
                                    this.activate(thread.clone(), window, cx);
                                }
                            }
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener({
                            let thread = thread.clone();
                            move |this, _, window, cx| {
                                let state = &thread.read(cx).state;
                                if state.side_chat.is_none() {
                                    return;
                                }
                                cx.stop_propagation();
                                if searching {
                                    this.thread_search
                                        .update(cx, |input, cx| input.set_text("", cx));
                                    this.reveal_search_result(id);
                                }
                                this.open_side_thread(thread.clone(), true, window, cx);
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.open_context_menu(MenuKind::Thread(id), event.position, cx);
                        }),
                    )
                    .on_drag(
                        DraggedThread {
                            id,
                            label: title.clone(),
                        },
                        |dragged, _, _, cx| {
                            cx.new(|_| DragPreview {
                                label: dragged.label.clone(),
                                icon: "message-square-text".into(),
                            })
                        },
                    )
                    .on_drag_move::<DraggedThread>(cx.listener(
                        move |this, event: &DragMoveEvent<DraggedThread>, _, cx| {
                            let drag = RowDrag::Thread(event.drag(cx).id);
                            this.track_drop(DropTarget::Thread(id), drag, event, cx);
                        },
                    ))
                    .on_drag_move::<DraggedGroup>(cx.listener(
                        move |this, event: &DragMoveEvent<DraggedGroup>, _, cx| {
                            let drag = RowDrag::Group(event.drag(cx).id);
                            this.track_drop(DropTarget::Thread(id), drag, event, cx);
                        },
                    ))
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedThread, window, cx| {
                            this.drop_on(
                                DropTarget::Thread(id),
                                RowDrag::Thread(dragged.id),
                                window,
                                cx,
                            );
                        }),
                    )
                    .on_drop(
                        cx.listener(move |this, dragged: &DraggedGroup, window, cx| {
                            this.drop_on(
                                DropTarget::Thread(id),
                                RowDrag::Group(dragged.id),
                                window,
                                cx,
                            );
                        }),
                    )
                    // A thread's color marks its leading edge.
                    .children(color.map(|color| {
                        div()
                            .absolute()
                            .left_0()
                            .top(px(7.))
                            .bottom(px(7.))
                            .w(px(2.))
                            .rounded(theme::RADIUS_SM)
                            .bg(color)
                    }))
                    .children(drop_zone.map(|zone| drop_indicator(zone, accent)))
                    .child(contents),
            )
            .into_any_element()
    }

    /// The run a group holds, once all of its attempts are done and while
    /// it is not already being compared.
    pub(super) fn comparable_run(&self, group: GroupId, cx: &gpui::App) -> Option<String> {
        let run = self.group_run(group, cx)?;
        let threads = self.run_threads(&run, cx);
        let settled = threads.len() > 1
            && threads.iter().all(|thread| {
                let thread = thread.read(cx);
                !thread.is_running()
                    && thread.status != ThreadStatus::Starting
                    && !thread.needs_answer()
            });
        (settled && self.compared_run(cx).as_deref() != Some(run.as_str())).then_some(run)
    }
}
