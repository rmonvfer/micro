use super::*;
use crate::components::muted_button;
use crate::theme::{DynamicSpacing, IconSize, LabelSize};
use crate::transcript::{decode_image, readable_error};

impl ThreadView {
    fn composer_available(&self, cx: &App) -> bool {
        self.composer.read(cx).text().is_empty()
            && self.images.is_empty()
            && self.thread.read(cx).state.draft.files.is_empty()
            && !self.file_batch_pending()
    }

    pub(super) fn restore_unsent(&mut self, cx: &mut Context<Self>) {
        if !self.composer_available(cx) {
            return;
        }
        let Some(prompt) = self
            .thread
            .update(cx, |thread, _| thread.unsent.pop_front())
        else {
            return;
        };
        self.composer
            .update(cx, |composer, cx| composer.set_text(prompt.text, cx));
        self.image_note = None;
        if !prompt.files.is_empty() {
            self.thread.update(cx, |thread, cx| {
                thread.state.draft.files = prompt.files;
                cx.emit(ThreadEvent::StateChanged);
            });
        }
        for attachment in prompt.images {
            if let Some(preview) = decode_image(&attachment.data, &attachment.mime_type) {
                let id = self.next_image_id;
                self.next_image_id += 1;
                let stored = self.save_draft_image(&preview.bytes, &attachment.mime_type, cx);
                self.images.push(PendingImage {
                    id,
                    stored,
                    preview,
                    attachment: Some(attachment),
                });
            }
        }
        cx.notify();
    }

    pub(super) fn handle_unsent(&mut self, cx: &mut Context<Self>) {
        self.restore_unsent(cx);
        let thread = self.thread.read(cx);
        if let Some(prompt) = thread.unsent.back() {
            let description = thread
                .failure
                .as_ref()
                .map(|error| error.raw.clone())
                .unwrap_or_else(|| "The agent did not accept the message.".into());
            crate::toast::unsent_message(description, prompt.text.clone(), cx);
        }
    }

