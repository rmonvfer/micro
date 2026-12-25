use super::*;
use crate::components::{muted_button, primary_button};
use crate::theme::{DynamicSpacing, IconSize, LabelSize};

#[derive(Clone)]
struct DraggedFollowUp {
    thread: gpui::EntityId,
    id: u64,
    label: SharedString,
}

pub(super) fn steer_marker(
    timestamp: i64,
    pending: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let (label, hint) = if pending {
        (
            "Steer · waiting to be read",
            "The agent reads steers between steps, after a running command finishes.",
        )
    } else {
        ("Steer", "Steered the active turn")
    };
    div()
        .id(("steer-intent", timestamp as u64))
        .debug_selector(move || {
            if pending {
                "pending-steer".into()
            } else {
                "read-steer".into()
            }
        })
        .mr(theme.spacing(DynamicSpacing::Base04))
        .flex()
        .items_center()
        .gap(theme.spacing(DynamicSpacing::Base04))
        .text_size(LabelSize::Small.rems())
        .text_color(theme.text_muted)
        .tooltip(tooltip(hint))
        .child(icon(
            "corner-up-right",
            IconSize::XSmall.px(theme),
            theme.text_muted,
        ))
        .child(label)
}

pub(super) struct FollowUpEdit {
    id: u64,
    editor: Entity<Composer>,
    invalid: bool,
    _subscription: Subscription,
}

impl ThreadView {
    fn begin_follow_up_edit(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self
            .thread
            .update(cx, |thread, _| thread.begin_follow_up_edit(id))
        else {
            return;
        };
        let editor = cx.new(|cx| {
            let mut editor = Composer::for_chat("Edit queued message", cx);
            editor.set_text(text, cx);
            editor
        });
        let subscription =
            cx.subscribe_in(&editor, window, |this, _, event, window, cx| match event {
                ComposerEvent::Submit => this.save_follow_up_edit(false, window, cx),
                ComposerEvent::AlternateSubmit => this.save_follow_up_edit(true, window, cx),
                ComposerEvent::Cancel => this.cancel_follow_up_edit(window, cx),
                ComposerEvent::Changed => {
                    if let Some(edit) = &mut this.follow_up_edit {
                        edit.invalid = false;
                    }
                    this.remeasure_follow_ups(cx);
                }
                _ => {}
            });
        window.focus(&editor.focus_handle(cx), cx);
        self.follow_up_edit = Some(FollowUpEdit {
            id,
            editor,
            invalid: false,
            _subscription: subscription,
        });
        self.remeasure_follow_ups(cx);
    }

