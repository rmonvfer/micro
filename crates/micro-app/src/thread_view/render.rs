use super::*;

impl ThreadView {
    pub(super) fn render_row(
        &mut self,
        ix: usize,
        leading_space: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let body = match self.rows.get(ix).cloned() {
            Some(Row::Entry(entry)) => self.render_entry(entry, false, &theme, cx),
            Some(Row::AnswerText(entry)) => self.render_entry(entry, true, &theme, cx),
            Some(Row::Tools(range)) => self.render_tools(range, &theme, cx),
            Some(Row::Subagents(range)) => self.render_subagent_group(range, &theme, cx),
            Some(Row::Work { index, seconds }) => {
                self.render_turn_fold(index, worked_label(seconds), &theme, cx)
            }
            Some(Row::Stopped { index, seconds }) => {
                let label = seconds.map_or_else(
                    || "You stopped this response".into(),
                    |seconds| format!("You stopped after {}", work_duration(seconds)),
                );
                self.render_turn_fold(index, label, &theme, cx)
            }
            Some(Row::FollowUps) => self.render_follow_ups(&theme, cx).into_any_element(),
            Some(Row::Working) => {
                let elapsed = self.thread.read(cx).elapsed_work();
                let label = elapsed.map_or_else(
                    || "Working…".into(),
                    |elapsed| format!("Working for {}", work_duration(elapsed.as_secs())),
                );
                TurnFold::frame(&theme)
                    .child(TurnFold::label("turn-working".into(), label, None, &theme))
                    .into_any_element()
            }
            None => return div().into_any_element(),
        };
        let settings = SettingsStore::get(cx);
        let entries = &self.thread.read(cx).transcript.entries;
        let spacing = match &self.rows[ix] {
            Row::Work { .. } | Row::Stopped { .. } | Row::Working => 6.,
            Row::FollowUps => 8.,
            Row::Tools(_) | Row::Subagents(_)
                if self
                    .rows
                    .get(ix + 1)
                    .is_some_and(|next| work_log_row(next, entries)) =>
            {
                0.
            }
            Row::Tools(_) | Row::Subagents(_) => 8.,
            Row::AnswerText(_) => 16.,
            Row::Entry(index) => match &entries[*index] {
                Entry::Assistant { .. } | Entry::ProviderRetry(_) | Entry::Tool(_)
                    if work_log_row(&self.rows[ix], entries)
                        && self
                            .rows
                            .get(ix + 1)
                            .is_some_and(|next| work_log_row(next, entries)) =>
                {
                    0.
                }
                Entry::User { .. }
                    if matches!(entries.get(index + 1), Some(Entry::User { .. })) =>
                {
                    4.
                }
                Entry::User { .. } => 16.,
                Entry::Assistant { .. }
                    if matches!(
                        entries.get(index + 1),
                        Some(Entry::Worked { .. } | Entry::User { .. }) | None
                    ) =>
                {
                    16.
                }
                _ => 8.,
            },
        };
        let row_padding = if settings.density == Density::Compact {
            spacing / 2.
        } else {
            spacing
        };
        self.lane
            .frame(px(settings.chat_width_px()))
            .when(ix == 0, |row| row.pt(leading_space))
            .child(
                div()
                    .when(ix == 0, |content| {
                        content.debug_selector(|| "transcript-first-entry".into())
                    })
                    .w_full()
                    .max_w(px(settings.chat_width_px()))
                    .pb(px(row_padding))
                    .child(body),
            )
            .into_any_element()
    }

