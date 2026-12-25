use super::*;
use gpui::{deferred, Anchor};

use crate::components::{window_popover, Button, FadeText, IconButton, MenuEntry};
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};

impl DiffView {
    fn toggle_toolbar_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.toolbar_menu.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }
        self.comparison_picker = None;
        let action = |title, icon, handle: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let view = cx.weak_entity();
            let mut item = MenuEntry::new(title).on_click(move |window, cx| {
                let _ = view.update(cx, |view, cx| handle(view, window, cx));
            });
            item.icon = Some(icon);
            item
        };
        let refresh = action("Refresh changes", "refresh-cw", |view, _, cx| {
            view.refresh(cx)
        });
        let wrap = action("Wrap lines", "text-wrap", |_, _, cx| {
            SettingsStore::update(cx, |settings| {
                settings.diff_word_wrap = !settings.diff_word_wrap
            });
        })
        .toggled(self.word_wrap);
        let fold = action(
            if self.all_collapsed() {
                "Expand all files"
            } else {
                "Collapse all files"
            },
            if self.all_collapsed() {
                "chevrons-up-down"
            } else {
                "chevrons-down-up"
            },
            |view, _, cx| view.toggle_all(cx),
        );
        let stage = action(
            if self.all_staged() {
                "Unstage all"
            } else {
                "Stage all"
            },
            if self.all_staged() {
                "square-check"
            } else if self.any_staged() {
                "square-minus"
            } else {
                "square"
            },
            |view, _, cx| view.toggle_staged_all(cx),
        );
        let commit = action("Commit…", "git-branch", |view, window, cx| {
            view.toggle_commit_box(window, cx)
        });
        let mut next_unviewed = action("Next unviewed file", "eye", |view, _, cx| {
            if let Some(target) = view.next_unviewed_file() {
                view.navigate_review(target, cx);
            }
        });
        next_unviewed.disabled = self.next_unviewed_file().is_none();
        let show_fold = !self.files.is_empty();
        let show_git = show_fold && self.checkpoint.is_none() && self.comparison.is_none();
        let view = cx.weak_entity();
        let menu = cx.new(|cx| {
            let mut menu = ContextMenu::new(cx).entry(wrap).entry(refresh);
            if show_fold {
                menu = menu.entry(fold).entry(next_unviewed);
            }
            if show_git {
                menu = menu.separator().entry(stage).entry(commit);
            }
            let focus = menu.focus_handle(cx);
            menu.on_dismiss(move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    if view.toolbar_menu.take().is_some() && focus.contains_focused(window, cx) {
                        window.focus(&view.focus_handle, cx);
                    }
                    cx.notify();
                });
            })
        });
        window.focus(&menu.focus_handle(cx), cx);
        self.toolbar_menu = Some(menu);
        cx.notify();
    }

    fn render_tree(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let all_expanded = self.collapsed_folders.is_empty();
        let header = div()
            .debug_selector(|| "diff-tree-toolbar".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .h(theme.panel_toolbar_height())
            .pl(theme.spacing(DynamicSpacing::Base06) * 2.)
            .pr(theme.spacing(DynamicSpacing::Base06))
            .border_b_1()
            .border_color(theme.hairline())
            .child(div().font_weight(FontWeight::MEDIUM).child("Files"))
            .child(div().flex_1())
            .child(
                div()
                    .text_color(theme.text_muted)
                    .child(self.files.len().to_string()),
            )
            .when(
                self.tree_rows.iter().any(|(_, file)| file.is_none()),
                |header| {
                    header.child(
                        icon_button(
                            "diff-tree-fold",
                            if all_expanded {
                                "chevrons-down-up"
                            } else {
                                "chevrons-up-down"
                            },
                            theme,
                        )
                        .tooltip(tooltip(if all_expanded {
                            "Collapse all folders"
                        } else {
                            "Expand all folders"
                        }))
                        .on_click(cx.listener(
                            |view, _: &ClickEvent, _, cx| {
                                if view.collapsed_folders.is_empty() {
                                    view.collapsed_folders.extend(
                                        view.tree_rows
                                            .iter()
                                            .filter(|(_, file)| file.is_none())
                                            .map(|(path, _)| path.clone()),
                                    );
                                } else {
                                    view.collapsed_folders.clear();
                                }
                                view.sync_tree();
                                cx.notify();
                            },
                        )),
                    )
                },
            );
        let rows = gpui::uniform_list(
            "diff-file-tree",
            self.tree_rows.len(),
            cx.processor(|view, range: Range<usize>, _, cx| {
                (range.start..range.end.min(view.tree_rows.len()))
                    .map(|index| view.render_tree_row(index, cx))
                    .collect()
            }),
        );
        div()
            .flex()
            .flex_col()
            .w(gpui::relative(0.4))
            .flex_none()
            .min_h_0()
            .border_l_1()
            .bg(theme.panel_background)
            .border_color(theme.border)
            .child(header)
            .child(rows.flex_1().min_h_0())
    }

    fn render_tree_row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let (path, file) = &self.tree_rows[index];
        let folder = file.is_none();
        let selected = file.is_some() && *file == Some(self.current_review_position().file);
        let viewed = file.is_some_and(|index| self.viewed_files.contains(&self.files[index].path));
        let closed = self.collapsed_folders.contains(path);
        let depth = path.components().count().saturating_sub(1);
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let path = path.clone();
        let row_background = if selected {
            crate::sidebar::navigation_selection(&theme)
        } else {
            theme.panel_background
        };
        crate::components::ListItem::new(("diff-tree-row", index))
            .indent(depth)
            .selected(selected)
            .render(&theme)
            .mx(theme.spacing(DynamicSpacing::Base06))
            .h(theme.spacing(DynamicSpacing::Base32))
            .when(selected, |row| row.bg(row_background))
            .children((0..depth).map(|level| {
                div()
                    .absolute()
                    .left(
                        theme.spacing(DynamicSpacing::Base06)
                            + theme::sizes::LIST_INDENT * level as f32,
                    )
                    .top_0()
                    .bottom_0()
                    .w(px(1.))
                    .bg(theme.border_variant)
            }))
            .cursor_pointer()
            .aria_label(name.clone())
            .text_color(theme.text)
            .child(tree_row_icon(&name, folder.then_some(!closed), &theme))
            .child(
                FadeText::new(name, row_background)
                    .group(
                        "list-item",
                        theme.panel_background.blend(theme.ghost_hover),
                        theme.panel_background.blend(theme.ghost_element_active),
                    )
                    .render()
                    .flex_1(),
            )
            .when(viewed, |row| {
                row.child(icon("check", IconSize::XSmall.rems(), theme.status.success))
            })
            .tooltip(tooltip(path.to_string_lossy().into_owned()))
            .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
                if folder {
                    if !view.collapsed_folders.remove(&path) {
                        view.collapsed_folders.insert(path.clone());
                    }
                    view.sync_tree();
                } else if let Some(file) = view
                    .files
                    .iter()
                    .position(|file| Path::new(&file.path) == path)
                {
                    view.navigate_review(ReviewPosition { file, hunk: None }, cx);
                }
                cx.notify();
            }))
    }

    fn render_header(
        &self,
        theme: &Theme,
        colors: &DiffColors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (files, additions, deletions) = self.totals();
        let source = if self.checkpoint.is_some() {
            "Turn changes".to_owned()
        } else if let Some(comparison) = &self.comparison {
            comparison.label()
        } else {
            "Working tree".to_owned()
        };
        let comparison_open = self.comparison_picker.is_some();
        let overflow_open = self.toolbar_menu.is_some();
        div()
            .id("diff-toolbar")
            .debug_selector(|| "diff-toolbar".into())
            .w_full()
            .min_w_0()
            .bg(theme.tab_active_background)
            .flex()
            .flex_none()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .h(theme.panel_toolbar_height())
            .pl(theme.spacing(DynamicSpacing::Base06) * 2.)
            .pr(theme.spacing(DynamicSpacing::Base06))
            .border_b_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .id("diff-compare")
                    .debug_selector(|| "diff-toolbar-title".into())
                    .role(gpui::Role::Button)
                    .tab_index(0)
                    .aria_label(format!("Compare changes · {source}"))
                    .aria_expanded(comparison_open)
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .cursor_pointer()
                    .tooltip(tooltip("Compare changes"))
                    .child(
                        FadeText::new(source, theme.tab_active_background)
                            .render()
                            .flex_1(),
                    )
                    .child(icon(
                        "chevron-down",
                        IconSize::XSmall.rems(),
                        theme.text_muted,
                    ))
                    .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                        view.toggle_comparison_picker(window, cx)
                    })),
            )
            .when(files > 0, |header| {
                header
                    .child(
                        line_counts(additions, deletions, colors, theme)
                            .debug_selector(|| "diff-toolbar-counts".into()),
                    )
                    .child(
                        IconButton::new("diff-tree", "list-tree")
                            .toggled(self.file_tree_open)
                            .render(theme)
                            .aria_label("Changed files")
                            .tooltip(tooltip(if self.file_tree_open {
                                "Hide changed files"
                            } else {
                                "Show changed files"
                            }))
                            .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                                view.file_tree_open = !view.file_tree_open;
                                view.sync_tree();
                                cx.notify();
                            })),
                    )
            })
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(
                        IconButton::new("diff-overflow", "ellipsis")
                            .toggled(overflow_open)
                            .render(theme)
                            .debug_selector(|| "diff-overflow".into())
                            .aria_label("Diff actions")
                            .aria_expanded(overflow_open)
                            .tooltip(tooltip("Diff actions"))
                            .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                                view.toggle_toolbar_menu(window, cx)
                            })),
                    )
                    .when_some(self.toolbar_menu.clone(), |anchor, menu| {
                        anchor.child(
                            div().absolute().top_full().right_0().child(
                                deferred(window_popover(Anchor::TopRight, None, px(4.), menu))
                                    .with_priority(3),
                            ),
                        )
                    }),
            )
    }

    fn render_review_navigation(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let viewed = self.viewed_files.len();
        let total = self.files.len();
        let progress = format!("{viewed} / {total} viewed");
        let nav = |id: &'static str, glyph, label: &'static str, hunks, forward| {
            let target = self.adjacent_review_position(hunks, forward);
            IconButton::new(id, glyph)
                .disabled(target.is_none())
                .icon_size(IconSize::XSmall)
                .render(theme)
                .debug_selector(move || id.into())
                .aria_label(label)
                .tooltip(tooltip(label))
                .when_some(target, |button, target| {
                    button.on_click(
                        cx.listener(move |view, _, _, cx| view.navigate_review(target, cx)),
                    )
                })
        };
        div()
            .debug_selector(|| "diff-review-navigation".into())
            .flex()
            .flex_none()
            .items_center()
            .min_w_0()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .h(theme.spacing(DynamicSpacing::Base32))
            .pl(theme.spacing(DynamicSpacing::Base06) * 2.)
            .pr(theme.spacing(DynamicSpacing::Base06))
            .bg(theme.tab_active_background)
            .border_b_1()
            .border_color(theme.border_variant)
            .child(
                div()
                    .id("diff-review-progress")
                    .debug_selector(|| "diff-review-progress".into())
                    .role(gpui::Role::ProgressIndicator)
                    .aria_label("Files viewed")
                    .aria_value(progress.clone())
                    .aria_min_numeric_value(0.)
                    .aria_max_numeric_value(total as f64)
                    .aria_numeric_value(viewed as f64)
                    .tooltip(tooltip(progress.clone()))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .child(
                        div()
                            .flex_none()
                            .h(theme.spacing(DynamicSpacing::Base03))
                            .w(gpui::rems(1.75))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(theme.ghost_hover)
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(viewed as f32 / total as f32))
                                    .bg(theme.text_accent),
                            ),
                    )
                    .child(
                        FadeText::new(progress, theme.tab_active_background)
                            .render()
                            .flex_1()
                            .text_color(theme.text_muted),
                    ),
            )
            .child(nav(
                "diff-previous-file",
                "chevron-left",
                "Previous changed file",
                false,
                false,
            ))
            .child(nav(
                "diff-next-file",
                "chevron-right",
                "Next changed file",
                false,
                true,
            ))
            .child(div().w(px(1.)).h(gpui::rems(0.75)).bg(theme.border_variant))
            .child(nav(
                "diff-previous-hunk",
                "arrow-up",
                "Previous hunk",
                true,
                false,
            ))
            .child(nav("diff-next-hunk", "arrow-down", "Next hunk", true, true))
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index).copied() else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let colors = DiffColors::new(&theme);
        match row {
            Row::File { file } => self
                .render_file_header(file, &theme, &colors, cx)
                .into_any_element(),
            Row::Note { note, .. } => {
                let text = match note {
                    FileNote::Binary => "Binary file",
                    FileNote::NoTextChanges => "No text changes to display",
                };
                file_note(text, &theme).into_any_element()
            }
            Row::Hunk { file, hunk } => hunk_header(
                &self.files[file].hunks[hunk].header,
                &theme,
                self.word_wrap,
                index,
            )
            .into_any_element(),
            Row::Line {
                file,
                hunk,
                line,
                index,
            } => self
                .render_line(file, hunk, line, index, &theme, &colors, cx)
                .into_any_element(),
            Row::ShowMore { file, count } => self
                .render_show_more(file, count, &theme, cx)
                .into_any_element(),
            Row::Comment { id, .. } => {
                match self.comments.iter().find(|comment| comment.id == id) {
                    Some(comment) => self.render_comment(comment, &theme, cx).into_any_element(),
                    None => div().into_any_element(),
                }
            }
            Row::Draft { .. } => match &self.draft {
                Some(draft) => self.render_draft(draft, &theme, cx).into_any_element(),
                None => div().into_any_element(),
            },
        }
    }

    /// A diff line with its comment markers and the hover-only button that
    /// starts a comment on it.
    #[allow(clippy::too_many_arguments)]
    fn render_line(
        &self,
        file_index: usize,
        hunk: usize,
        line: usize,
        index: usize,
        theme: &Theme,
        colors: &DiffColors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let file = &self.files[file_index];
        let diff_line = &file.hunks[hunk].lines[line];
        let prepared = self
            .highlights
            .get(&file.path)
            .and_then(|lines| lines.get(index));
        let commented = self
            .comment_spans
            .get(&file.path)
            .is_some_and(|spans| spans.iter().any(|span| span.contains(&index)));
        let selected = match &self.selection {
            Some(selection) => {
                selection.path == file.path
                    && (selection.start.0.min(selection.end.0)
                        ..=selection.start.0.max(selection.end.0))
                        .contains(&index)
            }
            None => self
                .draft_span
                .as_ref()
                .is_some_and(|(path, span)| *path == file.path && span.contains(&index)),
        };
        let accent = theme.text_accent;

        div()
            .id(ElementId::Name(
                format!("diff-line-{file_index}-{index}").into(),
            ))
            .relative()
            .group(LINE_GROUP)
            .when(selected, |row| row.bg(accent.opacity(0.12)))
            .child(diff_row(
                diff_line,
                prepared,
                theme,
                colors,
                (!self.word_wrap).then(|| (self.scroll_left, self.widest_line.clone())),
            ))
            .when(!self.word_wrap, |row| {
                row.on_scroll(cx.listener(|view, event: &ScrollEvent, window, cx| {
                    let delta = event
                        .delta
                        .pixel_delta(LINE_HEIGHT.to_pixels(window.rem_size()));
                    let distance = if event.modifiers.shift && delta.x == Pixels::ZERO {
                        delta.y
                    } else if delta.x.abs() > delta.y.abs() {
                        delta.x
                    } else {
                        return;
                    };
                    let available = (view.list_state.viewport_bounds().size.width - CODE_INDENT)
                        .max(Pixels::ZERO);
                    let limit = (view.widest_line.get() - available).max(Pixels::ZERO);
                    let left = (view.scroll_left - distance).clamp(Pixels::ZERO, limit);
                    if left != view.scroll_left {
                        view.scroll_left = left;
                        cx.notify();
                    }
                    cx.stop_propagation();
                }))
            })
            .when(commented || selected, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(2.))
                        .bg(accent),
                )
            })
            .when_some(LineAnchor::of(diff_line), |row, anchor| {
                let down_path = file.path.clone();
                let move_path = file.path.clone();
                row.on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
                    view.extend_selection(&move_path, index, anchor, event, cx)
                }))
                .child(
                    div()
                        .id(ElementId::Name(
                            format!("diff-comment-line-{file_index}-{index}").into(),
                        ))
                        .debug_selector(move || format!("diff-comment-line-{file_index}-{index}"))
                        .absolute()
                        .top(px(1.))
                        .left(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(COMMENT_BUTTON_SIZE)
                        .rounded(theme::sizes::RADIUS_SM)
                        .bg(accent)
                        .cursor_pointer()
                        .opacity(0.)
                        .group_hover(LINE_GROUP, |button| button.opacity(1.))
                        .tooltip(tooltip("Comment · drag or shift-click for a range"))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                view.start_selection(&down_path, index, anchor, event, cx)
                            }),
                        )
                        .child(icon("plus", IconSize::XSmall.rems(), theme.surface)),
                )
            })
    }

    /// A saved comment as a compact card lined up with the code.
    fn render_comment(&self, comment: &Comment, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let id = comment.id;
        let element_id = id as usize;
        comment_container(theme, self.compact_toolbar).child(
            div()
                .flex()
                .items_start()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .pl(theme.spacing(DynamicSpacing::Base08))
                .pr(theme.spacing(DynamicSpacing::Base06))
                .py(theme.spacing(DynamicSpacing::Base06))
                .rounded(theme::sizes::RADIUS_LG)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.card_surface())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(theme.spacing(DynamicSpacing::Base03))
                        .text_size(LabelSize::Small.rems())
                        .line_height(LabelSize::Large.rems())
                        .text_color(theme.text)
                        .child(comment.text.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .child(
                            IconButton::new(("diff-comment-send", element_id), "composer-send")
                                .disabled(!self.can_send_to_agent(cx))
                                .render(theme)
                                .aria_label("Send comment to agent")
                                .tooltip(tooltip("Send comment to agent"))
                                .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
                                    view.send_comment(id, cx)
                                })),
                        )
                        .child(
                            icon_button(("diff-comment-edit", element_id), "pencil", theme)
                                .tooltip(tooltip("Edit comment"))
                                .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                                    view.edit_comment(id, window, cx)
                                })),
                        )
                        .child(
                            icon_button(("diff-comment-delete", element_id), "trash-2", theme)
                                .tooltip(tooltip("Delete comment"))
                                .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
                                    view.delete_comment(id, cx)
                                })),
                        ),
                ),
        )
    }

    /// The comment box: a multi-line editor with cancel and save actions.
    fn render_draft(&self, draft: &Draft, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let empty = draft.composer.read(cx).text().trim().is_empty();
        let label = if draft.editing.is_some() {
            "Save"
        } else {
            "Add to review"
        };
        comment_container(theme, self.compact_toolbar).child(
            div()
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base06))
                .px(theme.spacing(DynamicSpacing::Base08))
                .pt(theme.spacing(DynamicSpacing::Base08))
                .pb(theme.spacing(DynamicSpacing::Base08))
                .rounded(theme::sizes::RADIUS_LG)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.card_surface())
                .child(draft.composer.clone())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_end()
                        .gap(theme.spacing(DynamicSpacing::Base06))
                        .child(text_button("diff-draft-cancel", "Cancel", theme).on_click(
                            cx.listener(|view, _: &ClickEvent, window, cx| {
                                view.close_draft(window, cx)
                            }),
                        ))
                        .child(
                            Button::new("diff-draft-save", label)
                                .disabled(empty)
                                .render(theme)
                                .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                                    view.save_draft(window, cx)
                                })),
                        )
                        .child(
                            primary_button(
                                "diff-draft-send",
                                if self.compact_toolbar {
                                    "Send"
                                } else {
                                    "Send to agent"
                                },
                                !empty && self.can_send_to_agent(cx),
                                theme,
                            )
                            .debug_selector(|| "diff-draft-send".into())
                            .aria_label("Send comment to agent")
                            .on_click(cx.listener(
                                |view, _: &ClickEvent, window, cx| view.send_draft(window, cx),
                            )),
                        ),
                ),
        )
    }

    /// The bar listing pending comments, with actions to send or drop them.
    fn render_review_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let count = match self.comments.len() {
            1 => "1 pending comment".to_string(),
            count => format!("{count} pending comments"),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .h(theme.panel_toolbar_height())
            .pl(theme.spacing(DynamicSpacing::Base06) * 2.)
            .pr(theme.spacing(DynamicSpacing::Base06))
            .border_b_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.text_muted)
                    .child(count),
            )
            .child(
                Button::new("diff-review-clear", "Clear")
                    .disabled(self.draft.is_some())
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.clear_comments(cx)))
                    .render(theme),
            )
            .child(
                primary_button(
                    "diff-review-send",
                    "Send review",
                    self.draft.is_none() && self.can_send_to_agent(cx),
                    theme,
                )
                .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.send_comments(cx))),
            )
    }

    /// The commit message field with its actions.
    fn render_commit_box(
        &self,
        commit_box: &CommitBox,
        window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let staged = self
            .stage_states
            .values()
            .filter(|state| **state != StageState::Unstaged)
            .count();
        let summary = match staged {
            0 => "Nothing staged".to_string(),
            1 => "1 file staged".to_string(),
            count => format!("{count} files staged"),
        };
        let can_commit = self.can_commit(cx);
        let commit_label = if self.committing {
            "Committing…"
        } else {
            "Commit"
        };
        let focused = commit_box.input.focus_handle(cx).is_focused(window);
        let input_hover = theme.control_hover();
        div()
            .flex_none()
            .px(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base08))
            .border_b_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .p(theme.spacing(DynamicSpacing::Base08))
                    .rounded(theme::sizes::RADIUS_LG)
                    .border_1()
                    .border_color(theme.hairline())
                    .bg(theme.card_surface())
                    .child(
                        crate::components::input_frame(focused, theme)
                            .id("diff-commit-input-frame")
                            .when(!focused, |bar| bar.hover(move |s| s.bg(input_hover)))
                            .cursor_text()
                            .on_click({
                                let input = commit_box.input.clone();
                                move |_, window, cx| window.focus(&input.focus_handle(cx), cx)
                            })
                            .child(div().flex_1().min_w_0().child(commit_box.input.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base06))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(theme.text_muted)
                                    .child(summary),
                            )
                            .child(text_button("diff-commit-cancel", "Cancel", theme).on_click(
                                cx.listener(|view, _: &ClickEvent, window, cx| {
                                    view.close_commit_box(window, cx)
                                }),
                            ))
                            .child(
                                text_button("diff-commit-agent", "Ask agent", theme)
                                    .when(staged == 0 || !self.can_send_to_agent(cx), |button| {
                                        button.opacity(0.5).cursor_default()
                                    })
                                    .tooltip(tooltip("Have the agent write the message and commit"))
                                    .when(staged > 0 && self.can_send_to_agent(cx), |button| {
                                        button.on_click(cx.listener(
                                            |view, _: &ClickEvent, window, cx| {
                                                view.ask_agent_to_commit(window, cx)
                                            },
                                        ))
                                    }),
                            )
                            .child(
                                primary_button(
                                    "diff-commit-confirm",
                                    commit_label,
                                    can_commit,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    |view, _: &ClickEvent, window, cx| view.commit(window, cx),
                                )),
                            ),
                    ),
            )
    }

    fn render_file_header(
        &self,
        index: usize,
        theme: &Theme,
        colors: &DiffColors,
        cx: &mut Context<Self>,
    ) -> Div {
        let file = &self.files[index];
        let (additions, deletions) = self.line_counts[index];
        let collapsed = self.collapsed.contains(&file.path);
        let toggle_path = file.path.clone();
        let revert_path = file.path.clone();
        let stage_path = file.path.clone();
        let (stage_icon, stage_color, stage_label) = match self.stage_state(&file.path) {
            StageState::Staged => ("square-check", theme.text_accent, "Unstage file"),
            StageState::Partial => ("square-minus", theme.text_accent, "Stage file"),
            StageState::Unstaged => ("square", theme.text_muted, "Stage file"),
        };
        let viewed = self.viewed_files.contains(&file.path);
        let viewed_path = file.path.clone();
        let viewed_label = if viewed {
            "Mark as not viewed"
        } else {
            "Mark as viewed"
        };

        let background = theme.surface.blend(theme.elevated_surface.opacity(0.5));
        let header = div()
            .group("diff-file-heading")
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .h(theme.spacing(DynamicSpacing::Base32))
            .px(theme.spacing(DynamicSpacing::Base06))
            .bg(background)
            .border_b_1()
            .border_color(theme.hairline())
            .when(
                self.checkpoint.is_none() && self.comparison.is_none(),
                |header| {
                    header.child(
                        tinted_icon_button(
                            ("diff-file-stage", index),
                            stage_icon,
                            stage_color,
                            theme,
                        )
                        .tooltip(tooltip(stage_label))
                        .on_click(cx.listener(
                            move |view, _: &ClickEvent, _, cx| view.toggle_staged(&stage_path, cx),
                        )),
                    )
                },
            )
            .child(
                div()
                    .id(("diff-file-toggle", index))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .h_full()
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
                        view.toggle_collapsed(&toggle_path, cx)
                    }))
                    .child(icon(
                        if collapsed {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        IconSize::Small.px(theme),
                        theme.text_muted,
                    ))
                    .child(status_badge(file.status, theme, colors))
                    .child(path_label(file, theme, background))
                    .tooltip(tooltip(file.path.clone())),
            )
            .child({
                let path = file.path.clone();
                icon_button(("diff-copy-path", index), "copy", theme)
                    .size(ButtonSize::Default.rems())
                    .invisible()
                    .group_hover("diff-file-heading", |style| style.visible())
                    .tooltip(tooltip("Copy path"))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()))
                    })
            })
            .child(line_counts(additions, deletions, colors, theme))
            .child(
                IconButton::new(
                    ("diff-file-viewed", index),
                    if viewed { "circle-check" } else { "eye" },
                )
                .toggled(viewed)
                .render(theme)
                .debug_selector(move || format!("diff-file-viewed-{index}"))
                .aria_label(viewed_label)
                .tooltip(tooltip(viewed_label))
                .on_click(cx.listener(move |view, _, _, cx| view.toggle_viewed(&viewed_path, cx))),
            )
            .when(
                self.checkpoint.is_none() && self.comparison.is_none(),
                |header| {
                    header.child(
                        icon_button(("diff-file-revert", index), "rotate-ccw", theme)
                            .tooltip(tooltip("Revert file"))
                            .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                                view.confirm_revert(&revert_path, window, cx)
                            })),
                    )
                },
            );

        // Files are separated by a crisp 1px hairline border above each header.
        div()
            .when(index > 0, |separated| {
                separated.border_t_1().border_color(theme.hairline())
            })
            .child(header)
    }

    fn render_show_more(
        &self,
        index: usize,
        count: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let path = self.files[index].path.clone();
        let label = if count == 1 {
            "Show 1 more line".to_string()
        } else {
            format!("Show {count} more lines")
        };
        div()
            .flex()
            .justify_center()
            .py(theme.spacing(DynamicSpacing::Base06))
            .child(
                text_button(("diff-file-more", index), label, theme).on_click(
                    cx.listener(move |view, _: &ClickEvent, _, cx| view.show_more(&path, cx)),
                ),
            )
    }
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let colors = DiffColors::new(&theme);
        self.sync_highlight_appearance(theme.appearance, cx);

        let body = match &self.state {
            LoadState::Loading => centered_note("Loading changes…", theme.text_muted),
            LoadState::NoRepository => centered_note(
                "Turn diffs are unavailable because this project is not a git repository.",
                theme.text_muted,
            ),
            LoadState::Failed(error) => div().flex_1().min_h_0().child(
                div()
                    .id("diff-load-error")
                    .role(gpui::Role::Alert)
                    .px(theme.spacing(DynamicSpacing::Base12))
                    .pb(theme.spacing(DynamicSpacing::Base08))
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.status.error.opacity(0.8))
                    .child(error.clone()),
            ),
            LoadState::Loaded if self.files.is_empty() && self.incomplete_preview => div().flex_1(),
            LoadState::Loaded if self.files.is_empty() => {
                centered_note("No changes", theme.text_muted)
            }
            LoadState::Loaded => div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div().flex_1().min_w_0().child(
                        list(
                            self.list_state.clone(),
                            cx.processor(|view, index, _window, cx| view.render_row(index, cx)),
                        )
                        .size_full(),
                    ),
                )
                .when(self.file_tree_open, |body| {
                    body.child(self.render_tree(&theme, cx))
                }),
        };

        let view = cx.weak_entity();
        div()
            .on_children_prepainted(move |children, window, cx| {
                let Some(header) = children.first() else { return };
                let compact = header.size.width < gpui::rems(33.).to_pixels(window.rem_size());
                if let Some(view) = view.upgrade() && view.read(cx).compact_toolbar != compact {
                    cx.defer(move |cx| {
                        view.update(cx, |view, cx| {
                            view.compact_toolbar = compact;
                            cx.notify();
                        });
                    });
                }
            })
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.editor_background)
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, window, cx| view.finish_selection(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _: &MouseUpEvent, window, cx| view.finish_selection(window, cx)),
            )
            .child(self.render_header(&theme, &colors, cx))
            .children(self.comparison_picker(window, &theme, cx))
            .when(!self.files.is_empty(), |view| {
                view.child(self.render_review_navigation(&theme, cx))
            })
            .when(self.incomplete_preview, |view| view.child(div().id("diff-incomplete-preview").role(gpui::Role::Status).border_b_1()
                .border_color(theme.hairline()).bg(theme.element_background.opacity(0.4)).px(theme.spacing(DynamicSpacing::Base12)).py(theme.spacing(DynamicSpacing::Base06))
                .text_size(LabelSize::Small.rems()).text_color(theme.text_muted)
                .child("Showing tracked changes. Untracked changes could not be loaded. Refresh to retry.")))
            .when_some(self.commit_box.as_ref(), |view, commit_box| {
                view.child(self.render_commit_box(commit_box, window, &theme, cx))
            })
            .when(!self.comments.is_empty(), |view| {
                view.child(self.render_review_bar(&theme, cx))
            })
            .when_some(self.git_error.clone(), |view, error| {
                view.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_start()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .pl(theme.spacing(DynamicSpacing::Base08))
                        .pr(theme.spacing(DynamicSpacing::Base06))
                        .py(theme.spacing(DynamicSpacing::Base06))
                        .border_b_1()
                        .border_color(theme.hairline())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pt(theme.spacing(DynamicSpacing::Base02))
                                .text_color(colors.removed.opacity(0.85))
                                .child(error),
                        )
                        .child(
                            icon_button("diff-git-error-dismiss", "x", &theme)
                                .tooltip(tooltip("Dismiss"))
                                .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                                    view.git_error = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(body)
    }
}