    fn cancel_follow_up_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.follow_up_edit.take() {
            self.thread
                .update(cx, |thread, cx| thread.cancel_follow_up_edit(edit.id, cx));
            window.focus(&self.composer.focus_handle(cx), cx);
            self.remeasure_follow_ups(cx);
        }
    }

    fn save_follow_up_edit(&mut self, send_now: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.follow_up_edit else {
            return;
        };
        let id = edit.id;
        let text = edit.editor.read(cx).text().to_owned();
        if self.thread.update(cx, |thread, cx| {
            thread.save_follow_up_edit(id, text, send_now, cx)
        }) {
            self.follow_up_edit = None;
            window.focus(&self.composer.focus_handle(cx), cx);
        } else {
            edit.invalid = true;
        }
        self.remeasure_follow_ups(cx);
    }

    pub(super) fn follow_up_editor_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.follow_up_edit
            .as_ref()
            .map(|edit| edit.editor.focus_handle(cx))
    }

    fn remeasure_follow_ups(&self, cx: &mut Context<Self>) {
        if self.rows.last() == Some(&Row::FollowUps) {
            let index = self.rows.len() - 1;
            self.list
                .splice_focusable(index..index + 1, [self.follow_up_editor_focus(cx)]);
        }
        cx.notify();
    }

    pub(super) fn render_follow_ups(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let thread = self.thread.read(cx);
        let count = thread.waiting_follow_ups().len();
        let collapsible = count > 3;
        let shown = if collapsible && !self.follow_ups_expanded {
            2
        } else {
            count
        };
        let promote_label = if thread.is_running() && !thread.can_steer() {
            "Move to front"
        } else {
            "Send now"
        };
        div()
            .id("queued-follow-ups")
            .debug_selector(|| "queued-follow-ups".into())
            .aria_label("Pending messages")
            .flex()
            .flex_col()
            .items_end()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .children(thread.pending_steers().iter().map(|message| {
                let id = message.timestamp as u64;
                div()
                    .id(("pending-steer", id))
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .child(steer_marker(message.timestamp, true, theme))
                    .child(self.follow_up_bubble(id, &message.prompt, false, theme, cx))
            }))
            .when(count > 0, |panel| {
                panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base06))
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child(icon("list-plus", IconSize::Small.rems(), theme.text_muted))
                        .child(if thread.follow_ups_paused() {
                            format!("{count} queued · Paused")
                        } else {
                            format!("{count} queued")
                        }),
                )
            })
            .children(thread.waiting_follow_ups().take(shown).map(|entry| {
                self.render_follow_up(entry.id, &entry.prompt, promote_label, theme, cx)
            }))
            .when(collapsible && self.follow_up_edit.is_none(), |panel| {
                let label = if self.follow_ups_expanded {
                    "Show fewer".to_owned()
                } else {
                    format!("Show all {count} queued")
                };
                panel.child(
                    muted_button("toggle-queued-messages", Some("chevron-down"), label, theme)
                        .debug_selector(|| "toggle-queued-messages".into())
                        .aria_expanded(self.follow_ups_expanded)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.follow_ups_expanded = !this.follow_ups_expanded;
                            this.remeasure_follow_ups(cx);
                        })),
                )
            })
    }

    fn follow_up_bubble(
        &self,
        id: u64,
        prompt: &Prompt,
        queued: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let mut cache = self.caches.follow_up_images.borrow_mut();
        if cache.len() > 64 {
            cache.clear();
        }
        let pictures: Vec<_> = prompt
            .images
            .iter()
            .enumerate()
            .filter_map(|(index, image)| {
                let key = (id, index, image.data.len());
                if let Some(cached) = cache.get(&key) {
                    return Some(cached.clone());
                }
                let decoded = crate::transcript::decode_image(&image.data, &image.mime_type)?;
                cache.insert(key, decoded.clone());
                Some(decoded)
            })
            .collect();
        drop(cache);
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .max_w(relative(0.8))
            .gap(theme.spacing(DynamicSpacing::Base08))
            .px(theme.spacing(DynamicSpacing::Base12))
            .py(theme.spacing(DynamicSpacing::Base08))
            .rounded(theme::sizes::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .text_size(LabelSize::Large.rems())
            .line_height(relative(1.5))
            .when(queued, |bubble| {
                bubble
                    .border_dashed()
                    .bg(theme.card_surface())
                    .text_color(theme.text_muted)
            })
            .when(!queued, |bubble| {
                bubble
                    .bg(theme.user_bubble())
                    .text_color(theme.message_foreground())
            })
            .when(!pictures.is_empty() || !prompt.files.is_empty(), |row| {
                row.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(theme.spacing(DynamicSpacing::Base04))
                        .max_w_full()
                        .children(pictures.iter().enumerate().map(|(index, image)| {
                            let pictures = pictures.clone();
                            thumbnail(image.clone(), 32., theme::sizes::RADIUS_MD, theme)
                                .id(("queued-image", index))
                                .role(gpui::Role::Button)
                                .aria_label("Preview image")
                                .tab_index(0)
                                .cursor_pointer()
                                .debug_selector(move || format!("queued-image-{id}-{index}"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.open_image_gallery(pictures.clone(), index, window, cx);
                                }))
                        }))
                        .children(
                            prompt
                                .files
                                .iter()
                                .map(|file| file_attachments::file_chip(file, theme)),
                        ),
                )
            })
            .when(!prompt.text.trim().is_empty(), |bubble| {
                bubble.child(prompt.text.trim().to_owned())
            })
    }

    fn render_follow_up(
        &self,
        id: u64,
        prompt: &Prompt,
        promote_label: &'static str,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let thread_id = self.thread.entity_id();
        let drop_fill = theme.ghost_hover;
        let row = div()
            .id(("queued-follow-up", id))
            .debug_selector(move || format!("queued-follow-up-{id}"))
            .flex()
            .flex_col()
            .items_end()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .rounded(theme::sizes::RADIUS_MD)
            .w_full()
            .when(self.follow_up_edit.is_none(), |row| {
                row.drag_over::<DraggedFollowUp>(move |style, drag, _, _| {
                    if drag.thread == thread_id && drag.id != id {
                        style.bg(drop_fill)
                    } else {
                        style
                    }
                })
                .on_drop(cx.listener(
                    move |view, drag: &DraggedFollowUp, _, cx| {
                        if drag.thread == view.thread.entity_id() {
                            view.thread
                                .update(cx, |thread, cx| thread.reorder_follow_up(drag.id, id, cx));
                        }
                    },
                ))
            });
        if let Some(edit) = self.follow_up_edit.as_ref().filter(|edit| edit.id == id) {
            return row.w(relative(0.8)).child(
                div()
                    .w_full()
                    .rounded(theme::sizes::RADIUS_LG)
                    .border_1()
                    .border_color(theme.hairline())
                    .bg(theme.user_bubble())
                    .p(theme.spacing(DynamicSpacing::Base08))
                    .child(edit.editor.clone())
                    .when(edit.invalid, |editor| {
                        editor.child(
                            div()
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text_muted)
                                .child("Enter a message."),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .child(
                                muted_button("cancel-queued-edit", None, "Cancel", theme).on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.cancel_follow_up_edit(window, cx);
                                    }),
                                ),
                            )
                            .child(
                                primary_button("save-queued-edit", "Save", theme)
                                    .debug_selector(|| "save-queued-edit".into())
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.save_follow_up_edit(false, window, cx);
                                    })),
                            ),
                    ),
            );
        }
        row.child(self.follow_up_bubble(id, prompt, true, theme, cx))
            .when(self.follow_up_edit.is_none(), |row| {
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base04))
                        .child({
                            let preview =
                                prompt.text.split_whitespace().collect::<Vec<_>>().join(" ");
                            let dragged = DraggedFollowUp {
                                thread: thread_id,
                                id,
                                label: if preview.is_empty() {
                                    "Queued attachment".into()
                                } else {
                                    preview.into()
                                },
                            };
                            icon_button(("reorder-queued", id), "chevrons-up-down", theme)
                                .debug_selector(move || format!("reorder-queued-{id}"))
                                .aria_label("Reorder queued message")
                                .tooltip(tooltip("Drag to reorder · Alt + Up or Down"))
                                .cursor_grab()
                                .on_drag(dragged, |drag, _, _, cx| {
                                    cx.new(|_| crate::components::DragPreview {
                                        icon: RowIcon::Glyph("chevrons-up-down"),
                                        label: drag.label.clone(),
                                    })
                                })
                                .on_key_down(cx.listener(
                                    move |this, event: &gpui::KeyDownEvent, _, cx| {
                                        let key = &event.keystroke;
                                        if !key.modifiers.alt {
                                            return;
                                        }
                                        let down = match key.key.as_str() {
                                            "up" => false,
                                            "down" => true,
                                            _ => return,
                                        };
                                        this.thread.update(cx, |thread, cx| {
                                            let entries: Vec<_> = thread
                                                .waiting_follow_ups()
                                                .map(|entry| entry.id)
                                                .collect();
                                            let Some(index) =
                                                entries.iter().position(|entry| *entry == id)
                                            else {
                                                return;
                                            };
                                            let index = if down {
                                                index.checked_add(1)
                                            } else {
                                                index.checked_sub(1)
                                            };
                                            if let Some(index) = index
                                                && let Some(target) = entries.get(index).copied()
                                            {
                                                thread.reorder_follow_up(id, target, cx);
                                            }
                                        });
                                        cx.stop_propagation();
                                    },
                                ))
                        })
                        .child(
                            muted_button("promote", Some("arrow-up"), promote_label, theme)
                                .debug_selector(move || format!("promote-queued-{id}"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.thread
                                        .update(cx, |thread, cx| thread.promote_follow_up(id, cx));
                                })),
                        )
                        .child(
                            icon_button("edit", "pencil", theme)
                                .aria_label("Edit queued message")
                                .tooltip(tooltip("Edit queued message"))
                                .debug_selector(move || format!("edit-queued-{id}"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.begin_follow_up_edit(id, window, cx);
                                })),
                        )
                        .child(
                            icon_button("remove", "x", theme)
                                .aria_label("Remove queued message")
                                .tooltip(tooltip("Remove queued message"))
                                .debug_selector(move || format!("remove-queued-{id}"))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.thread
                                        .update(cx, |thread, cx| thread.remove_follow_up(id, cx));
                                })),
                        ),
                )
            })
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{
        engine::{Command, EngineEvent},
        store::ThreadState,
    };
    use micro_types::AgentEvent;

    #[test]
    fn steers_appear_immediately_and_acknowledge_identical_messages_once_each() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let mut commands = None;
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Follow-ups", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            commands = Some(thread.update(cx, Thread::test_start_follow_up_turn));
            let view = ThreadView::new(thread, window, cx);
            window.focus(&view.composer.focus_handle(cx), cx);
            view
        });
        let mut commands = commands.unwrap();

        cx.simulate_input("Review the logs too.");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let pending = cx.debug_bounds("pending-steer").unwrap();
        let composer = cx.debug_bounds("chat-composer-lane").unwrap();
        assert!(pending.bottom() <= composer.top());
        assert_eq!(
            view.read_with(cx, |view, cx| view.composer.read(cx).text().to_owned()),
            ""
        );
        let Command::Steer {
            message: first,
            turn: 1,
        } = commands.try_recv().unwrap()
        else {
            panic!("expected first steer")
        };

        cx.simulate_input("Review the logs too.");
        cx.simulate_keystrokes("enter");
        let Command::Steer {
            message: second,
            turn: 1,
        } = commands.try_recv().unwrap()
        else {
            panic!("expected second steer")
        };
        assert_ne!(first.timestamp, second.timestamp);

        view.update(cx, |view, cx| {
            view.thread.update(cx, |thread, cx| {
                thread.test_follow_up_event(
                    EngineEvent::Agent(AgentEvent::MessageStart {
                        message: first.into_message(),
                    }),
                    cx,
                );
                assert_eq!(thread.pending_steers().len(), 1);
                assert_eq!(thread.pending_steers()[0].timestamp, second.timestamp);
                assert_eq!(
                    thread
                        .transcript
                        .entries
                        .iter()
                        .filter(|entry| matches!(entry, Entry::User { .. }))
                        .count(),
                    1
                );
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("pending-steer").is_some());
        assert!(cx.debug_bounds("read-steer").is_some());

        view.update(cx, |view, cx| {
            view.thread.update(cx, |thread, cx| {
                thread.test_follow_up_event(
                    EngineEvent::TurnFinished {
                        interrupted: true,
                        seconds: 1,
                        pending: vec![second],
                    },
                    cx,
                );
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("pending-steer").is_none());
        assert!(cx.debug_bounds("queued-follow-up-0").is_some());
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn queued_timeline_previews_can_be_opened_edited_removed_and_sent() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let mut commands = None;
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Follow-ups", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let handle = thread.update(cx, |thread, cx| {
                let handle = thread.test_start_follow_up_turn(cx);
                let mut prompt = Prompt::text("Caption");
                prompt.images.push(Attachment {
                    data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+2gAAAABJRU5ErkJggg==".into(),
                    mime_type: "image/png".into(),
                });
                thread.send_prompt(prompt, cx);
                thread.send_prompt(Prompt::text("Remove this"), cx);
                thread.send_prompt(Prompt::text("Third"), cx);
                thread.send_prompt(Prompt::text("Fourth"), cx);
                handle
            });
            commands = Some(handle);
            ThreadView::new(thread, window, cx)
        });
        let mut commands = commands.unwrap();

        cx.run_until_parked();
        let queue = cx.debug_bounds("queued-follow-ups").unwrap();
        let timeline = cx.debug_bounds("transcript-viewport").unwrap();
        let composer = cx.debug_bounds("chat-composer-lane").unwrap();
        assert!(queue.origin.y >= timeline.origin.y && queue.origin.y < composer.origin.y);
        assert!(cx.debug_bounds("queued-follow-up-2").is_none());
        let reveal = cx.debug_bounds("toggle-queued-messages").unwrap();
        cx.simulate_click(reveal.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("queued-follow-up-2").is_some());
        let reveal = cx.debug_bounds("toggle-queued-messages").unwrap();
        cx.simulate_click(reveal.center(), gpui::Modifiers::default());

        for (source, target, expected) in [(1, 0, [1, 0, 2, 3]), (0, 1, [0, 1, 2, 3])] {
            let from = match source {
                0 => "reorder-queued-0",
                _ => "reorder-queued-1",
            };
            let to = match target {
                0 => "queued-follow-up-0",
                _ => "queued-follow-up-1",
            };
            let from = cx.debug_bounds(from).unwrap().center();
            let to = cx.debug_bounds(to).unwrap().center();
            cx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::default());
            cx.simulate_mouse_move(
                from + point(px(8.), px(0.)),
                Some(MouseButton::Left),
                gpui::Modifiers::default(),
            );
            cx.simulate_mouse_move(to, Some(MouseButton::Left), gpui::Modifiers::default());
            cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::default());
            cx.run_until_parked();
            let actual = view.read_with(cx, |view, cx| {
                view.thread
                    .read(cx)
                    .waiting_follow_ups()
                    .map(|entry| entry.id)
                    .collect::<Vec<_>>()
            });
            assert_eq!(actual, expected);
        }

        let thumbnail = cx.debug_bounds("queued-image-0-0").unwrap();
        cx.simulate_click(thumbnail.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("image-gallery").is_some());
        cx.simulate_keystrokes("escape");

        let edit = cx.debug_bounds("edit-queued-0").unwrap();
        cx.simulate_click(edit.center(), gpui::Modifiers::default());
        cx.simulate_input(" edited");
        let save = cx.debug_bounds("save-queued-edit").unwrap();
        cx.simulate_click(save.center(), gpui::Modifiers::default());
        assert_eq!(
            view.read_with(cx, |view, cx| view
                .thread
                .read(cx)
                .waiting_follow_ups()
                .next()
                .unwrap()
                .prompt
                .text
                .clone()),
            "Caption edited",
        );
        assert!(cx.debug_bounds("queued-image-0-0").is_some());

        let remove = cx.debug_bounds("remove-queued-1").unwrap();
        cx.simulate_click(remove.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("queued-follow-up-1").is_none());
        let promote = cx.debug_bounds("promote-queued-0").unwrap();
        cx.simulate_click(promote.center(), gpui::Modifiers::default());
        assert!(
            matches!(commands.try_recv().unwrap(), Command::Steer { message, turn: 1 }
            if message.prompt.text == "Caption edited" && message.prompt.images.len() == 1)
        );
        assert!(commands.try_recv().is_err());
        assert!(cx.debug_bounds("queued-follow-up-0").is_none());
        assert!(cx.debug_bounds("pending-steer").is_some());
    }
}
