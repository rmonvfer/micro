use super::*;
use crate::{
    components::{FadeText, IconButton, ListHeader, ListItem, ProviderInstanceIcon},
    theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize},
};

impl Workspace {
    pub(super) fn append_tree_rows(
        &self,
        children: Vec<Row>,
        variant: ThreadRow,
        selected: Option<TabId>,
        rows: &mut SidebarRows,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) {
        for row in children {
            match row {
                Row::Group(id) => rows
                    .elements
                    .push(self.render_group_header(id, selected, theme, cx)),
                Row::Tab { id, group } => {
                    if group
                        .and_then(|id| self.layout.group(id))
                        .is_some_and(|group| group.collapsed)
                    {
                        continue;
                    }
                    rows.push_thread(
                        id,
                        self.render_thread_row(id, group, variant, selected, theme, cx),
                    );
                }
            }
        }
    }

    pub(super) fn render_folder_header(
        &self,
        header: FolderHeader<'_>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let FolderHeader {
            path,
            collapsed,
            hidden,
            activities,
            follows_row,
        } = header;
        let project = path.to_path_buf();
        let name = project_name(path);
        let key = SharedString::from(format!("folder:{}", path.display()));
        let activity_count = |state| activities.iter().filter(|item| **item == state).count();
        let activity_summary = [
            (ThreadActivity::Waiting, "waiting"),
            (ThreadActivity::Failed, "failed"),
            (ThreadActivity::Running, "running"),
            (ThreadActivity::Unread, "unread"),
        ]
        .into_iter()
        .filter_map(|(state, label)| {
            let count = activity_count(state);
            (count > 0).then(|| (state, format!("{count} {label}")))
        })
        .collect::<Vec<_>>();
        let activity_label = activity_summary
            .iter()
            .map(|(_, label)| label.as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
        let project_active = self.active_project(cx).as_deref() == Some(path);
        let menu_open = self.context_menu.as_ref().is_some_and(
            |menu| matches!(&menu.kind, MenuKind::ProjectFolder(open) if open == path),
        );
        ListHeader::new(key.clone())
            .render(theme)
            .debug_selector(|| "sidebar-project-folder".into())
            .group(key.clone())
            .mx(theme.spacing(ROW_GUTTER))
            .when(follows_row, |row| {
                row.mt(theme.spacing(DynamicSpacing::Base12))
            })
            .h(theme.spacing(DynamicSpacing::Base32))
            .gap(theme.spacing(DynamicSpacing::Base04))
            .px(theme.spacing(DynamicSpacing::Base06))
            .rounded(theme::sizes::RADIUS_SM)
            .hover(move |row| row.bg(hover))
            .active(move |row| row.bg(active))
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
            .child(
                div()
                    .id("project-disclosure")
                    .debug_selector(|| "sidebar-project-disclosure".into())
                    .role(gpui::Role::Button)
                    .aria_label(name.clone())
                    .aria_expanded(!collapsed)
                    .tab_index(0)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .cursor_pointer()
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
                    .child(
                        FadeText::new(name.clone(), theme.panel_background)
                            .group(
                                key.clone(),
                                theme.panel_background.blend(hover),
                                theme.panel_background.blend(active),
                            )
                            .render()
                            .text_size(LabelSize::Default.rems())
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(if project_active {
                                theme.text
                            } else {
                                theme.text_muted
                            }),
                    )
                    .child(icon(
                        if collapsed {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        IconSize::XSmall.rems(),
                        theme.text_muted,
                    ))
                    .when_some(activity_summary.first(), |row, (state, _)| {
                        let (glyph, _, tint) = state.appearance(theme);
                        row.child(
                            div()
                                .id("project-activity")
                                .debug_selector(|| "sidebar-project-activity".into())
                                .role(gpui::Role::Image)
                                .aria_label(activity_label.clone())
                                .tooltip(tooltip(activity_label))
                                .flex_none()
                                .child(icon(glyph, IconSize::XSmall.rems(), tint)),
                        )
                    })
                    .when(collapsed && hidden > 0, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .text_color(theme.text_muted)
                                .child(hidden.to_string()),
                        )
                    }),
            )
            .child(
                IconButton::new("project-new-thread", "plus")
                    .size(ButtonSize::Default)
                    .icon_size(IconSize::Small)
                    .render(theme)
                    .debug_selector(|| "sidebar-project-new-thread".into())
                    .when(!menu_open, |button| {
                        button
                            .invisible()
                            .group_hover(key.clone(), |button| button.visible())
                    })
                    .aria_label(format!("New thread in {name}"))
                    .tooltip(tooltip(format!("New thread in {name}")))
                    .on_click(cx.listener({
                        let project = project.clone();
                        move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.collapsed_projects.remove(&project);
                            this.start_default_thread(Some(project.clone()), window, cx);
                        }
                    })),
            )
            .child(
                IconButton::new("project-options", "ellipsis")
                    .size(ButtonSize::Default)
                    .icon_size(IconSize::Small)
                    .toggled(menu_open)
                    .render(theme)
                    .debug_selector(|| "sidebar-project-options".into())
                    .when(!menu_open, |button| {
                        button
                            .invisible()
                            .group_hover(key, |button| button.visible())
                    })
                    .aria_label(format!("Options for {name}"))
                    .tooltip(tooltip(format!("Options for {name}")))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_context_menu(
                            MenuKind::ProjectFolder(project.clone()),
                            event.position(),
                            cx,
                        );
                    })),
            )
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
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
        div()
            .id(SharedString::from(format!(
                "folder-reveal:{}",
                path.display()
            )))
            .flex()
            .flex_none()
            .items_center()
            .h(theme.spacing(DynamicSpacing::Base32))
            .gap(theme.spacing(DynamicSpacing::Base08))
            .mx(theme.spacing(ROW_GUTTER))
            .px(theme.spacing(DynamicSpacing::Base06))
            .rounded(theme::sizes::RADIUS_MD)
            .cursor_pointer()
            .hover(move |row| row.bg(hover))
            .active(move |row| row.bg(active))
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text_muted)
            .child(
                icon("chevron-down", IconSize::Small.rems(), theme.text_muted).when(
                    hidden == 0,
                    |icon| {
                        icon.with_transformation(gpui::Transformation::rotate(gpui::percentage(
                            0.5,
                        )))
                    },
                ),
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
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
        div()
            .id("settled-shelf")
            .flex()
            .flex_none()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .mx(theme.spacing(ROW_GUTTER))
            .px(theme.spacing(DynamicSpacing::Base06))
            .h(theme.spacing(DynamicSpacing::Base32))
            .rounded(theme::sizes::RADIUS_MD)
            .cursor_pointer()
            .hover(move |row| row.bg(hover))
            .active(move |row| row.bg(active))
            .text_color(theme.text_muted)
            .text_size(LabelSize::Small.rems())
            .child(icon(
                if self.settled_expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                IconSize::Small.rems(),
                theme.text_muted,
            ))
            .child(
                div()
                    .flex_1()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child("Settled"),
            )
            .child(count.to_string())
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
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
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

        ListHeader::new(("group", id.element_id()))
            .render(theme)
            .group(hover_group.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .mt(theme.spacing(crate::theme::DynamicSpacing::Base04))
            .mx(theme.spacing(ROW_GUTTER))
            .pl(theme.spacing(crate::theme::DynamicSpacing::Base06))
            .pr(theme.spacing(crate::theme::DynamicSpacing::Base04))
            .rounded(theme::sizes::RADIUS_MD)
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
                IconSize::XSmall
                    .rems()
                    .to_pixels(SettingsStore::ui_rem_size(cx)),
                theme.text_placeholder,
            ))
            .children(color.map(|color| div().flex_none().size(px(7.)).rounded_full().bg(color)))
            .child(match renaming {
                Some(input) => div().flex_1().min_w_0().child(input).into_any_element(),
                None => FadeText::new(label, theme.panel_background)
                    .group(
                        hover_group.clone(),
                        theme.panel_background.blend(hover),
                        theme.panel_background.blend(active),
                    )
                    .render()
                    .flex_1()
                    .text_size(LabelSize::Small.rems())
                    .text_color(if contains_active {
                        theme.text
                    } else {
                        theme.text_muted
                    })
                    .into_any_element(),
            })
            // The thread count shows at rest, the menu button on hover.
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(theme.spacing(DynamicSpacing::Base20))
                    .child(
                        div()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_placeholder)
                            .group_hover(hover_group.clone(), |style| style.invisible())
                            .child(SharedString::from(count.to_string())),
                    )
                    .child(
                        icon_button(("group-menu", id.element_id()), "ellipsis", theme)
                            .absolute()
                            .inset_0()
                            .size(theme.spacing(DynamicSpacing::Base20))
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
        let multiline =
            variant == ThreadRow::Folder && SettingsStore::get(cx).sidebar_multiline_folder_rows;
        let entity_id = thread.entity_id();
        let active = selected == Some(id);
        let unread = self.unread.contains(&entity_id);
        let style = self.layout.style(id);
        let title = SharedString::from(self.thread_title(&thread, cx));
        let state = thread.read(cx);
        let place = place_name(state);
        let age = relative_age(state.state.updated_at);
        let status = ThreadActivity::for_thread(state, unread);
        let mut row_label = title.to_string();
        if style.pinned {
            row_label.push_str(" · Pinned");
        }
        if let Some(status) = status {
            row_label.push_str(" · ");
            row_label.push_str(status.appearance(theme).1);
        }
        let provider_model = state.model_identity();
        let model = provider_model.map(|_| state.model_label());
        let color = accent_color(style.color, theme);
        let icon_size = IconSize::Small.rems();
        let icon_pixels = icon_size.to_pixels(SettingsStore::ui_rem_size(cx));
        let glyph = if let Some(status) = status {
            let (name, label, tint) = status.appearance(theme);
            let glyph = match status {
                ThreadActivity::Running => {
                    spinner(("thread-spin", id.element_id()), icon_pixels, tint)
                }
                ThreadActivity::Unread => div()
                    .debug_selector(|| "sidebar-unread-dot".into())
                    .size(IconSize::Indicator.rems() * 0.6)
                    .rounded_full()
                    .bg(tint)
                    .into_any_element(),
                _ => icon(name, icon_size, tint).into_any_element(),
            };
            div()
                .id(("thread-status", id.element_id()))
                .when(status == ThreadActivity::Running, |badge| {
                    badge.debug_selector(|| "sidebar-running-thread".into())
                })
                .role(gpui::Role::Image)
                .aria_label(label)
                .tooltip(tooltip(label))
                .child(glyph)
                .into_any_element()
        } else if let Some((provider, model_id)) = provider_model.filter(|_| style.icon.is_none()) {
            ProviderInstanceIcon::model(provider, model_id).render(icon_pixels, theme)
        } else {
            let name = style.icon.map_or_else(
                || {
                    if state.state.side_chat.is_some() {
                        "messages-square"
                    } else if state.state.delegated_by.is_some() {
                        "bot"
                    } else {
                        "circle"
                    }
                },
                |choice| choice.asset(),
            );
            let tint = color.unwrap_or(theme.text_muted);
            icon(name, icon_size, tint).into_any_element()
        };
        let group_color = group
            .and_then(|group| self.layout.group(group))
            .and_then(|group| accent_color(group.color, theme))
            .unwrap_or_else(|| theme.hairline());
        let indented = !searching && group.is_some();
        let renaming = self
            .renaming
            .as_ref()
            .filter(|renaming| !renaming.in_titlebar && renaming.target == Target::Thread(id))
            .map(|renaming| renaming.input.clone());
        let show_actions = self.sidebar_hovered_thread == Some(id) && renaming.is_none();
        let drop_zone = self.drop_zone(DropTarget::Thread(id), cx);
        let accent = theme.text_accent;

        let row_group = SharedString::from(format!("thread-row-{}", id.element_id()));
        let selection = navigation_selection(theme);
        let fade_text = |text| {
            FadeText::new(
                text,
                if active {
                    selection
                } else {
                    theme.panel_background
                },
            )
            .group(
                row_group.clone(),
                theme.panel_background.blend(theme.ghost_hover),
                theme.panel_background.blend(theme.ghost_element_active),
            )
            .render()
        };
        let title_element = match renaming {
            Some(input) => div().flex_1().min_w_0().child(input).into_any_element(),
            None => fade_text(title.clone())
                .id(("thread-title", id.element_id()))
                .debug_selector(|| "sidebar-thread-title".into())
                .tooltip(self.thread_title_tooltip(&thread, cx))
                .flex_1()
                .text_size(LabelSize::Default.rems())
                .when(active || unread, |title| {
                    title.font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .text_color(theme.text)
                .into_any_element(),
        };
        let accessory = if show_actions {
            Some(
                div()
                    .debug_selector(|| "sidebar-thread-actions".into())
                    .flex()
                    .gap(theme.spacing(DynamicSpacing::Base02))
                    .flex_none()
                    .items_center()
                    .child(
                        IconButton::new(("thread-rename", id.element_id()), "pencil")
                            .size(ButtonSize::Compact)
                            .icon_size(IconSize::XSmall)
                            .render(theme)
                            .debug_selector(|| "sidebar-thread-rename".into())
                            .aria_label("Rename thread")
                            .tooltip(tooltip("Rename thread"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.start_rename(Target::Thread(id), window, cx);
                            })),
                    )
                    .when(!searching, |buttons| {
                        let settled = style.settled;
                        buttons.child(
                            IconButton::new(
                                ("thread-settle", id.element_id()),
                                if settled {
                                    "rotate-ccw"
                                } else {
                                    "circle-check"
                                },
                            )
                            .size(ButtonSize::Compact)
                            .icon_size(IconSize::XSmall)
                            .render(theme)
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
                        IconButton::new(("thread-menu", id.element_id()), "ellipsis")
                            .size(ButtonSize::Compact)
                            .icon_size(IconSize::XSmall)
                            .render(theme)
                            .tooltip(tooltip("Thread options"))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_context_menu(MenuKind::Thread(id), event.position(), cx);
                            })),
                    ),
            )
        } else if multiline {
            None
        } else {
            Some(
                div()
                    .flex_none()
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child(age.clone()),
            )
        };
        let count = state
            .transcript
            .delegated_agents()
            .into_iter()
            .filter(|child| child.status == micro_types::ChildAgentStatus::Running)
            .count();
        let subagent_badge = (count > 0).then(|| {
            let noun = if count == 1 { "subagent" } else { "subagents" };
            let label = format!("{count} {noun} running");
            div()
                .id(("running-subagents", id.element_id()))
                .debug_selector(|| "sidebar-running-subagents".into())
                .role(gpui::Role::Image)
                .aria_label(label.clone())
                .tooltip(tooltip(label))
                .flex_none()
                .flex()
                .items_center()
                .gap(theme.spacing(DynamicSpacing::Base04))
                .text_size(LabelSize::Small.rems())
                .text_color(theme.text_muted)
                .child(icon("bot", IconSize::Small.rems(), theme.text_muted))
                .child(count.to_string())
        });
        let branch = SidebarBranches::branch(state, cx);
        let details = [Some(place), branch.clone(), model]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let metadata = || {
            div()
                .debug_selector(|| "sidebar-thread-metadata".into())
                .flex()
                .items_center()
                .gap(theme.spacing(DynamicSpacing::Base04))
                .h(theme.spacing(DynamicSpacing::Base16))
                .pl(icon_size + theme.spacing(DynamicSpacing::Base08))
                .text_size(LabelSize::Small.rems())
                .text_color(theme.text_muted)
                .when_some(branch, |row, branch| {
                    row.child(icon(
                        "git-branch",
                        IconSize::XSmall.rems(),
                        theme.text_muted,
                    ))
                    .child(
                        fade_text(branch.into()).debug_selector(|| "sidebar-thread-branch".into()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.text_placeholder)
                            .child("·"),
                    )
                })
                .child(div().flex_none().child(age))
        };
        let title_line = div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(DynamicSpacing::Base08.rems(cx))
            .child(
                div()
                    .flex_none()
                    .id(("thread-identity", id.element_id()))
                    .size(icon_size)
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(tooltip(details))
                    .child(glyph),
            )
            .child(title_element)
            .when(style.pinned, |row| {
                row.child(icon("pin", IconSize::XSmall.rems(), theme.text_placeholder))
            })
            .children(subagent_badge)
            .children(accessory);
        let contents = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(theme.spacing(DynamicSpacing::Base01))
            .child(title_line)
            .when(multiline, |col| col.child(metadata()));
        let focused_border = theme.border_focused;
        let gutter = theme.spacing(ROW_GUTTER);
        let row_height = theme.spacing(if multiline {
            DynamicSpacing::Base48
        } else {
            DynamicSpacing::Base32
        });

        div()
            .id(("thread", id.element_id()))
            .when(state.state.side_chat.is_some(), |row| {
                row.debug_selector(|| "sidebar-side-thread".into())
            })
            .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                let hovered = if *inside {
                    Some(id)
                } else if this.sidebar_hovered_thread == Some(id) {
                    None
                } else {
                    return;
                };
                if this.sidebar_hovered_thread != hovered {
                    this.sidebar_hovered_thread = hovered;
                    cx.notify();
                }
            }))
            .relative()
            .flex()
            .flex_none()
            .mx(gutter)
            .when(indented, |row| row.pl(GROUP_INDENT))
            // A group guide connects its nested threads.
            .when(indented, |row| {
                row.child(
                    div()
                        .absolute()
                        .left(gutter + gpui::rems(1. / 16.))
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .bg(group_color),
                )
            })
            .child(
                ListItem::new(("thread-body", id.element_id()))
                    .selected(active)
                    .render(theme)
                    .group(row_group)
                    .debug_selector(move || {
                        match variant {
                            ThreadRow::Folder => "sidebar-folder-row",
                            ThreadRow::Default => "sidebar-thread-row",
                            ThreadRow::Search | ThreadRow::Slim => "sidebar-slim-row",
                        }
                        .into()
                    })
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(row_height)
                    .when(active, |row| row.bg(selection))
                    .cursor_pointer()
                    .role(gpui::Role::Button)
                    .aria_label(row_label)
                    .tab_index(0)
                    .when_some(self.sidebar_thread_focus(id), |row, focus| {
                        row.track_focus(focus)
                    })
                    .border_0()
                    .border_r_2()
                    .focus_visible(move |row| row.border_color(focused_border))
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
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            if let Some(focus) = this.sidebar_thread_focus(id).cloned() {
                                this.open_context_menu_from(
                                    MenuKind::Thread(id),
                                    event.position,
                                    focus,
                                    cx,
                                );
                                window.focus(&this.sidebar_navigation.menu, cx);
                            } else {
                                this.open_context_menu(MenuKind::Thread(id), event.position, cx);
                            }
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
                            .rounded(theme::sizes::RADIUS_SM)
                            .bg(color)
                    }))
                    .children(drop_zone.map(|zone| drop_indicator(zone, accent)))
                    .child(contents),
            )
            .into_any_element()
    }
}
