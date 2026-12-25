use super::*;

impl DiffView {
    fn render_tree(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let all_expanded = self.collapsed_folders.is_empty();
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(40.))
            .px(px(8.))
            .border_b_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .px(px(4.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Files"),
            )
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
            .border_color(theme.hairline())
            .child(header)
            .child(rows.flex_1().min_h_0())
    }

    fn render_tree_row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let (path, file) = &self.tree_rows[index];
        let folder = file.is_none();
        let selected = file.is_some()
            && self
                .rows
                .get(self.list_state.logical_scroll_top().item_ix)
                .map(Row::file)
                == *file;
        let closed = self.collapsed_folders.contains(path);
        let depth = path.components().count().saturating_sub(1);
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let hover = theme.control_hover();
        let active = theme.control_active();
        let path = path.clone();
        div()
            .id(("diff-tree-row", index))
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(26.))
            .pl(px(8. + depth as f32 * 12.))
            .pr(px(6.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(if selected {
                theme.hairline()
            } else {
                gpui::transparent_black()
            })
            .cursor_pointer()
            .text_color(theme.text_muted)
            .when(selected, |row| row.bg(active).text_color(theme.text))
            .when(!selected, |row| {
                row.hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(active))
            })
            .child(tree_row_icon(&name, folder.then_some(!closed), &theme))
            .child(div().min_w_0().truncate().child(name))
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
                    if view.collapsed.remove(&view.files[file].path) {
                        view.sync_rows();
                    }
                    if let Some(item_ix) = view.rows.iter().position(
                        |row| matches!(row, Row::File { file: target } if *target == file),
                    ) {
                        view.list_state.scroll_to(gpui::ListOffset {
                            item_ix,
                            offset_in_item: px(0.),
                        });
                    }
                }
                cx.notify();
            }))
    }

    fn render_header(&self, theme: &Theme, colors: &DiffColors, cx: &mut Context<Self>) -> Div {
        let (files, additions, deletions) = self.totals();
        let summary = match self.state {
            LoadState::Loaded => match files {
                0 => "No changes".to_string(),
                1 => "1 file changed".to_string(),
                count => format!("{count} files changed"),
            },
            LoadState::Loading => "Loading changes…".to_string(),
            LoadState::NoRepository | LoadState::Failed(_) => "Changes unavailable".to_string(),
        };
        let (toggle_label, toggle_icon) = match self.all_collapsed() {
            true => ("Expand all", "chevrons-up-down"),
            false => ("Collapse all", "chevrons-down-up"),
        };

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(40.))
            .px(px(10.))
            .border_b_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.text)
                    .child(if self.checkpoint.is_some() {
                        "Turn changes".to_owned()
                    } else if let Some(comparison) = &self.comparison {
                        comparison.label()
                    } else {
                        self.base.as_ref().map_or_else(
                            || "Working tree".to_string(),
                            |base| format!("Changes since {base}"),
                        )
                    }),
            )
            .when(files > 0, |header| {
                header.child(line_counts(additions, deletions, colors))
            })
            .child(
                button("diff-compare", None, "Compare…", theme).on_click(cx.listener(
                    |view, _: &ClickEvent, window, cx| view.toggle_comparison_picker(window, cx),
                )),
            )
            .when(
                files > 0 && self.checkpoint.is_none() && self.comparison.is_none(),
                |header| {
                    let (stage_label, stage_icon) = if self.all_staged() {
                        ("Unstage all", "square-check")
                    } else if self.any_staged() {
                        ("Stage all", "square-minus")
                    } else {
                        ("Stage all", "square")
                    };
                    header
                        .child(
                            icon_button("diff-stage-all", stage_icon, theme)
                                .tooltip(tooltip(stage_label))
                                .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                                    view.toggle_staged_all(cx)
                                })),
                        )
                        .child(
                            button("diff-commit", None, "Commit…", theme).on_click(cx.listener(
                                |view, _: &ClickEvent, window, cx| {
                                    view.toggle_commit_box(window, cx)
                                },
                            )),
                        )
                },
            )
            .when(files > 0, |header| {
                header.child(
                    icon_button("diff-toggle-all", toggle_icon, theme)
                        .tooltip(tooltip(toggle_label))
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.toggle_all(cx))),
                )
            })
            .child(
                toolbar_button(
                    "diff-word-wrap",
                    "text-wrap",
                    px(24.),
                    theme::ICON_SMALL,
                    Some(self.word_wrap),
                    theme,
                )
                .tooltip(tooltip(if self.word_wrap {
                    "Disable diff line wrapping"
                } else {
                    "Enable diff line wrapping"
                }))
                .on_click(|_, _, cx| {
                    SettingsStore::update(cx, |settings| {
                        settings.diff_word_wrap = !settings.diff_word_wrap;
                    })
                }),
            )
            .child(
                icon_button("diff-refresh", "refresh-cw", theme)
                    .tooltip(tooltip(format!("Refresh · {summary}")))
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.refresh(cx))),
            )
            .when(files > 0, |header| {
                header.child(
                    toolbar_button(
                        "diff-tree",
                        "list-tree",
                        px(24.),
                        theme::ICON_SMALL,
                        Some(self.file_tree_open),
                        theme,
                    )
                    .tooltip(tooltip(if self.file_tree_open {
                        "Hide file tree"
                    } else {
                        "Show file tree"
                    }))
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                        view.file_tree_open = !view.file_tree_open;
                        view.sync_tree();
                        cx.notify();
                    })),
                )
            })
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
                row.on_scroll(cx.listener(|view, event: &ScrollEvent, _, cx| {
                    let delta = event.delta.pixel_delta(LINE_HEIGHT);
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
                        .absolute()
                        .top(px(1.))
                        .left(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(COMMENT_BUTTON_SIZE)
                        .rounded(theme::RADIUS_SM)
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
                        .child(icon("plus", px(11.), theme.surface)),
                )
            })
    }

    /// A saved comment as a compact card lined up with the code.
    fn render_comment(&self, comment: &Comment, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let id = comment.id;
        let element_id = id as usize;
        comment_container().child(
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .pl(px(10.))
                .pr(px(6.))
                .py(px(6.))
                .rounded(theme::RADIUS_LG)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.card_surface())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(px(3.))
                        .text_size(theme::TEXT_SMALL)
                        .line_height(px(17.))
                        .text_color(theme.text)
                        .child(comment.text.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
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
        let label = match draft.editing {
            Some(_) => "Save",
            None => "Comment",
        };
        comment_container().child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(10.))
                .pt(px(8.))
                .pb(px(8.))
                .rounded(theme::RADIUS_LG)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.card_surface())
                .child(draft.composer.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .child(text_button("diff-draft-cancel", "Cancel", theme).on_click(
                            cx.listener(|view, _: &ClickEvent, window, cx| {
                                view.close_draft(window, cx)
                            }),
                        ))
                        .child(
                            primary_button("diff-draft-save", label, !empty, theme).on_click(
                                cx.listener(|view, _: &ClickEvent, window, cx| {
                                    view.save_draft(window, cx)
                                }),
                            ),
                        ),
                ),
        )
    }

    /// The bar listing pending comments, with actions to send or drop them.
    fn render_review_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let count = match self.comments.len() {
            1 => "1 comment".to_string(),
            count => format!("{count} comments"),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(34.))
            .px(px(10.))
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
                text_button("diff-review-clear", "Clear", theme)
                    .on_click(cx.listener(|view, _: &ClickEvent, _, cx| view.clear_comments(cx))),
            )
            .child(
                primary_button("diff-review-send", "Send to agent", true, theme)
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
            .px(px(10.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(theme::RADIUS_LG)
                    .border_1()
                    .border_color(theme.hairline())
                    .bg(theme.card_surface())
                    .child(
                        div()
                            .id("diff-commit-input-frame")
                            .flex()
                            .items_center()
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(theme::RADIUS_MD)
                            .border_1()
                            .border_color(if focused {
                                theme.text_accent
                            } else {
                                theme.control_border()
                            })
                            .bg(theme.control_fill())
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
                            .gap(px(6.))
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
                                    .when(staged == 0, |button| {
                                        button.opacity(0.5).cursor_default()
                                    })
                                    .tooltip(tooltip("Have the agent write the message and commit"))
                                    .when(staged > 0, |button| {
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

        let header = div()
            .group("diff-file-heading")
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(32.))
            .px(px(8.))
            .bg(theme.surface.blend(theme.elevated_surface.opacity(0.5)))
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
                        .ml(px(-4.))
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
                    .gap(px(6.))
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
                        theme::ICON_SMALL,
                        theme.text_muted,
                    ))
                    .child(status_badge(file.status, theme, colors))
                    .child(path_label(file, theme))
                    .tooltip(tooltip(file.path.clone())),
            )
            .child({
                let path = file.path.clone();
                icon_button(("diff-copy-path", index), "copy", theme)
                    .size(px(20.))
                    .invisible()
                    .group_hover("diff-file-heading", |style| style.visible())
                    .tooltip(tooltip("Copy path"))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()))
                    })
            })
            .child(line_counts(additions, deletions, colors))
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
        div().flex().justify_center().py(px(6.)).child(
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
                    .px(px(12.))
                    .pb(px(8.))
                    .text_size(px(11.))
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

        div()
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.surface)
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(theme::TEXT_SMALL)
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
            .when(self.incomplete_preview, |view| view.child(div().id("diff-incomplete-preview").role(gpui::Role::Status).border_b_1()
                .border_color(theme.hairline()).bg(theme.element_background.opacity(0.4)).px(px(12.)).py(px(6.))
                .text_size(px(11.)).text_color(theme.text_muted)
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
                        .gap(px(8.))
                        .pl(px(10.))
                        .pr(px(6.))
                        .py(px(6.))
                        .border_b_1()
                        .border_color(theme.hairline())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pt(px(2.))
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
