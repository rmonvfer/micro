use super::*;
use crate::components::{IconButton, TruncateText};
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use DynamicSpacing::{Base00, Base02, Base04, Base06, Base08, Base12, Base16};

pub(super) const ASSISTANT_CONTENT_INSET: DynamicSpacing = DynamicSpacing::Base20;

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
            Some(Row::AssistantImages(entry)) => {
                let images = self.thread.read(cx).transcript.entries[entry]
                    .assistant_blocks()
                    .iter()
                    .filter_map(|block| match block {
                        Block::Image(image) => Some(image.clone()),
                        _ => None,
                    })
                    .collect();
                self.render_output_images("assistant-image", entry, images, &theme, cx)
            }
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
            Some(Row::TurnDiff(checkpoint)) => self.render_turn_diff(&checkpoint, &theme, cx),
            Some(Row::Working) => {
                let thread = self.thread.read(cx);
                let (status, _) = thread.activity();
                let label = thread
                    .elapsed_work()
                    .filter(|elapsed| elapsed.as_secs() > 0)
                    .map_or_else(
                        || status.into(),
                        |elapsed| format!("{status} · {}", work_duration(elapsed.as_secs())),
                    );
                let marker = if thread.needs_answer() {
                    icon("circle-help", IconSize::Small.rems(), theme.text_muted).into_any_element()
                } else {
                    spinner(
                        "turn-working-spinner",
                        IconSize::Small.px(&theme),
                        theme.text_accent,
                    )
                };
                TurnFold::frame(&theme)
                    .child(marker)
                    .child(TurnFold::label("turn-working".into(), label, None, &theme))
                    .into_any_element()
            }
            None => return div().into_any_element(),
        };
        let settings = SettingsStore::get(cx);
        let entries = &self.thread.read(cx).transcript.entries;
        let next = self.rows.get(ix + 1);
        let next_is_user = next.is_some_and(
            |row| matches!(row, Row::Entry(index) if matches!(entries[*index], Entry::User { .. })),
        );
        let next_starts_with_text = next.is_some_and(|row| match row {
            Row::Entry(index) => matches!(
                entries[*index].assistant_blocks().first(),
                Some(Block::Text(_))
            ),
            Row::AnswerText(index) => matches!(
                entries[*index]
                    .assistant_blocks()
                    .into_iter()
                    .find(|block| !matches!(block, Block::Thinking(_))),
                Some(Block::Text(_))
            ),
            _ => false,
        });
        let row = &self.rows[ix];
        let ends_with_work = work_log_edge(row, entries, WorkLogEdge::End);
        let spacing = match row {
            _ if ends_with_work
                && next.is_some_and(|next| work_log_edge(next, entries, WorkLogEdge::Start)) =>
            {
                Base00
            }
            _ if ends_with_work && next_starts_with_text => Base04,
            Row::Work { .. } | Row::Stopped { .. } | Row::Working => Base06,
            Row::FollowUps | Row::TurnDiff(_) | Row::AssistantImages(_) => Base08,
            Row::Tools(_) | Row::Subagents(_) => Base08,
            Row::AnswerText(_) if next_is_user => Base02,
            Row::AnswerText(_) => Base12,
            Row::Entry(index) => match &entries[*index] {
                Entry::User { .. }
                    if matches!(entries.get(index + 1), Some(Entry::User { .. })) =>
                {
                    Base04
                }
                Entry::User { .. } => Base12,
                Entry::Assistant { .. } if next_is_user => Base02,
                Entry::Assistant { .. }
                    if matches!(
                        entries.get(index + 1),
                        Some(Entry::Worked { .. } | Entry::User { .. }) | None
                    ) =>
                {
                    Base16
                }
                _ => Base08,
            },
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
                    .min_w_0()
                    .max_w(px(settings.chat_width_px()))
                    .pb(spacing.rems(cx))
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
                Some(
                    Entry::Worked { .. }
                        | Entry::Interrupted { .. }
                        | Entry::User { .. }
                        | Entry::ModelChanged { .. }
                        | Entry::SelectionChanged { .. }
                )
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
                        Block::Thinking(_) | Block::Image(_) => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let images: Rc<Vec<_>> = Rc::new(
                    blocks
                        .iter()
                        .filter_map(|block| match block {
                            Block::Image(image) => Some(image.clone()),
                            _ => None,
                        })
                        .collect(),
                );
                let mut image_index = 0;
                let mut previous = None;
                let rendered: Vec<AnyElement> = blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, block)| !text_only || !matches!(block, Block::Thinking(_)))
                    .map(|(index, block)| {
                        let spacing = match (previous.replace(block), block) {
                            (None, Block::Text(_)) => theme.spacing(Base04),
                            (None, _) | (Some(Block::Thinking(_)), Block::Thinking(_)) => {
                                theme.spacing(Base00)
                            }
                            (Some(Block::Thinking(_)), Block::Text(_)) => {
                                theme.spacing(Base04) * 2.
                            }
                            _ => theme.spacing(Base12),
                        };
                        let content = match block {
                            Block::Text(text) => {
                                let key = (ix, index);
                                let markdown = self.markdown_for(key, text);
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .px(theme.spacing(ASSISTANT_CONTENT_INSET))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .debug_selector(move || {
                                                format!("assistant-message-text-{ix}-{index}")
                                            })
                                            .child(self.render_found_markdown(
                                                key,
                                                None,
                                                &markdown,
                                                ("markdown", ix * 1000 + index),
                                                theme,
                                                &style,
                                                cx,
                                            )),
                                    )
                                    .into_any_element()
                            }
                            Block::Thinking(text) => self.render_thinking(
                                (ix, index),
                                text,
                                live && index == last,
                                theme,
                                cx,
                            ),
                            Block::Image(_) => {
                                let tile = self.render_output_image(
                                    "assistant-image",
                                    ix,
                                    images.clone(),
                                    image_index,
                                    theme,
                                    cx,
                                );
                                image_index += 1;
                                div()
                                    .min_w_0()
                                    .px(theme.spacing(ASSISTANT_CONTENT_INSET))
                                    .child(tile)
                                    .into_any_element()
                            }
                        };
                        if spacing == theme.spacing(Base00) {
                            content
                        } else {
                            div().pt(spacing).child(content).into_any_element()
                        }
                    })
                    .collect();
                let group = SharedString::from(format!("assistant-{ix}"));
                let has_text = !text.is_empty();
                let actions =
                    (ends_turn && has_text).then(|| self.render_actions(ix, text, theme, cx));
                div()
                    .id(("assistant-message", ix))
                    .group(group.clone())
                    .relative()
                    .w_full()
                    .flex()
                    .min_w_0()
                    .flex_col()
                    .when(actions.is_some(), |column| {
                        column.pb(ButtonSize::Compact.rems() + theme.spacing(Base02))
                    })
                    .when(
                        actions.is_none()
                            && has_text
                            && (text_only || !matches!(blocks.last(), Some(Block::Thinking(_)))),
                        |column| column.pb(theme.spacing(Base06)),
                    )
                    .children(rendered)
                    .when_some(actions, |column, actions| {
                        column.child(
                            div()
                                .id("assistant-actions")
                                .absolute()
                                .left(theme.spacing(ASSISTANT_CONTENT_INSET))
                                .bottom_0()
                                .invisible()
                                .group_hover(group, |style| style.visible())
                                .child(actions),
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
            Entry::ModelChanged { .. } | Entry::SelectionChanged { .. } => {
                let entries = &self.thread.read(cx).transcript.entries;
                match selection_change(entries, ix) {
                    Some((before, after)) => work_log::selection_divider(ix, before, after, theme),
                    None => div().into_any_element(),
                }
            }
            Entry::Tool(call) => self.render_step(call, theme, cx),
            Entry::ToolImages(images) => {
                self.render_output_images("tool-image", ix, images.clone(), theme, cx)
            }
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
        let text_inset = theme.spacing(DynamicSpacing::Base12);
        let has_text = !text.is_empty();
        let actions = self.turn_message_actions(ix, theme, cx);
        let copy = has_text.then(|| self.copy_button(ix, text.to_owned(), theme, cx));
        let has_toolbar = actions.is_some() || copy.is_some();
        let has_content = has_toolbar || !images.is_empty() || !files.is_empty();
        let pictures = (!images.is_empty()).then(|| {
            let frame = div()
                .debug_selector(move || format!("user-image-preview-{ix}"))
                .w(px(240.))
                .max_w_full()
                .min_w_0()
                .h(px(144.))
                .flex()
                .gap(theme.spacing(DynamicSpacing::Base01))
                .rounded(theme::sizes::RADIUS_SM)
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
                        .text_size(LabelSize::Small.rems())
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
                    .gap(theme.spacing(DynamicSpacing::Base01))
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
        let border = theme.border;
        let card =
            div()
                .debug_selector(move || format!("user-message-card-{ix}"))
                .flex()
                .flex_col()
                .min_w_0()
                .max_w(relative(0.8))
                .gap(theme.spacing(DynamicSpacing::Base08))
                .px(text_inset)
                .py(theme.spacing(DynamicSpacing::Base06))
                .rounded(theme::sizes::RADIUS_MD)
                .border_1()
                .border_color(border)
                .bg(theme.editor_background)
                .children(pictures)
                .when(!files.is_empty(), |column| {
                    column.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .min_w_0()
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .children(files.iter().enumerate().map(|(index, file)| {
                                self.sent_file_chip(ix, index, file, theme, cx)
                            })),
                    )
                })
                .when(has_text, |column| {
                    column.child(
                        div()
                            .debug_selector(move || format!("user-message-text-{ix}"))
                            .min_w_0()
                            .text_size(theme::sizes::CHAT_TEXT_SIZE)
                            .line_height(relative(1.5))
                            .text_color(theme.message_foreground())
                            .child(self.render_found_user_text(ix, text, theme, cx)),
                    )
                });
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .items_end()
            .when(self.thread.read(cx).is_read_steer(timestamp), |message| {
                message.child(follow_ups::steer_marker(timestamp, false, theme))
            })
            .when(has_content, |message| {
                message.child(
                    div()
                        .id(("user-message", ix))
                        .group(group.clone())
                        .w_full()
                        .min_w_0()
                        .relative()
                        .flex()
                        .justify_end()
                        .items_start()
                        .pt(if has_toolbar {
                            (ButtonSize::Compact.rems() * 0.5).to_pixels(theme.ui_rem_size) + px(1.)
                        } else {
                            theme
                                .spacing(DynamicSpacing::Base04)
                                .to_pixels(theme.ui_rem_size)
                        })
                        .child(card)
                        .when(has_toolbar, |row| {
                            row.child(
                                div()
                                    .id(("user-message-toolbar", ix))
                                    .debug_selector(move || format!("user-message-toolbar-{ix}"))
                                    .absolute()
                                    .top(-theme.spacing(DynamicSpacing::Base06))
                                    .right(text_inset)
                                    .flex()
                                    .items_center()
                                    .gap(theme.spacing(DynamicSpacing::Base02))
                                    .rounded(theme::sizes::RADIUS_SM)
                                    .border_1()
                                    .border_color(theme.border_variant)
                                    .bg(theme.editor_background)
                                    .invisible()
                                    .group_hover(group, |style| style.visible())
                                    .children(actions)
                                    .children(copy),
                            )
                        }),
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
        let can_branch =
            !self.forking_turn && !thread.needs_answer() && thread.state.delegated_by.is_none();
        let can_rewind = thread.state.draft.is_empty()
            && !thread.needs_answer()
            && !self.file_batch_pending()
            && self.images.is_empty();
        if checkpoint.is_none() && !can_branch && !can_rewind {
            return None;
        }
        let edits_files = checkpoint.is_some();
        let latest = thread
            .turn_history
            .latest_checkpoint
            .as_ref()
            .is_some_and(|last| last.entry == entry);
        Some(div().flex().justify_end().gap(theme.spacing(DynamicSpacing::Base04))
            .when_some(checkpoint, |row, checkpoint| {
                row.child(IconButton::new(("turn-changes", ix), "file-diff")
                    .size(ButtonSize::Compact)
                    .icon_size(IconSize::XSmall)
                    .render(theme)
                    .tooltip(tooltip(if latest { "Changes from latest turn" } else { "Changes from this turn" }))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(ThreadViewEvent::OpenTurnDiff(checkpoint.clone()));
                    })))
            })
            .when(can_branch, |row| {
                row.child(IconButton::new(("edit-from-here", ix), "pencil")
                    .size(ButtonSize::Compact)
                    .icon_size(IconSize::XSmall)
                    .render(theme)
                    .aria_label("Edit in a branch")
                    .tooltip(tooltip("Edit in a branch"))
                    .on_click(cx.listener({
                        let entry = entry.clone();
                        move |_, _: &ClickEvent, _, cx| {
                            cx.emit(ThreadViewEvent::ForkTurn { entry: entry.clone(), regenerate: false });
                        }
                    })))
            })
            .when(can_rewind, |row| {
                row.child(IconButton::new(("rewind-from-here", ix), "history")
                    .size(ButtonSize::Compact)
                    .icon_size(IconSize::XSmall)
                    .render(theme)
                    .aria_label("Rewind conversation")
                    .tooltip(tooltip("Rewind conversation"))
                    .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                        let entry = entry.clone();
                        let answer = window.prompt(
                            gpui::PromptLevel::Warning,
                            "Rewind conversation?",
                            Some(if edits_files {
                                "Rewind the conversation and reverse the file changes recorded from this turn onward."
                            } else {
                                "Rewind the conversation and put this message back in the composer. The working tree will be kept as it is."
                            }),
                            &["Rewind", "Cancel"],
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
        IconButton::new(("copy-message", ix), if copied { "check" } else { "copy" })
            .size(ButtonSize::Compact)
            .icon_size(IconSize::XSmall)
            .render(theme)
            .debug_selector(move || format!("copy-message-{ix}"))
            .aria_label(if copied { "Copied" } else { "Copy message" })
            .tooltip(tooltip(if copied { "Copied" } else { "Copy message" }))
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
        let thread = self.thread.read(cx);
        let regenerate = if !thread.is_running()
            && !thread.needs_answer()
            && !self.forking_turn
            && thread.state.delegated_by.is_none()
        {
            let prompts = thread.transcript.entries[..ix]
                .iter()
                .filter(|entry| matches!(entry, Entry::User { .. }))
                .count();
            prompts
                .checked_sub(1)
                .and_then(|index| thread.turn_history.users.get(index))
                .cloned()
        } else {
            None
        };
        div()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base02))
            .child(self.copy_button(ix, text, theme, cx))
            .when_some(regenerate, |row, entry| {
                row.child(
                    IconButton::new(("regenerate-response", ix), "refresh-cw")
                        .size(ButtonSize::Compact)
                        .icon_size(IconSize::XSmall)
                        .render(theme)
                        .aria_label("Regenerate in a branch")
                        .tooltip(tooltip("Regenerate in a branch"))
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(ThreadViewEvent::ForkTurn {
                                entry: entry.clone(),
                                regenerate: true,
                            });
                        })),
                )
            })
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
        let pending = thread.questions.len();
        Some(
            div()
                .flex()
                .flex_col()
                .rounded(theme::sizes::RADIUS_LG)
                .border_1()
                .border_color(theme.hairline())
                .bg(theme.card_surface())
                .font_family(theme::UI_FONT_FAMILY)
                .overflow_hidden()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .px(theme.spacing(DynamicSpacing::Base16))
                .py(theme.spacing(DynamicSpacing::Base12))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .text_size(LabelSize::Default.rems())
                        .text_color(theme.text)
                        .child(div().flex_1().child(question.title.clone()))
                        .when(pending > 1, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .text_size(LabelSize::Small.rems())
                                    .text_color(theme.text_muted)
                                    .child(format!("1 of {pending}")),
                            )
                        }),
                )
                .children(question.detail.clone().map(|detail| {
                    div()
                        .text_size(LabelSize::Default.rems())
                        .text_color(theme.text_muted)
                        .child(detail)
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(theme.spacing(DynamicSpacing::Base06))
                        .pt(theme.spacing(DynamicSpacing::Base02))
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
                            let label = match option.as_str() {
                                "yes" => "Yes".to_string(),
                                "no" => "No".to_string(),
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
        viewport_height: Pixels,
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
        let previews = Rc::new(
            self.images
                .iter()
                .map(|image| image.preview.clone())
                .collect::<Vec<_>>(),
        );
        let chips = self.images.iter().enumerate().map(|(index, image)| {
            let previews = previews.clone();
            let id = image.id;
            let group = SharedString::from(format!("composer-image-{id}"));
            div()
                .group(group.clone())
                .relative()
                .flex_none()
                .child(
                    div()
                        .id(("composer-image-preview", id))
                        .relative()
                        .debug_selector(move || format!("composer-image-preview-{id}"))
                        .role(gpui::Role::Button)
                        .aria_label("Preview attached image")
                        .tab_index(0)
                        .cursor_pointer()
                        .tooltip(tooltip("Preview attached image"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_image_gallery(previews.as_ref().clone(), index, window, cx);
                        }))
                        .child(
                            thumbnail(
                                image.preview.clone(),
                                ATTACHMENT_SIZE,
                                theme::sizes::RADIUS_MD,
                                theme,
                            )
                            .when(image.attachment.is_none(), |preview| preview.opacity(0.5)),
                        )
                        .when(image.attachment.is_none(), |preview| {
                            preview.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(spinner(
                                        ("composer-image-loading", id),
                                        IconSize::Small.px(theme),
                                        theme.text_accent,
                                    )),
                            )
                        }),
                )
                .child(
                    div()
                        .id(("composer-image-remove", id))
                        .absolute()
                        .top(theme.spacing(DynamicSpacing::Base02))
                        .right(theme.spacing(DynamicSpacing::Base02))
                        .debug_selector(move || format!("composer-image-remove-{id}"))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(ButtonSize::Compact.rems())
                        .rounded(theme::sizes::RADIUS_SM)
                        .border_1()
                        .border_color(theme.control_border())
                        .bg(theme.control_fill())
                        .cursor_pointer()
                        .role(gpui::Role::Button)
                        .aria_label("Remove attached image")
                        .tab_index(0)
                        .opacity(0.75)
                        .group_hover(group, |style| style.opacity(1.))
                        .hover(move |style| style.bg(hover))
                        .active(move |style| style.bg(active))
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.remove_image(id, cx)
                            }),
                        )
                        .child(icon("x", IconSize::Indicator.px(theme), theme.text_muted)),
                )
                .into_any_element()
        });
        let previews = div()
            .debug_selector(|| "composer-attachment-previews".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .children(chips)
            .children(self.render_file_chips(theme, cx));
        Some(
            div()
                .debug_selector(|| "composer-attachments".into())
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base06))
                .py(theme.spacing(DynamicSpacing::Base06))
                .when(!self.images.is_empty() || files, |column| {
                    column.child(
                        div()
                            .id("composer-attachment-scroll")
                            .debug_selector(|| "composer-attachment-scroll".into())
                            .max_h((viewport_height * 0.26).clamp(px(52.), px(140.)))
                            .overflow_y_scroll()
                            .child(previews),
                    )
                })
                .children(
                    self.image_note
                        .clone()
                        .into_iter()
                        .chain(file_status)
                        .map(|note| {
                            div()
                                .text_size(LabelSize::Small.rems())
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
        window: &Window,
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
        let mention_preview = (palette.kind == PaletteKind::Mention)
            .then(|| self.render_mention_preview(theme, cx))
            .flatten();
        let width = self
            .lane
            .content_width(px(SettingsStore::get(cx).chat_width_px()));
        let width = if is_add { width.min(px(300.)) } else { width };
        let list = MenuList {
            id: "composer-palette",
            sections: palette.sections,
            selected: self.palette_selected.min(count.saturating_sub(1)),
            reveal,
            compact: width < px(360.),
            max_height: (window.viewport_size().height
                * if mention_preview.is_some() {
                    0.30
                } else {
                    0.42
                })
            .min(theme::sizes::PICKER_MAX_HEIGHT.to_pixels(window.rem_size())),
            on_click,
            on_hover,
        };
        let menu =
            composer_menus::popover(theme)
                .debug_selector(|| "composer-suggestions".into())
                .occlude()
                .w(width)
                .when(is_add, |panel| {
                    panel.on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        this.dismiss_menu(window, cx)
                    }))
                })
                .children(mention_preview)
                .child(list.render(&self.palette_scroll, theme))
                .when(count == 0, |panel| {
                    panel.child(
                        div()
                            .flex()
                            .items_center()
                            .h(theme::sizes::LIST_ROW_HEIGHT)
                            .px(theme.spacing(DynamicSpacing::Base16))
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child("No matches"),
                    )
                });
        composer_popup(
            menu,
            Anchor::BottomLeft,
            if is_add {
                DynamicSpacing::Base08.px(cx)
            } else {
                px(0.)
            },
        )
        .into_any_element()
    }

    fn transcript_scrollbar(&self, theme: &Theme) -> Option<AnyElement> {
        self.scrollbar_timeout.as_ref()?;
        let viewport = self.list.viewport_bounds().size.height;
        let range = self.list.max_offset_for_scrollbar().y;
        if range <= px(0.) || viewport <= px(0.) {
            return None;
        }
        let offset = -self.list.scroll_px_offset_for_scrollbar().y;
        let height = (viewport * (viewport / (viewport + range)))
            .max(theme::sizes::LIST_ROW_HEIGHT.to_pixels(theme.ui_rem_size))
            .min(viewport);
        let thumb = div()
            .debug_selector(|| "transcript-scrollbar".into())
            .absolute()
            .right_0()
            .top((viewport - height) * (offset / range).clamp(0., 1.))
            .w(topbar_scroll_fade::SCROLLBAR_WIDTH)
            .h(height)
            .rounded_full()
            .bg(theme.scrollbar_thumb);
        Some(if self.scrollbar_fading {
            thumb
                .with_animation(
                    "scrollbar-fade",
                    Animation::new(Duration::from_millis(400)),
                    |thumb, delta| thumb.opacity(1. - delta),
                )
                .into_any_element()
        } else {
            thumb.into_any_element()
        })
    }

    pub(super) fn render_scroll_to_bottom(
        &self,
        theme: &Theme,
        overlap: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.rows.is_empty() || self.list.is_following_tail() {
            return None;
        }
        let base = theme.menu_surface();
        let (_, hover, pressed, hairline) = crate::components::tonal_control_colors(theme);
        let count = self.new_messages;
        let label = match count {
            0 => "Jump to latest".to_owned(),
            1 => "1 new message".to_owned(),
            count => format!("{count} new messages"),
        };
        Some(
            div()
                .absolute()
                .bottom(overlap + DynamicSpacing::Base12.px(cx))
                .left_0()
                .right(self.lane.details_inset())
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("scroll-to-bottom")
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(ButtonSize::Medium.rems())
                        .min_w(ButtonSize::Medium.rems())
                        .px(theme.spacing(DynamicSpacing::Base06))
                        .gap(theme.spacing(DynamicSpacing::Base04))
                        .role(gpui::Role::Button)
                        .tab_index(0)
                        .aria_label(label.clone())
                        .debug_selector(|| "scroll-to-bottom".into())
                        .rounded(theme::sizes::RADIUS_MD)
                        .border_1()
                        .border_color(hairline)
                        .bg(base)
                        .shadow(crate::theme::Elevation::ElevatedSurface.shadow(theme))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .active(move |style| style.bg(pressed))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.list.set_follow_mode(FollowMode::Tail);
                            this.new_messages = 0;
                            cx.notify();
                        }))
                        .child(icon(
                            "arrow-down",
                            IconSize::Small.px(theme),
                            theme.text_muted,
                        ))
                        .when(count > 0, |button| {
                            button
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text)
                                .child(label)
                        }),
                )
                .into_any_element(),
        )
    }
}