#[cfg(test)]
mod toolbar_tests {
    use super::*;
    use crate::diff::FileStatus;
    use gpui::TestAppContext;

    #[test]
    fn large_font_diff_toolbar_keeps_title_clear_of_change_counts() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| settings.ui_font_size = 18.);
            theme::init(cx);
        });
        let (diff, cx) = app.add_window_view(|window, cx| {
            SettingsStore::apply_ui_rem_size(window, cx);
            DiffView::new(directory.path().to_path_buf(), cx)
        });
        cx.run_until_parked();
        diff.update_in(cx, |diff, _, cx| {
            diff.files.push(Arc::new(FileDiff {
                path: "README.md".into(),
                old_path: None,
                status: FileStatus::Modified,
                binary: false,
                hunks: Vec::new(),
            }));
            diff.line_counts.push((8400, 5100));
            diff.state = LoadState::Loaded;
            cx.notify();
        });

        for (width, compact) in [(880., false), (493., true), (250., true)] {
            cx.simulate_resize(gpui::size(px(width), px(560.)));
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
            let toolbar = cx.debug_bounds("diff-toolbar").unwrap();
            let title = cx.debug_bounds("diff-toolbar-title").unwrap();
            let counts = cx.debug_bounds("diff-toolbar-counts").unwrap();
            assert_eq!(toolbar.size.width, px(width));
            assert!(title.right() <= counts.left());
            assert_eq!(diff.read_with(cx, |diff, _| diff.compact_toolbar), compact);
        }
        let overflow = cx.debug_bounds("diff-overflow").unwrap();
        cx.simulate_click(overflow.center(), gpui::Modifiers::default());
        assert!(diff.read_with(cx, |diff, _| diff.toolbar_menu.is_some()));
        cx.simulate_keystrokes("end enter");
        diff.read_with(cx, |diff, _| {
            assert!(diff.toolbar_menu.is_none());
            assert!(diff.commit_box.is_some());
        });
    }
}