    pub(super) fn render_entry(
        &mut self,
        ix: usize,
        text_only: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (entry, ends_turn) = {
            let thread = self.thread.read(cx);
            let entries = &thread.transcript.entries;
            let Some(entry) = entries.get(ix).cloned() else {
                return div().into_any_element();
            };
            let ends_turn = matches!(
                entries.get(ix + 1),
                Some(Entry::Worked { .. } | Entry::User { .. })
            ) || (ix + 1 == entries.len() && !thread.is_running());
            (entry, ends_turn)
        };
        match &entry {
            Entry::User {
                timestamp,
                text,
                images,
                files,
            } => self.render_user(ix, *timestamp, text, images, files, theme, cx),
            Entry::Assistant { streaming, .. } => {
                let live = !streaming.is_empty();
                let style = markdown_style(cx);
                let blocks: Vec<Block> = entry.assistant_blocks().into_iter().cloned().collect();
                let last = blocks.len().saturating_sub(1);
                let text: String = blocks
                    .iter()
                    .filter_map(|block| match block {
                        Block::Text(text) => Some(text.as_str()),
                        Block::Thinking(_) => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let rendered: Vec<AnyElement> = blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, block)| !text_only || matches!(block, Block::Text(_)))
                    .map(|(index, block)| match block {
                        Block::Text(text) => {
                            let key = (ix, index);
                            let markdown = self.markdown_for(key, text);
                            div()
                                .min_w_0()
                                .px(px(4.))
                                .py(px(2.))
                                .child(self.render_found_markdown(
                                    key,
                                    None,
                                    &markdown,
                                    ("markdown", ix * 1000 + index),
                                    theme,
                                    &style,
                                    cx,
                                ))
                                .into_any_element()
                        }
                        Block::Thinking(text) => self.render_thinking(
                            (ix, index),
                            text,
                            live && index == last,
                            theme,
                            cx,
                        ),
                    })
                    .collect();
                let group = SharedString::from(format!("assistant-{ix}"));
                div()
                    .group(group.clone())
                    .flex()
                    .min_w_0()
                    .flex_col()
                    .gap(px(4.))
                    .children(rendered)
                    .when(ends_turn && !text.is_empty(), |column| {
                        column.child(
                            div()
                                .px(px(4.))
                                .invisible()
                                .group_hover(group, |style| style.visible())
                                .child(self.render_actions(ix, text, theme, cx)),
                        )
                    })
                    .into_any_element()
            }
            Entry::Interrupted { .. } => work_log::system_divider(
                format!("interrupt-{ix}"),
                Some("circle-stop"),
                "Run interrupted".into(),
                theme,
            )
            .into_any_element(),
            Entry::Compaction { summary } => {
                let detail = summary.clone();
                work_log::system_divider(
                    format!("compaction-{ix}"),
                    Some("minimize-2"),
                    "Context compacted".into(),
                    theme,
                )
                .when(!detail.trim().is_empty(), |row| {
                    row.tooltip(tooltip(detail))
                })
                .into_any_element()
            }
            Entry::CompactionActivity(activity) => self.render_compaction(ix, activity, theme, cx),
            Entry::ProviderRetry(activity) => self.render_provider_retry(ix, activity, theme, cx),
            Entry::SandboxApproval(activity) => self.render_approval(activity, theme, cx),
            Entry::ModelChanged {
                provider,
                model,
                previous,
            } => {
                let label = previous.as_ref().map_or_else(
                    || format!("Switched to {model}"),
                    |(previous_provider, previous_model)| {
                        work_log::model_change_label(
                            previous_provider,
                            previous_model,
                            provider,
                            model,
                        )
                    },
                );
                work_log::system_divider(format!("model-change-{ix}"), None, label, theme)
                    .tooltip(tooltip(provider.clone()))
                    .into_any_element()
            }
            Entry::SelectionChanged { from, to } => {
                let label = work_log::selection_change_label(from, to);
                work_log::system_divider(format!("model-change-{ix}"), None, label, theme)
                    .into_any_element()
            }
            Entry::Tool(call) => self.render_step(call, theme, cx),
            Entry::Notice { text, kind } => work_log::notice_row(ix, text, *kind, theme),
            Entry::Worked { seconds } => TurnFold::frame(theme)
                .child(TurnFold::label(
                    format!("turn-work-{ix}"),
                    worked_label(Some(*seconds)),
                    None,
                    theme,
                ))
                .into_any_element(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_user(
        &self,
        ix: usize,
        timestamp: i64,
        text: &str,
        images: &[Arc<Image>],
        files: &[micro_types::FileAttachment],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!("user-{ix}"));
        let copy = text.to_string();
        let has_text = !text.is_empty();
        let entries = &self.thread.read(cx).transcript.entries;
        let previous = ix
            .checked_sub(1)
            .is_some_and(|i| matches!(entries[i], Entry::User { .. }));
        let next = matches!(entries.get(ix + 1), Some(Entry::User { .. }));
        let actions = self.turn_message_actions(ix, theme, cx);
        let (inline_actions, attachment_actions) = if has_text {
            (actions, None)
        } else {
            (None, actions)
        };
        let pictures = (!images.is_empty()).then(|| {
            let frame = div()
                .debug_selector(move || format!("user-image-preview-{ix}"))
                .w(px(240.))
                .max_w(relative(0.8))
                .h(px(144.))
                .flex()
                .gap(px(1.))
                .rounded(theme::RADIUS_LG)
                .when(previous, |frame| frame.rounded_tr(theme::RADIUS_SM))
                .when(has_text || next, |frame| frame.rounded_br(theme::RADIUS_SM))
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.hairline())
                .overflow_hidden();
            let images = Rc::new(images.to_vec());
            let focus = theme.control_hover();
            let tile = |index: usize| {
                let images = images.clone();
                let extra = (index == 3 && images.len() > 4).then(|| images.len() - index);
                let content = match extra {
                    Some(count) => div()
                        .flex()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(format!("+{count}"))
                        .into_any_element(),
                    None => img(images[index].clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                };
                div()
                    .id(SharedString::from(format!("user-image-{ix}-{index}")))
                    .debug_selector(move || format!("user-image-{ix}-{index}"))
                    .role(gpui::Role::Button)
                    .aria_label(extra.map_or_else(
                        || format!("Open image {} of {}", index + 1, images.len()),
                        |count| format!("Show {count} more images"),
                    ))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_image_gallery(images.as_ref().clone(), index, window, cx);
                    }))
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(theme.user_bubble())
                    .tab_index(0)
                    .focus_visible(move |style| style.bg(focus))
                    .child(content)
            };
            let pair = |first| {
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .gap(px(1.))
                    .child(tile(first))
                    .child(tile(first + 1))
            };
            match images.len() {
                1 => frame.child(tile(0)),
                2 => frame.child(tile(0)).child(tile(1)),
                3 => frame.child(tile(0)).child(pair(1).flex_col()),
                _ => frame.flex_col().child(pair(0)).child(pair(2)),
            }
        });
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(4.))
            .when(self.thread.read(cx).is_read_steer(timestamp), |message| {
                message.child(follow_ups::steer_marker(timestamp, false, theme))
            })
            .children(pictures)
            .when(!files.is_empty(), |column| {
                column.child(
                    div().flex().flex_wrap().justify_end().gap(px(4.)).children(
                        files
                            .iter()
                            .enumerate()
                            .map(|(index, file)| self.sent_file_chip(ix, index, file, theme, cx)),
                    ),
                )
            })
            .children(attachment_actions)
            .when(has_text, |column| {
                column.child(
                    div()
                        .group(group.clone())
                        .w_full()
                        .flex()
                        .justify_end()
                        .items_center()
                        .gap(px(6.))
                        // The copy button waits beside the bubble, taking no
                        // extra line.
                        .child(
                            div()
                                .invisible()
                                .group_hover(group, |style| style.visible())
                                .flex()
                                .items_center()
                                .children(inline_actions)
                                .child(self.copy_button(ix, copy, theme, cx)),
                        )
                        .child(
                            div()
                                .max_w(relative(0.8))
                                .px(px(13.))
                                .py(px(10.))
                                .rounded(theme::RADIUS_LG)
                                .when(previous || !images.is_empty(), |bubble| {
                                    bubble.rounded_tr(theme::RADIUS_SM)
                                })
                                .when(next, |bubble| bubble.rounded_br(theme::RADIUS_SM))
                                .border_1()
                                .border_color(theme.hairline())
                                .bg(theme.user_bubble())
                                .text_size(px(SettingsStore::get(cx).ui_font_size))
                                .line_height(relative(1.5))
                                .text_color(theme.message_foreground())
                                .child(self.render_found_user_text(ix, text, theme, cx)),
                        ),
                )
            })
            .into_any_element()
    }

    fn turn_message_actions(
        &self,
        ix: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thread = self.thread.read(cx);
        if thread.is_running() {
            return None;
        }
        let number = thread.transcript.entries[..ix]
            .iter()
            .filter(|entry| matches!(entry, Entry::User { .. }))
            .count();
        let entry = thread.turn_history.users.get(number)?.clone();
        let checkpoint = thread
            .turn_history
            .checkpoints
            .iter()
            .find(|checkpoint| checkpoint.entry == entry)
            .cloned();
        let can_edit = thread.state.draft.is_empty()
            && !thread.needs_answer()
            && !self.file_batch_pending()
            && self.images.is_empty();
        if checkpoint.is_none() && !can_edit {
            return None;
        }
        let edits_files = checkpoint.is_some();
        let latest = thread
            .turn_history
            .latest_checkpoint
            .as_ref()
            .is_some_and(|last| last.entry == entry);
        Some(div().flex().justify_end().gap(px(4.))
            .when_some(checkpoint, |row, checkpoint| {
                row.child(icon_button(("turn-changes", ix), "file-diff", theme)
                    .tooltip(tooltip(if latest { "Changes from latest turn" } else { "Changes from this turn" }))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(ThreadViewEvent::OpenTurnDiff(checkpoint.clone()));
                    })))
            })
            .when(can_edit, |row| {
                row.child(icon_button(("edit-from-here", ix), "pencil", theme)
                    .tooltip(tooltip("Edit from here"))
                    .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                        let entry = entry.clone();
                        let answer = window.prompt(
                            gpui::PromptLevel::Warning,
                            "Edit from here?",
                            Some(if edits_files {
                                "Rewind the conversation and reverse the file changes recorded from this turn onward."
                            } else {
                                "Rewind the conversation and put this message back in the composer. The working tree will be kept as it is."
                            }),
                            &["Edit from here", "Cancel"],
                            cx,
                        );
                        cx.spawn(async move |view, cx| {
                            if answer.await == Ok(0) {
                                let _ = view.update(cx, |view, cx| {
                                    view.thread.update(cx, |thread, cx| thread.edit_from(entry, cx));
                                });
                            }
                        }).detach();
                    })))
            })
            .into_any_element())
    }

    fn copy_button(
        &self,
        ix: usize,
        text: String,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copied = self
            .copied
            .is_some_and(|(entry, at)| entry == ix && at.elapsed() < Duration::from_secs(2));
        icon_button(
            ("copy-message", ix),
            if copied { "check" } else { "copy" },
            theme,
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            this.copied = Some((ix, Instant::now()));
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }))
        .into_any_element()
    }

    fn render_actions(
        &self,
        ix: usize,
        text: String,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .ml(px(-4.))
            .child(self.copy_button(ix, text, theme, cx))
            .into_any_element()
    }

    pub(super) fn render_question(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thread = self.thread.read(cx);
        let question = thread.questions.front()?;
        if let Some(batch) = question.questionnaire.clone() {
            return Some(self.render_questionnaire(&batch, theme, cx));
        }
        let options = question.options.clone();
        let free_text = options.is_empty();
        let pending = thread.questions.len();
        Some(
            div()
                .flex()
                .flex_col()
                .rounded(theme::RADIUS_LG)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.card_surface())
                .font_family(theme::UI_FONT_FAMILY)
                .overflow_hidden()
                .gap(px(10.))
                .px(px(16.))
                .py(px(14.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .text_size(theme::TEXT_DEFAULT)
                        .text_color(theme.text)
                        .child(div().flex_1().child(question.title.clone()))
                        .when(pending > 1, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_size(theme::TEXT_SMALL)
                                    .text_color(theme.text_muted)
                                    .child(format!("1 of {pending}")),
                            )
                        }),
                )
                .children(question.detail.clone().map(|detail| {
                    div()
                        .text_size(ROW_TEXT)
                        .text_color(theme.text_muted)
                        .child(detail)
                }))
                .when(free_text, |card| {
                    card.child(
                        crate::components::input_frame(false, theme)
                            .h(px(34.))
                            .child(self.answer.clone()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(6.))
                        .pt(px(2.))
                        .child(
                            crate::components::muted_button(
                                "answer-dismiss",
                                None,
                                "Dismiss",
                                theme,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.thread
                                        .update(cx, |thread, cx| thread.dismiss_question(cx));
                                },
                            )),
                        )
                        .children(options.into_iter().enumerate().map(|(index, option)| {
                            let label = match (question.method.as_str(), option.as_str()) {
                                ("confirm", "yes") => "Yes".to_string(),
                                ("confirm", "no") => "No".to_string(),
                                _ => option.clone(),
                            };
                            let button = if index == 0 {
                                crate::components::primary_button(("answer", index), label, theme)
                            } else {
                                crate::components::button(("answer", index), None, label, theme)
                            };
                            button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let option = option.clone();
                                this.thread
                                    .update(cx, |thread, cx| thread.choose(&option, cx));
                                window.focus(&this.composer.focus_handle(cx), cx);
                            }))
                        })),
                )
                .into_any_element(),
        )
    }

    /// Attachments and their preparation status, above the prompt text.
    pub(super) fn render_attachments(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let files = !self.thread.read(cx).state.draft.files.is_empty();
        let file_status = self.file_note.clone().or_else(|| {
            self.file_batch_pending()
                .then(|| "Preparing attachments…".into())
        });
        if self.images.is_empty() && self.image_note.is_none() && !files && file_status.is_none() {
            return None;
        }
        let hover = theme.control_hover();
        let active = theme.control_active();
        let chips =
            self.images.iter().map(|image| {
                let id = image.id;
                let group = SharedString::from(format!("composer-image-{id}"));
                div()
                    .group(group.clone())
                    .relative()
                    .flex_none()
                    .child(
                        thumbnail(
                            image.preview.clone(),
                            ATTACHMENT_SIZE,
                            theme::RADIUS_MD,
                            theme,
                        )
                        .when(image.attachment.is_none(), |preview| preview.opacity(0.5)),
                    )
                    .child(
                        div()
                            .id(("composer-image-remove", id))
                            .absolute()
                            .top(px(-6.))
                            .right(px(-6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(18.))
                            .rounded(theme::RADIUS_SM)
                            .border_1()
                            .border_color(theme.control_border())
                            .bg(theme.control_fill())
                            .cursor_pointer()
                            .invisible()
                            .group_hover(group, |style| style.visible())
                            .hover(move |style| style.bg(hover))
                            .active(move |style| style.bg(active))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.remove_image(id, cx)
                            }))
                            .child(icon("x", px(10.), theme.text_muted)),
                    )
                    .into_any_element()
            });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .px(px(18.))
                .pt(px(14.))
                .when(!self.images.is_empty(), |column| {
                    column.child(div().flex().flex_wrap().gap(px(8.)).children(chips))
                })
                .when(files, |column| {
                    column.child(self.render_file_chips(theme, cx))
                })
                .children(
                    self.image_note
                        .clone()
                        .into_iter()
                        .chain(file_status)
                        .map(|note| {
                            div()
                                .text_size(theme::TEXT_SMALL)
                                .text_color(theme.text_muted)
                                .child(note)
                        }),
                )
                .into_any_element(),
        )
    }

    /// The attachment menu or the full-width list of composer completions.
    pub(super) fn render_palette(
        &self,
        palette: Palette,
        reveal: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = row_count(&palette.sections);
        let view = cx.weak_entity();
        let on_click: RowHandler = Rc::new(move |index, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.palette_selected = index;
                this.accept_palette(false, window, cx);
            });
        });
        let view = cx.weak_entity();
        let on_hover: RowHandler = Rc::new(move |index, _, cx| {
            let _ = view.update(cx, |this, cx| {
                if this.palette_selected != index {
                    this.palette_selected = index;
                    cx.notify();
                }
            });
        });
        let is_add = palette.kind == PaletteKind::Add;
        let list = MenuList {
            id: "composer-palette",
            sections: palette.sections,
            selected: self.palette_selected.min(count.saturating_sub(1)),
            reveal,
            on_click,
            on_hover,
        };
        let width = self
            .composer
            .read(cx)
            .bounds()
            .map(|bounds| bounds.size.width + px(34.));
        let menu =
            composer_menus::popover(theme::RADIUS_LG, theme)
                .occlude()
                .when_some(width, |menu, width| {
                    menu.w(if is_add { width.min(px(300.)) } else { width })
                })
                .when(is_add, |panel| {
                    panel.on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.dismiss_menu(window, cx)
                    }))
                })
                .child(list.render(&self.palette_scroll, theme))
                .when(count == 0, |panel| {
                    panel.child(
                        div()
                            .flex()
                            .items_center()
                            .h(ROW_HEIGHT)
                            .px(px(16.))
                            .mt(px(-6.))
                            .mb(px(6.))
                            .text_size(ROW_TEXT)
                            .text_color(theme.text_muted)
                            .child("No matches"),
                    )
                });
        composer_popup(
            menu,
            Anchor::BottomLeft,
            if is_add { px(TOOLBAR_PADDING) } else { px(0.) },
        )
        .into_any_element()
    }

    pub(super) fn toggle_picker_permissions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker_permissions_open {
            self.close_access(window, cx);
        } else {
            self.picker_permissions_open = true;
            self.access_preview = self.thread.read(cx).access();
            window.focus(&self.access_focus, cx);
            cx.notify();
        }
    }

    pub(super) fn close_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker_permissions_open {
            self.picker_permissions_open = false;
            self.access_preview = None;
            window.focus(&self.picker_permissions_trigger, cx);
            cx.notify();
        } else {
            self.close_menu(window, cx);
        }
    }

    /// The access menu: how freely the agent may act.
    pub(super) fn render_access(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement {
        let current = self.thread.read(cx).access();
        let shown = self.access_preview.or(current);
        let hairline = theme.hairline();
        let hover = theme.control_hover();
        let active = theme.control_active();
        let segments = Access::ALL
            .into_iter()
            .enumerate()
            .map(|(index, access)| {
                let selected = Some(access) == current;
                let name = access_icon(access);
                div()
                    .id(("access", index))
                    .debug_selector(move || format!("permission-{}", access.sandbox()))
                    .role(gpui::Role::RadioButton)
                    .aria_label(access.label())
                    .aria_toggled(selected.into())
                    .flex()
                    .flex_1()
                    .h(px(24.))
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(if selected {
                        hairline
                    } else {
                        gpui::transparent_black()
                    })
                    .when(selected, |row| row.bg(active))
                    .when(!selected && Some(access) == self.access_preview, |row| {
                        row.bg(hover)
                    })
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over {
                            this.access_preview = Some(access);
                        } else if this.access_preview == Some(access) {
                            this.access_preview = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.thread
                            .update(cx, |thread, cx| thread.set_access(access, cx));
                        this.close_access(window, cx);
                    }))
                    .child(icon(
                        name,
                        px(14.),
                        if selected || shown == Some(access) {
                            theme.text
                        } else {
                            theme.text_muted
                        },
                    ))
            })
            .collect::<Vec<_>>();
        composer_menus::popover(theme::RADIUS_LG, theme)
            .id("composer-permissions")
            .occlude()
            .track_focus(&self.access_focus)
            .w(px(ACCESS_WIDTH))
            .px(px(8.))
            .py(px(6.))
            .gap(px(6.))
            .debug_selector(|| "composer-permissions".into())
            .max_w_full()
            .when(!self.picker_permissions_open, |menu| {
                menu.on_mouse_down_out(
                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.dismiss_menu(window, cx)
                    }),
                )
            })
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let shown = this
                    .access_preview
                    .or_else(|| this.thread.read(cx).access());
                let index = Access::ALL
                    .iter()
                    .position(|mode| Some(*mode) == shown)
                    .unwrap_or_default();
                match event.keystroke.key.as_str() {
                    "left" | "up" => {
                        this.access_preview = Some(Access::ALL[index.saturating_sub(1)])
                    }
                    "right" | "down" => {
                        this.access_preview =
                            Some(Access::ALL[(index + 1).min(Access::ALL.len() - 1)])
                    }
                    "enter" | "space" => {
                        this.thread
                            .update(cx, |thread, cx| thread.set_access(Access::ALL[index], cx));
                        this.close_access(window, cx);
                    }
                    "escape" => this.close_access(window, cx),
                    "tab" if this.picker_permissions_open => this.close_access(window, cx),
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .child("Permissions"),
            )
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(theme::RADIUS_MD)
                    .border_1()
                    .border_color(hairline)
                    .bg(theme.badge_fill())
                    .children(segments),
            )
            .children(shown.map(|shown| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(shown.label()),
                    )
                    .child(
                        div()
                            .min_h(px(32.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(theme.text_muted)
                            .child(shown.description()),
                    )
            }))
    }

    /// The attempts popover: how many attempts the next prompt runs as and,
    /// when more than one, the model each runs with.
    pub(super) fn render_attempts(&self, theme: &Theme, cx: &mut Context<Self>) -> gpui::Div {
        let count = self.attempt_models.len();
        let hover = theme.control_hover();
        let active = theme.control_active();
        let hairline = theme.hairline();
        let counts = (1..=MAX_ATTEMPTS).map(|choice| {
            let is_selected = choice == count;
            div()
                .id(("attempt-count", choice))
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(px(26.))
                .rounded(theme::RADIUS_MD)
                .border_1()
                .border_color(if is_selected {
                    hairline
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .text_size(ROW_TEXT)
                .text_color(match is_selected {
                    true => theme.text,
                    false => theme.text_muted,
                })
                .when(is_selected, |button| button.bg(active))
                .hover(move |style| {
                    style
                        .bg(if is_selected { active } else { hover })
                        .border_color(hairline)
                })
                .active(move |style| style.bg(active).border_color(hairline))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_attempt_count(choice, cx)
                }))
                .child(format!("{choice}×"))
        });
        let models: Vec<AnyElement> = match count {
            1 => Vec::new(),
            _ => self
                .attempt_models
                .iter()
                .enumerate()
                .map(|(index, model)| {
                    let name = self.attempt_model_name(model.as_ref(), cx);
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(30.))
                        .px(px(14.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(12.))
                                .text_size(ROW_TEXT)
                                .text_color(theme.text_muted)
                                .child(attempt_letter(index).to_string()),
                        )
                        .child(
                            div()
                                .id(("attempt-model", index))
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(6.))
                                .h(px(26.))
                                .px(px(8.))
                                .rounded(theme::RADIUS_MD)
                                .border_1()
                                .border_color(theme.control_border())
                                .bg(theme.control_fill())
                                .cursor_pointer()
                                .text_size(ROW_TEXT)
                                .text_color(theme.text)
                                .hover(move |style| style.bg(hover))
                                .active(move |style| style.bg(active))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.open_attempt_model(index, window, cx)
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(short_model_name(&name).to_string()),
                                )
                                .child(icon(
                                    "chevron-down",
                                    theme::ICON_XSMALL,
                                    theme.text_placeholder,
                                )),
                        )
                        .into_any_element()
                })
                .collect(),
        };
        composer_menus::popover(theme::RADIUS_LG, theme)
            .w(px(ATTEMPTS_WIDTH))
            .py(px(4.))
            .on_mouse_down_out(
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.dismiss_menu(window, cx)),
            )
            .child(composer_menus::caption("Attempts", theme))
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .px(px(8.))
                    .pb(px(4.))
                    .children(counts),
            )
            .when(count > 1, |popover| {
                popover
                    .child(composer_menus::caption("Models", theme))
                    .children(models)
                    .child(
                        div()
                            .px(px(14.))
                            .pt(px(4.))
                            .pb(px(6.))
                            .text_size(px(11.5))
                            .text_color(theme.text_placeholder)
                            .child("Each attempt works in a worktree of its own."),
                    )
            })
    }

    pub(super) fn render_scroll_to_bottom(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.rows.is_empty() || self.list.is_following_tail() {
            return None;
        }
        let base = theme.menu_surface();
        let (_, hover, pressed, hairline) = crate::components::tonal_control_colors(theme);
        Some(
            div()
                .absolute()
                .bottom(px(12.))
                .left_0()
                .right(
                    self.lane
                        .inset_end(px(SettingsStore::get(cx).chat_width_px())),
                )
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("scroll-to-bottom")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(30.))
                        .rounded(theme::RADIUS_MD)
                        .border_1()
                        .border_color(hairline)
                        .bg(base)
                        .shadow(crate::components::elevated_shadow())
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .active(move |style| style.bg(pressed))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.list.set_follow_mode(FollowMode::Tail);
                            cx.notify();
                        }))
                        .child(icon("arrow-down", theme::ICON_SMALL, theme.text_muted)),
                )
                .into_any_element(),
        )
    }
}