    pub(super) fn render_error_banner(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thread = self.thread.read(cx);
        let failure = thread.failure.as_ref().filter(|failure| !failure.dismissed);
        let recover = !thread.unsent.is_empty() && self.composer_available(cx);
        if failure.is_none() && !recover {
            return None;
        }

        let raw = failure
            .map(|error| error.raw.as_str())
            .unwrap_or("Message not sent");
        let summary = readable_error(raw);
        let expandable = summary != raw || raw.contains('\n') || raw.chars().count() > 180;
        let error_id = failure.map(|error| error.id);
        let expanded = expandable && error_id.is_some() && self.expanded_error == error_id;
        let message = if expanded { raw.to_owned() } else { summary };
        let maximum = px(SettingsStore::get(cx).chat_width_px()).min(px(496.));
        let available = self.lane.content_width(maximum);
        let details = div()
            .id("thread-error-message")
            .debug_selector(|| "thread-error-message".into())
            .w_full()
            .min_w_0()
            .max_h((window.viewport_size().height * 0.3).max(px(64.)))
            .when(expanded, |text| text.overflow_y_scroll())
            .when(!expanded, |text| text.line_clamp(3))
            .child(message);
        let description = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .text_size(LabelSize::Small.rems())
            .line_height(crate::components::UI_LABEL_LINE_HEIGHT)
            .text_color(theme.text)
            .child(details)
            .when(recover, |description| {
                description.child(
                    muted_button("restore-unsent", None, "Restore message", theme)
                        .debug_selector(|| "restore-unsent".into())
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.restore_unsent(cx);
                            window.focus(&view.composer.focus_handle(cx), cx);
                        })),
                )
            });
        let alert = theme::elevated(theme::Elevation::ModalSurface, theme)
            .id("thread-error-banner")
            .role(gpui::Role::Alert)
            .debug_selector(|| "thread-error-banner".into())
            .min_w_0()
            .max_w(available)
            .when(expandable, |alert| alert.w(available))
            .occlude()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .pl(theme.spacing(DynamicSpacing::Base12))
            .pr(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base06))
            .child(icon(
                "circle-alert",
                IconSize::Small.px(theme),
                theme.error(),
            ))
            .child(description)
            .when(expandable, |alert| {
                alert.child(
                    icon_button(
                        "thread-error-toggle",
                        if expanded {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        theme,
                    )
                    .debug_selector(|| "thread-error-toggle".into())
                    .aria_label(if expanded {
                        "Hide error details"
                    } else {
                        "Show error details"
                    })
                    .aria_expanded(expanded)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.expanded_error = if expanded { None } else { error_id };
                        cx.notify();
                    })),
                )
            })
            .when(failure.is_some(), |alert| {
                alert.child(
                    icon_button("dismiss-thread-error", "x", theme)
                        .debug_selector(|| "dismiss-thread-error".into())
                        .aria_label("Dismiss error")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.expanded_error = None;
                            view.thread
                                .update(cx, |thread, cx| thread.dismiss_failure(cx));
                        })),
                )
            });
        Some(
            self.lane
                .frame(maximum)
                .absolute()
                .left_0()
                .top(theme.spacing(DynamicSpacing::Base08))
                .child(alert)
                .into_any_element(),
        )
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::store::ThreadState;

    #[test]
    fn long_error_details_use_the_available_chat_width() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Draft", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.show_error(
                    format!(
                        "Could not open /sessions/{}.jsonl\nA session with id 123 already exists.",
                        "1234567890".repeat(18),
                    ),
                    cx,
                );
            });
            view
        });
        for width in [580., 340.] {
            cx.simulate_resize(gpui::size(px(width), px(760.)));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx));
            });
            cx.run_until_parked();
            let composer = cx.debug_bounds("chat-composer-lane").unwrap();
            let banner = cx.debug_bounds("thread-error-banner").unwrap();
            let toggle = cx.debug_bounds("thread-error-toggle").unwrap();
            cx.simulate_click(toggle.center(), gpui::Modifiers::default());
            cx.run_until_parked();
            let expanded = cx.debug_bounds("thread-error-banner").unwrap();
            let details = cx.debug_bounds("thread-error-message").unwrap();
            let dismiss = cx.debug_bounds("dismiss-thread-error").unwrap();
            assert_eq!(expanded.size.width, banner.size.width);
            assert_eq!(cx.debug_bounds("chat-composer-lane").unwrap(), composer);
            assert!(expanded.size.width >= px(width - 96.));
            assert!(details.size.width > px(190.));
            assert!(details.right() < dismiss.left());
            assert!(dismiss.right() < expanded.right());
            let toggle = cx.debug_bounds("thread-error-toggle").unwrap();
            cx.simulate_click(toggle.center(), gpui::Modifiers::default());
            cx.run_until_parked();
        }
    }

    #[test]
    fn failed_dispatch_restores_text_and_images_and_preserves_a_subsequent_draft() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Delivery", None);
            let thread = cx.new(|_| Thread::new(directory.path().join("missing-workspace"), state));
            ThreadView::new(thread, window, cx)
        });
        let text = "  inspect this image\n  ";
        let png = Attachment {
            data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+2gAAAABJRU5ErkJggg==".into(),
            mime_type: "image/png".into(),
        };
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.composer
                    .update(cx, |composer, cx| composer.set_text(text, cx));
                view.images.push(PendingImage {
                    stored: None,
                    id: 0,
                    preview: decode_image(&png.data, &png.mime_type).unwrap(),
                    attachment: Some(png.clone()),
                });
                view.submit(false, cx);
            })
        });
        let wait_for_failure = |cx: &mut gpui::VisualTestContext| {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                cx.run_until_parked();
                if view.read_with(cx, |view, cx| {
                    matches!(view.thread.read(cx).status, ThreadStatus::Failed(_))
                }) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "the native session did not report its startup failure"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for_failure(cx);
        cx.update(|_, cx| {
            let view = view.read(cx);
            assert_eq!(view.composer.read(cx).text(), text);
            assert_eq!(view.images.len(), 1);
            assert_eq!(view.images[0].attachment.as_ref(), Some(&png));
            assert!(view.thread.read(cx).transcript.entries.is_empty());
        });
        // Resubmitting a restored prompt starts a fresh session. The user can
        // type ahead while its startup runs.
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.submit(false, cx);
                view.composer
                    .update(cx, |composer, cx| composer.set_text("next draft", cx));
            })
        });
        wait_for_failure(cx);
        cx.update(|_, cx| {
            let view = view.read(cx);
            assert_eq!(view.composer.read(cx).text(), "next draft");
            assert!(view.images.is_empty());
            assert_eq!(
                view.thread.read(cx).unsent.front(),
                Some(&Prompt {
                    text: text.into(),
                    files: Vec::new(),
                    images: vec![png.clone()]
                })
            );
            let composer = view.composer.clone();
            composer.update(cx, |composer, cx| composer.set_text("", cx));
        });
        let recover = cx.debug_bounds("restore-unsent").unwrap();
        cx.simulate_click(recover.center(), gpui::Modifiers::default());
        cx.update(|_, cx| {
            let view = view.read(cx);
            assert_eq!(view.composer.read(cx).text(), text);
            assert_eq!(view.images[0].attachment.as_ref(), Some(&png));
            assert!(view.thread.read(cx).unsent.is_empty());
        });

        let diagnostic = r#"{"error":{"message":"The request failed","code":"E1"}}"#;
        let thread = view.read_with(cx, |view, _| view.thread.clone());
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.show_error(diagnostic.to_owned(), cx)
            })
        });
        let toggle = cx.debug_bounds("thread-error-toggle").unwrap();
        cx.simulate_click(toggle.center(), gpui::Modifiers::default());
        assert!(view.read_with(cx, |view, cx| view.expanded_error
            == Some(thread.read(cx).failure.as_ref().unwrap().id)));
        let dismiss = cx.debug_bounds("dismiss-thread-error").unwrap();
        cx.simulate_click(dismiss.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("thread-error-banner").is_none());
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.show_error(diagnostic.to_owned(), cx)
            })
        });
        assert!(cx.debug_bounds("thread-error-banner").is_some());
        assert!(view.read_with(cx, |view, _| view.expanded_error.is_none()));
    }
}