impl ThreadView {
    fn render_empty_suggestions(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let thread = self.thread.read(cx);
        if self.embedded
            || !self.composer.read(cx).is_empty()
            || !self.images.is_empty()
            || !thread.state.draft.files.is_empty()
        {
            return None;
        }
        let suggestions = if thread.state.chat {
            vec![
                (
                    "Explain a concept",
                    "circle-help",
                    "Explain the following concept: ".to_owned(),
                ),
                (
                    "Plan a task",
                    "list-tree",
                    "Help me plan the following task: ".to_owned(),
                ),
            ]
        } else {
            let project = crate::store::project_name(&thread.project);
            vec![
                (
                    "Explore project",
                    "folder",
                    format!("Explain how {project} is organized and where I should start."),
                ),
                if self.in_repository {
                    ("Review changes", "file-diff", format!("Review the current changes in {project} and flag the highest-risk issues."))
                } else {
                    (
                        "Find entry points",
                        "list-tree",
                        format!("Identify the entry points and test commands for {project}."),
                    )
                },
            ]
        };
        Some(
            div()
                .id("empty-thread-suggestions")
                .debug_selector(|| "empty-thread-suggestions".into())
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(theme.spacing(DynamicSpacing::Base06))
                .children(suggestions.into_iter().enumerate().map(
                    |(index, (label, glyph, prompt))| {
                        crate::components::muted_button(
                            ("empty-suggestion", index),
                            Some(glyph),
                            label,
                            theme,
                        )
                        .debug_selector(move || format!("empty-suggestion-{index}"))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.composer.update(cx, |composer, cx| {
                                    composer.set_text(prompt.clone(), cx)
                                });
                                window.focus(&this.composer.focus_handle(cx), cx);
                            },
                        ))
                    },
                ))
                .into_any_element(),
        )
    }

    pub(super) fn render_draft_heading(&self, theme: &Theme, cx: &mut Context<Self>) -> gpui::Div {
        if self.embedded {
            return div()
                .text_size(LabelSize::Large.rems())
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme.text)
                .child("Ask a side question");
        }
        let thread = self.thread.read(cx);
        let project = (!thread.state.chat).then(|| crate::store::project_name(&thread.project));
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
        let label = project.as_deref().unwrap_or("Choose project");
        div()
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .when(!self.lane.compact, |row| {
                row.child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(LabelSize::Large.rems())
                        .text_color(theme.text)
                        .child("New thread"),
                )
            })
            .child(
                div()
                    .id("draft-project")
                    .group("draft-project")
                    .role(gpui::Role::Button)
                    .tab_index(0)
                    .aria_label(format!("Choose project, {label}"))
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .px(theme.spacing(DynamicSpacing::Base06))
                    .h(ButtonSize::Medium.rems())
                    .rounded(theme::sizes::RADIUS_SM)
                    .text_color(theme.text_muted)
                    .text_size(LabelSize::Default.rems())
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(active))
                    .tooltip(tooltip("Choose a project"))
                    .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                        cx.emit(ThreadViewEvent::ChooseProject(event.position()));
                    }))
                    .child(icon("folder", IconSize::Small.rems(), theme.text_muted))
                    .child(
                        crate::components::FadeText::new(label.to_owned(), theme.editor_background)
                            .group(
                                "draft-project",
                                theme.editor_background.blend(hover),
                                theme.editor_background.blend(active),
                            )
                            .render(),
                    )
                    .child(icon(
                        "chevron-down",
                        IconSize::XSmall.rems(),
                        theme.text_muted,
                    )),
            )
            .when(project.is_some(), |row| {
                row.child(div().flex_1().min_w_0()).child(
                    crate::components::muted_button(
                        "draft-without-project",
                        None,
                        if self.lane.compact {
                            "No project"
                        } else {
                            "Without project"
                        },
                        theme,
                    )
                    .tooltip(tooltip("Start without a project"))
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ThreadViewEvent::StartChat)),
                    ),
                )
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

        let thread = self.thread.read(cx);
        let worktree = thread.state.worktree.as_ref();
        let context = !delegated && (empty || worktree.is_some()) && !thread.state.chat;
        let isolated = worktree.is_some();
        let branch = worktree
            .map(|worktree| worktree.branch.clone())
            .or_else(|| self.local_branch.clone());
        let leading_space = topbar_scroll_fade::FADE_HEIGHT;
        let floating =
            !empty && !readonly && !delegated && question.is_none() && !thread.editing_history;
        let overlap = if floating {
            self.composer_overlap
        } else {
            px(0.)
        };
        let lane = self.lane;
        let chat_width = px(SettingsStore::get(cx).chat_width_px());
        let scroll_button = self.render_scroll_to_bottom(&theme, overlap, cx);
        let heading = empty.then(|| self.render_draft_heading(&theme, cx));
        let suggestions = (empty && !readonly)
            .then(|| self.render_empty_suggestions(&theme, cx))
            .flatten();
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
            .bg(theme.editor_background)
            .children(self.render_image_gallery(window, &theme, cx))
            .children(self.render_thread_find_bar(&theme, cx))
            .when_some(heading, |view, heading| {
                view.child(
                    div()
                        .w_full()
                        .h(relative(0.5))
                        .flex()
                        .flex_col()
                        .justify_end()
                        .pb(px(hero_offset) + DynamicSpacing::Base08.px(cx))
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
                        .mb(-overlap)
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
                            .pb(overlap + DynamicSpacing::Base16.px(cx)),
                        )
                        .child(topbar_scroll_fade::topbar_scroll_fade(
                            theme.editor_background,
                        ))
                        .when(overlap > px(0.), |viewport| {
                            viewport.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .right(topbar_scroll_fade::SCROLLBAR_WIDTH)
                                    .h(overlap)
                                    .bg(gpui::linear_gradient(
                                        180.,
                                        gpui::linear_color_stop(
                                            theme.editor_background.opacity(0.),
                                            0.,
                                        ),
                                        gpui::linear_color_stop(theme.editor_background, 0.92),
                                    )),
                            )
                        })
                        .children(self.transcript_scrollbar(&theme))
                        .children(scroll_button)
                        .children(self.render_timeline(&theme, overlap, window, cx))
                        .when(self.embedded, |viewport| {
                            viewport.child(
                                div()
                                    .absolute()
                                    .right(topbar_scroll_fade::SCROLLBAR_WIDTH)
                                    .top_0()
                                    .child(transcript_selector(
                                        self.thread.read(cx).transcript_visibility(cx),
                                        &theme,
                                        |mode| {
                                            cx.listener(move |view, _, _, cx| {
                                                view.set_transcript_mode(mode, cx)
                                            })
                                        },
                                    )),
                            )
                        }),
                )
            })
            .child(
                lane.frame(chat_width)
                    .flex_none()
                    .on_children_prepainted({
                        let view = cx.weak_entity();
                        let previous = self.composer_overlap;
                        move |children, _, cx| {
                            let height = children
                                .first()
                                .filter(|_| floating)
                                .map_or(px(0.), |bounds| bounds.size.height);
                            if height != previous {
                                let view = view.clone();
                                cx.defer(move |cx| {
                                    let _ = view.update(cx, |view, cx| {
                                        view.composer_overlap = height;
                                        cx.notify();
                                    });
                                });
                            }
                        }
                    })
                    .when(empty, |lane| lane.mt(px(-hero_offset)))
                    .child(
                        div()
                            .w_full()
                            .max_w(chat_width)
                            .debug_selector(|| "chat-composer-lane".into())
                            .pb(theme.spacing(if context {
                                DynamicSpacing::Base08
                            } else {
                                DynamicSpacing::Base16
                            }))
                            .flex()
                            .flex_col()
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .children(question)
                            .when(!readonly, |stack| {
                                stack.child(self.render_composer(&theme, window, cx))
                            })
                            .children(suggestions)
                            .when(context, |stack| {
                                stack.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(theme.spacing(DynamicSpacing::Base06))
                                        .px(theme.spacing(DynamicSpacing::Base08))
                                        .text_size(LabelSize::Small.rems())
                                        .text_color(theme.text_muted)
                                        .child(icon(
                                            if isolated { "git-fork" } else { "terminal" },
                                            IconSize::Small.px(&theme),
                                            theme.text_muted,
                                        ))
                                        .child(if isolated { "Worktree" } else { "Local" })
                                        .when_some(branch, |row, branch| {
                                            row.child(
                                                div()
                                                    .mx(theme.spacing(DynamicSpacing::Base03))
                                                    .w(px(1.))
                                                    .h(LabelSize::Small.rems())
                                                    .bg(theme.hairline()),
                                            )
                                            .child(icon(
                                                "git-branch",
                                                IconSize::XSmall.px(&theme),
                                                theme.text_muted,
                                            ))
                                            .child(div().truncate_text().child(branch))
                                        }),
                                )
                            }),
                    ),
            )
            .children(error_banner)
    }
}