impl ThreadView {
    pub(super) fn render_draft_heading(&self, theme: &Theme, cx: &mut Context<Self>) -> gpui::Div {
        if self.embedded {
            return div()
                .text_size(px(16.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme.text)
                .child("Ask a side question");
        }
        let thread = self.thread.read(cx);
        let project = (!thread.state.chat).then(|| crate::store::project_name(&thread.project));
        let compact = self.lane.compact;
        let size = px(if compact { 24. } else { 30. });
        let hover = theme.text;
        let project_link = |label: String, prominent: bool| {
            div()
                .id("draft-project")
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(if prominent { size } else { theme::TEXT_DEFAULT })
                .font_weight(FontWeight::MEDIUM)
                .text_color(if prominent {
                    theme.text
                } else {
                    theme.text_muted
                })
                .border_b_1()
                .border_color(theme.text_placeholder.opacity(0.5))
                .cursor_pointer()
                .hover(move |style| style.text_color(hover).border_color(hover))
                .tooltip(tooltip("Choose a project"))
                .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                    cx.emit(ThreadViewEvent::ChooseProject(event.position()));
                }))
                .child(label)
        };
        let heading = || {
            div()
                .flex()
                .min_w_0()
                .max_w_full()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(size)
                .text_color(theme.text)
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .when_some(project, |stack, name| {
                stack
                    .child(
                        heading()
                            .when(compact, |row| row.flex_col())
                            .child(if compact {
                                "What should we build?"
                            } else {
                                "What should we build in"
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .max_w_full()
                                    .child(project_link(name, !compact))
                                    .when(!compact, |name| name.child("?")),
                            ),
                    )
                    .child(
                        div()
                            .id("draft-without-project")
                            .h(px(24.))
                            .text_size(theme::TEXT_DEFAULT)
                            .cursor_pointer()
                            .text_color(theme.text_muted)
                            .hover(move |style| style.text_color(hover).underline())
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(ThreadViewEvent::StartChat)
                            }))
                            .child("or start without a project"),
                    )
            })
            .when(thread.state.chat, |stack| {
                stack
                    .child(heading().child("What should we work on?"))
                    .child(project_link("No project".to_string(), false))
            })
    }
}

impl Render for ThreadView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let thread = self.thread.read(cx);
        let work_in_progress = thread.is_running()
            || thread
                .transcript
                .delegated_agents()
                .into_iter()
                .any(|child| child.status == micro_types::ChildAgentStatus::Running);
        if work_in_progress && self.working_clock.is_none() {
            let window_handle = window.window_handle();
            self.working_clock = Some(cx.spawn(async move |view, cx| loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let active = cx.update(|cx| cx.active_window() == Some(window_handle));
                if !active {
                    continue;
                }
                let keep_running = view.update(cx, |view, cx| {
                    let thread = view.thread.read(cx);
                    let running = thread.is_running()
                        || thread
                            .transcript
                            .delegated_agents()
                            .into_iter()
                            .any(|child| child.status == micro_types::ChildAgentStatus::Running);
                    if running {
                        cx.notify();
                    }
                    running
                });
                if !matches!(keep_running, Ok(true)) {
                    break;
                }
            }));
        } else if !work_in_progress {
            self.working_clock = None;
        }
        let delegated = self.thread.read(cx).state.delegated_by.is_some();
        let readonly = !self.thread.read(cx).child_accepts_input();
        let empty = self.rows.is_empty() && !delegated;
        let question = self.render_question(&theme, cx);
        let error_banner = self.render_error_banner(&theme, window, cx);
        let scroll_button = self.render_scroll_to_bottom(&theme, cx);
        let thread = self.thread.read(cx);
        let worktree = thread.state.worktree.as_ref();
        let context = !delegated && (empty || worktree.is_some()) && !thread.state.chat;
        let isolated = worktree.is_some();
        let branch = worktree
            .map(|worktree| worktree.branch.clone())
            .or_else(|| self.local_branch.clone());
        let drawings = &thread.drawings;
        let header = drawings.lines("set_header", false);
        let show_top_fade = error_banner.is_none() && header.is_empty();
        let leading_space = if show_top_fade {
            topbar_scroll_fade::FADE_HEIGHT
        } else if window.viewport_size().width < px(640.) {
            px(12.)
        } else {
            px(16.)
        };
        let above = drawings.lines("set_widget", false);
        let below = drawings.lines("set_widget", true);
        let footer = drawings.lines("set_footer", false);
        let status = drawings.lines("set_status", false);
        let note_color = theme.text;
        let line = |text: String| div().text_sm().text_color(note_color).child(text);
        let lane = self.lane;
        let chat_width = px(SettingsStore::get(cx).chat_width_px());
        let heading = empty.then(|| self.render_draft_heading(&theme, cx));
        let hero_offset = if window.viewport_size().height > px(544.) {
            80.
        } else {
            32.
        };
        div()
            .when(readonly, |view| {
                view.track_focus(&self.readonly_focus)
                    .key_context("ThreadTranscript")
            })
            .on_action(cx.listener(Self::open_thread_find))
            .when(!readonly, |view| {
                view.key_context("Chat ThreadTranscript")
                    .on_action(cx.listener(|this, _: &ToggleModelPicker, window, cx| {
                        this.toggle_menu(MenuAnchor::Model, window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ChoosePermissions, window, cx| {
                        if matches!(this.menu, Some(Menu::Models(_))) {
                            this.toggle_picker_permissions(window, cx);
                        } else {
                            this.toggle_menu(MenuAnchor::Access, window, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &ChooseEffort, window, cx| {
                        if !matches!(this.menu, Some(Menu::Models(_))) {
                            this.close_menu(window, cx);
                            this.open_models(window, cx);
                        }
                        this.focus_effort(window, cx);
                    }))
            })
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(theme.surface)
            .children(self.render_image_gallery(window, &theme, cx))
            .children(self.render_thread_find_bar(&theme, cx))
            .children(error_banner)
            .children(header.into_iter().map(|text| {
                lane.frame(chat_width)
                    .child(div().w_full().max_w(chat_width).child(line(text)))
            }))
            .when_some(heading, |view, heading| {
                view.child(
                    div()
                        .w_full()
                        .h(relative(0.5))
                        .flex()
                        .flex_col()
                        .justify_end()
                        .pb(px(hero_offset + 16.))
                        .child(
                            lane.frame(chat_width).child(
                                div()
                                    .w_full()
                                    .max_w(chat_width)
                                    .debug_selector(|| "chat-draft-heading".into())
                                    .child(heading),
                            ),
                        ),
                )
            })
            .when(!empty, |view| {
                view.child(
                    div()
                        .debug_selector(|| "transcript-viewport".into())
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            list(
                                self.list.clone(),
                                cx.processor(move |this, ix, _, cx| {
                                    this.render_row(ix, leading_space, cx)
                                }),
                            )
                            .size_full()
                            .pb(px(20.)),
                        )
                        .when(show_top_fade, |viewport| {
                            viewport.child(topbar_scroll_fade::topbar_scroll_fade(theme.surface))
                        })
                        .children(scroll_button),
                )
            })
            .child(
                lane.frame(chat_width)
                    .when(empty, |lane| lane.mt(px(-hero_offset)))
                    .child(
                        div()
                            .w_full()
                            .max_w(chat_width)
                            .debug_selector(|| "chat-composer-lane".into())
                            .pb(px(20.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .children(question)
                            .children(above.into_iter().map(line))
                            .when(delegated, |stack| {
                                stack.child(self.render_child_composer(&theme, cx))
                            })
                            .when(!readonly, |stack| {
                                stack.child(self.render_composer(&theme, window, cx))
                            })
                            .when(context, |stack| {
                                stack.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .px(px(8.))
                                        .text_size(theme::TEXT_SMALL)
                                        .text_color(theme.text_muted)
                                        .child(icon(
                                            if isolated { "git-fork" } else { "terminal" },
                                            theme::ICON_SMALL,
                                            theme.text_muted,
                                        ))
                                        .child(if isolated { "Worktree" } else { "Local" })
                                        .when_some(branch, |row, branch| {
                                            row.child(
                                                div()
                                                    .mx(px(3.))
                                                    .w(px(1.))
                                                    .h(px(12.))
                                                    .bg(theme.hairline()),
                                            )
                                            .child(icon(
                                                "git-branch",
                                                theme::ICON_XSMALL,
                                                theme.text_muted,
                                            ))
                                            .child(div().min_w_0().truncate().child(branch))
                                        }),
                                )
                            })
                            .children(below.into_iter().map(line))
                            .children(status.into_iter().map(line))
                            .children(footer.into_iter().map(line)),
                    ),
            )
    }
}
