use super::context_indicator::ContextIndicator;
use super::*;
use crate::components::TruncateText;
use crate::components::{ButtonStyle, FadeText, IconButton};
use crate::composer::ProjectFileDrag;
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use gpui::rems;

impl ThreadView {
    pub(super) fn render_composer(
        &mut self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.thread.read(cx).editing_history {
            return div()
                .w_full()
                .p(theme.spacing(DynamicSpacing::Base12))
                .text_color(theme.text_muted)
                .child("Rewinding conversation…")
                .into_any_element();
        }
        let focused = self.composer.focus_handle(cx).contains_focused(window, cx);
        let surface = theme.composer_surface();
        let border = if focused {
            surface.blend(theme.border_focused.opacity(0.52))
        } else {
            theme.control_border()
        };
        let palette = self.palette(cx);
        self.update_mention_preview(palette.as_ref(), cx);
        let hover_preview = if palette.is_none() && self.hovered_mention.is_some() {
            let width = self
                .lane
                .content_width(px(SettingsStore::get(cx).chat_width_px()));
            self.render_mention_preview(theme, cx).map(|preview| {
                composer_popup(
                    composer_menus::popover(theme)
                        .w(width.min(px(440.)))
                        .child(preview),
                    Anchor::BottomLeft,
                    px(0.),
                )
            })
        } else {
            None
        };
        let reveal = std::mem::take(&mut self.reveal_selection);
        let popover = match &self.menu {
            Some(Menu::Context) => None,
            Some(Menu::Models(picker)) => Some(self.render_model_menu(picker, window, theme, cx)),
            Some(Menu::Add) | None => None,
        };
        let attachments = self.render_attachments(theme, window.viewport_size().height, cx);
        let text_area = div()
            .debug_selector(|| "composer-text-area".into())
            .when(attachments.is_none(), |area| {
                area.pt(theme.spacing(DynamicSpacing::Base12))
            })
            .pb(theme.spacing(DynamicSpacing::Base08))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.focus(&this.composer.focus_handle(cx), cx)
                }),
            )
            .child(self.composer.clone());

        let drop_border = theme.text_accent.opacity(0.6);
        div()
            .relative()
            .w_full()
            .child(
                div()
                    .id("message-editor")
                    .group("composer-file-drop")
                    .block_mouse_except_scroll()
                    .debug_selector(|| "message-editor".into())
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .rounded(rems(0.75))
                    .border_1()
                    .border_color(border)
                    .bg(surface)
                    .shadow(theme::Elevation::ElevatedSurface.shadow(theme))
                    .drag_over::<ExternalPaths>(move |style, _, _, _| {
                        style
                            .bg(drop_border.opacity(0.08))
                            .border_color(drop_border)
                    })
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                        this.attach_paths(paths.paths().to_vec(), window, cx)
                    }))
                    .drag_over::<ProjectFileDrag>(move |style, _, _, _| {
                        style
                            .bg(drop_border.opacity(0.08))
                            .border_color(drop_border)
                    })
                    .on_drop(cx.listener(|this, drag: &ProjectFileDrag, window, cx| {
                        this.attach_paths(vec![drag.0.clone()], window, cx)
                    }))
                    .child(self.composer_glass.layer(theme))
                    .child(
                        div()
                            .min_w_0()
                            .px(theme.spacing(DynamicSpacing::Base12))
                            .children(attachments)
                            .child(text_area),
                    )
                    .child(self.render_toolbar(theme, window, cx))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .invisible()
                            .group_drag_over::<ExternalPaths>("composer-file-drop", |style| {
                                style.visible()
                            })
                            .group_drag_over::<ProjectFileDrag>("composer-file-drop", |style| {
                                style.visible()
                            })
                            .rounded(rems(0.75))
                            .bg(surface.blend(theme.text_accent.opacity(0.08)).alpha(0.97))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(theme.spacing(DynamicSpacing::Base06))
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_accent)
                            .child(icon("paperclip", IconSize::Small.rems(), theme.text_accent))
                            .child("Drop files or folders here"),
                    ),
            )
            .children(
                palette.map(|palette| self.render_palette(palette, reveal, theme, window, cx)),
            )
            .children(popover)
            .children(hover_preview)
            .into_any_element()
    }

    fn render_toolbar(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let thread = self.thread.read(cx);
        let running = thread.is_running();
        let width = self
            .lane
            .content_width(px(SettingsStore::get(cx).chat_width_px()));
        let compact = width < theme.ui_rem_size * 35.;
        let narrow = width < theme.ui_rem_size * 21.;
        let open = self.menu.as_ref().map(Menu::anchor);
        let retry = match &thread.status {
            ThreadStatus::Running => thread.transcript.retry.as_ref(),
            _ => None,
        };
        let model_name = thread.model_label();
        let provider_model = thread.model_identity();
        let effort =
            (thread.thinking_levels().len() > 1).then(|| effort_label(thread.thinking_level()));
        let has_content = !self.composer.read(cx).is_empty()
            || !self.images.is_empty()
            || !thread.state.draft.files.is_empty();
        let pending = self.file_batch_pending();
        let stop = running && !has_content && !pending;
        let send_enabled = stop || (has_content && self.images_ready() && !pending);
        let queue = (thread.state.delegated_by.is_none() && SettingsStore::get(cx).queue_followups)
            || !thread.can_steer();
        let send = if stop {
            IconButton::new("send", "square")
                .style(ButtonStyle::Tinted(theme.error()))
                .icon_size(IconSize::XSmall)
        } else {
            let glyph = match (running, queue) {
                (false, _) => "composer-send",
                (true, false) => "corner-up-right",
                _ => "list-plus",
            };
            IconButton::new("send", glyph)
                .icon_size(IconSize::Small)
                .accent()
        };
        let action_label = match (stop, running, queue) {
            (true, _, _) => "Stop generation",
            (false, true, true) => "Queue message",
            (false, true, false) => "Steer",
            _ => "Send message",
        };
        let action_tooltip =
            if running && !stop && thread.can_steer() && thread.state.delegated_by.is_none() {
                let modified = SettingsStore::get(cx)
                    .send_shortcut
                    .requires_modifier(self.composer.read(cx).text());
                let (primary, alternate) = match (cx.platform_info().is_mac(), modified) {
                    (true, false) => ("↵", "⌘↵"),
                    (true, true) => ("⌘↵", "⇧⌘↵"),
                    (false, false) => ("Enter", "Ctrl+Enter"),
                    (false, true) => ("Ctrl+Enter", "Ctrl+Shift+Enter"),
                };
                let alternate_label = if queue { "Steer" } else { "Queue message" };
                format!("{action_label} · {primary}\n{alternate_label} · {alternate}")
            } else {
                action_label.to_owned()
            };
        let context = ContextIndicator::for_thread(thread);
        let context_open = open == Some(MenuAnchor::Context);
        let expanded = self.composer.read(cx).is_expanded();
        let expand_label = if expanded {
            "Collapse composer"
        } else {
            "Expand composer"
        };

        div()
            .flex()
            .items_center()
            .gap(theme.spacing(if compact {
                DynamicSpacing::Base02
            } else {
                DynamicSpacing::Base04
            }))
            .pb(theme.spacing(DynamicSpacing::Base08))
            .px(theme.spacing(DynamicSpacing::Base08))
            .debug_selector(|| "composer-toolbar".into())
            .child(
                IconButton::new("composer-add", "plus")
                    .toggled(open == Some(MenuAnchor::Add))
                    .render(theme)
                    .debug_selector(|| "composer-add".into())
                    .aria_label("Add files or commands")
                    .aria_expanded(open == Some(MenuAnchor::Add))
                    .tooltip(tooltip("Add files or commands"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_menu(MenuAnchor::Add, window, cx)
                    })),
            )
            .child(div().flex_1().min_w_0())
            .children(retry.map(|retry| {
                div()
                    .min_w_0()
                    .mr(theme.spacing(DynamicSpacing::Base04))
                    .truncate_text()
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child(format!(
                        "Retrying {}/{}…",
                        retry.attempt, retry.max_attempts
                    ))
            }))
            .children(context.map(|meter| {
                div()
                    .relative()
                    .flex_none()
                    .child(
                        meter
                            .trigger(compact, context_open, theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.toggle_menu(MenuAnchor::Context, window, cx);
                            })),
                    )
                    .when(context_open, |anchor| {
                        anchor.child(composer_popup(
                            self.render_context_panel(meter, window, theme, cx),
                            Anchor::BottomRight,
                            px(0.),
                        ))
                    })
            }))
            .child(
                composer_control(
                    "composer-model",
                    format!("Choose model, {model_name}"),
                    open == Some(MenuAnchor::Model),
                    compact,
                    theme,
                )
                .group("composer-model")
                .min_w_0()
                .flex_shrink(1.)
                .tooltip(tooltip(format!("{model_name} · ⇧⌘M")))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_menu(MenuAnchor::Model, window, cx)
                }))
                .children(provider_model.filter(|_| !narrow).map(|(provider, id)| {
                    crate::components::ProviderInstanceIcon::model(provider, id)
                        .render(IconSize::Medium.px(theme), theme)
                }))
                .child(
                    FadeText::new(model_name, theme.composer_surface())
                        .group(
                            "composer-model",
                            theme.composer_surface().blend(theme.ghost_hover),
                            theme.composer_surface().blend(theme.ghost_element_active),
                        )
                        .render()
                        .text_color(theme.text),
                )
                .child(icon(
                    "chevron-down",
                    IconSize::XSmall.px(theme),
                    theme.controls.ink,
                )),
            )
            .children(effort.map(|label| {
                let effort_open =
                    open == Some(MenuAnchor::Model) && self.effort_focus.is_focused(window);
                composer_control(
                    "composer-effort",
                    "Choose reasoning effort",
                    effort_open,
                    compact,
                    theme,
                )
                .flex_none()
                .aria_label(format!("Reasoning effort: {label}"))
                .tooltip(tooltip(format!("Reasoning effort: {label} · ⇧⌘E")))
                .child(icon("brain", IconSize::Small.rems(), theme.text_muted))
                .when(!compact, |button| button.child(label))
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.effort_focus.is_focused(window) {
                        this.close_menu(window, cx);
                    } else {
                        if !matches!(this.menu, Some(Menu::Models(_))) {
                            this.close_menu(window, cx);
                            this.open_models(window, cx);
                        }
                        this.focus_effort(window, cx);
                    }
                }))
            }))
            .child(
                IconButton::new(
                    "composer-expand",
                    if expanded { "minimize-2" } else { "maximize-2" },
                )
                .render(theme)
                .debug_selector(|| "composer-expand".into())
                .aria_label(expand_label)
                .aria_expanded(expanded)
                .tooltip(tooltip(expand_label))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.composer
                        .update(cx, |composer, cx| composer.toggle_expanded(cx));
                    window.focus(&this.composer.focus_handle(cx), cx);
                    cx.notify();
                })),
            )
            .child(
                send.disabled(!send_enabled)
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if stop {
                            this.thread.update(cx, |thread, cx| thread.stop(cx));
                        } else if this.palette_kind.is_some() {
                            this.accept_palette(false, window, cx);
                        } else {
                            this.submit(event.modifiers().secondary(cx), cx);
                        }
                    }))
                    .render(theme)
                    .debug_selector(|| "composer-send-button".into())
                    .aria_label(action_label)
                    .when(!send_enabled, |button| button.bg(theme.element_background))
                    .tooltip(tooltip(action_tooltip)),
            )
    }
}

fn composer_control(
    id: &'static str,
    label: impl Into<SharedString>,
    pressed: bool,
    compact: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let ring = theme.text_accent;
    let hover_bg = theme.ghost_hover;
    let active_bg = theme.ghost_element_active;
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(gpui::Role::Button)
        .aria_label(label)
        .aria_expanded(pressed)
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(theme.spacing(if compact {
            DynamicSpacing::Base02
        } else {
            DynamicSpacing::Base04
        }))
        .h(ButtonSize::Default.rems())
        .px(theme.spacing(if compact {
            DynamicSpacing::Base02
        } else {
            DynamicSpacing::Base04
        }))
        .rounded(theme::sizes::RADIUS_SM)
        .border_1()
        .border_color(gpui::transparent_black())
        .when(pressed, |c| c.bg(active_bg))
        .cursor_pointer()
        .font_family(theme::UI_FONT_FAMILY)
        .text_size(LabelSize::Default.rems())
        .text_color(if pressed {
            theme.text
        } else {
            theme.text_muted
        })
        .hover({
            let text = theme.text;
            move |c| {
                c.bg(if pressed { active_bg } else { hover_bg })
                    .text_color(text)
            }
        })
        .active(move |c| c.bg(active_bg))
        .focus_visible(move |c| {
            c.border_color(ring)
                .shadow(crate::components::focus_ring(ring.opacity(0.55), 1.5))
        })
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use gpui::{size, FileDropEvent, TestAppContext};
    use std::{fs, path::Path, time::Duration};

    fn test_app(root: &Path) -> TestAppContext {
        let app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(root.join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::new(root), cx);
            crate::bind_keys(cx);
            cx.set_reduce_motion(false);
        });
        app
    }

    fn advance(cx: &mut gpui::VisualTestContext, milliseconds: u64) {
        cx.executor()
            .advance_clock(Duration::from_millis(milliseconds));
        cx.update(|window, app| window.simulate_next_frame(app));
        cx.run_until_parked();
    }

    #[test]
    fn prompt_growth_eases_and_reserves_room_for_the_transcript_in_short_panes() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = test_app(directory.path());
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Composer", None);
                let mut thread = Thread::new(directory.path().to_owned(), state);
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: "Open the project".into(),
                    files: Vec::new(),
                    images: Vec::new(),
                });
                thread
            });
            let view = ThreadView::new(thread, window, cx);
            window.focus(&view.composer.focus_handle(cx), cx);
            view
        });
        cx.simulate_resize(size(px(680.), px(680.)));
        view.update(cx, |view, cx| view.set_canvas_width(px(680.), false, cx));
        cx.run_until_parked();
        let collapsed = cx.debug_bounds("message-editor").unwrap();

        cx.simulate_keystrokes(&["shift-enter"; 12].join(" "));
        let start = cx.debug_bounds("message-editor").unwrap();
        assert_eq!(start, collapsed);
        advance(cx, 45);
        let middle = cx.debug_bounds("message-editor").unwrap();
        advance(cx, 120);
        let expanded = cx.debug_bounds("message-editor").unwrap();
        assert!(middle.size.height > collapsed.size.height);
        assert!(middle.size.height < expanded.size.height);
        assert_eq!(expanded.bottom(), collapsed.bottom());

        cx.simulate_resize(size(px(360.), px(350.)));
        view.update(cx, |view, cx| view.set_canvas_width(px(360.), false, cx));
        cx.run_until_parked();
        let short = cx.debug_bounds("composer-text-area").unwrap();
        let padding = view.read_with(cx, |_, cx| {
            DynamicSpacing::Base12.px(cx) + DynamicSpacing::Base08.px(cx)
        });
        assert!((short.size.height - padding - px(350. * 0.36)).abs() <= px(1.));
        assert!(short.size.height < expanded.size.height);

        cx.update(|_, cx| cx.set_reduce_motion(true));
        cx.simulate_keystrokes("cmd-a backspace");
        assert!(cx.debug_bounds("composer-text-area").unwrap().size.height < short.size.height);
    }

    #[test]
    fn narrow_suggestions_align_with_the_composer_and_accept_keyboard_completion() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = test_app(directory.path());
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Composer", None);
                Thread::new(directory.path().to_owned(), state)
            });
            let view = ThreadView::new(thread, window, cx);
            window.focus(&view.composer.focus_handle(cx), cx);
            view
        });
        cx.simulate_resize(size(px(320.), px(500.)));
        view.update(cx, |view, cx| view.set_canvas_width(px(320.), false, cx));
        cx.simulate_input("/sid");
        advance(cx, 200);
        let composer = cx.debug_bounds("message-editor").unwrap();
        let suggestions = cx.debug_bounds("composer-suggestions").unwrap();
        let detail = cx.debug_bounds("composer-suggestion-detail-0").unwrap();
        assert_eq!(suggestions.left(), composer.left());
        assert_eq!(suggestions.right(), composer.right());
        assert!(suggestions.bottom() <= composer.top());
        assert!(detail.right() <= suggestions.right());
        cx.simulate_keystrokes("tab");
        assert_eq!(
            view.read_with(cx, |view, cx| view.composer.read(cx).text().to_owned()),
            "/side "
        );
    }

    #[test]
    fn manual_expansion_preserves_the_draft_and_returns_to_automatic_height() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = test_app(directory.path());
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Composer", None);
                Thread::new(directory.path().to_owned(), state)
            });
            ThreadView::new(thread, window, cx)
        });
        cx.simulate_resize(size(px(680.), px(680.)));
        view.update(cx, |view, cx| view.set_canvas_width(px(680.), false, cx));
        cx.update(|_, cx| cx.set_reduce_motion(true));
        view.update(cx, |view, cx| {
            view.composer
                .update(cx, |composer, cx| composer.set_text("Draft", cx));
        });
        cx.run_until_parked();

        let collapsed = cx.debug_bounds("composer-text-area").unwrap().size.height;
        let expand = cx.debug_bounds("composer-expand").unwrap().center();
        cx.simulate_click(expand, gpui::Modifiers::default());
        assert!(cx.debug_bounds("composer-text-area").unwrap().size.height > collapsed);
        cx.simulate_input(" text");
        let collapse = cx.debug_bounds("composer-expand").unwrap().center();
        cx.simulate_click(collapse, gpui::Modifiers::default());
        assert_eq!(
            cx.debug_bounds("composer-text-area").unwrap().size.height,
            collapsed
        );
        assert_eq!(
            view.read_with(cx, |view, cx| view.draft_text(cx).to_owned()),
            "Draft text"
        );
    }

    #[test]
    fn file_completion_shows_a_preview_and_inserts_the_relative_mention() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = test_app(directory.path());
        fs::write(directory.path().join("entry.rs"), "fn main() {}\n").unwrap();
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Composer", None);
                Thread::new(directory.path().to_owned(), state)
            });
            let view = ThreadView::new(thread, window, cx);
            window.focus(&view.composer.focus_handle(cx), cx);
            view
        });
        cx.simulate_resize(size(px(580.), px(650.)));
        view.update(cx, |view, cx| view.set_canvas_width(px(580.), false, cx));
        cx.simulate_input("Open @entry");
        cx.run_until_parked();

        assert!(cx.debug_bounds("composer-mention-preview").is_some());
        cx.simulate_keystrokes("tab");
        assert_eq!(
            view.read_with(cx, |view, cx| view.draft_text(cx).to_owned()),
            "Open @entry.rs "
        );
        assert!(cx.debug_bounds("composer-mention-preview").is_none());
        let editor = cx.debug_bounds("composer-text-area").unwrap();
        let mention = point(editor.left() + px(64.), editor.center().y);
        cx.simulate_mouse_move(mention, None, gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-mention-preview").is_some());
        cx.simulate_mouse_move(point(px(0.), px(0.)), None, gpui::Modifiers::default());
        assert!(cx.debug_bounds("composer-mention-preview").is_none());
    }

    #[test]
    fn external_files_stage_only_on_drop_and_keep_the_draft() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = test_app(directory.path());
        let file = directory.path().join("notes.txt");
        fs::write(&file, "Draft attachment").unwrap();
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Composer", None);
                Thread::new(directory.path().to_owned(), state)
            });
            ThreadView::new(thread, window, cx)
        });
        cx.simulate_resize(size(px(420.), px(520.)));
        view.update(cx, |view, cx| {
            view.set_canvas_width(px(420.), false, cx);
            view.composer
                .update(cx, |composer, cx| composer.set_text("Keep this draft", cx));
        });
        cx.run_until_parked();
        let editor = cx.debug_bounds("message-editor").unwrap();
        let position = editor.center();
        cx.simulate_event(FileDropEvent::Entered {
            position,
            paths: ExternalPaths([file.clone()].into_iter().collect()),
        });
        cx.simulate_event(FileDropEvent::Pending { position });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("message-editor").unwrap(), editor);
        assert!(view.read_with(cx, |view, cx| view
            .thread
            .read(cx)
            .state
            .draft
            .files
            .is_empty()));
        cx.simulate_event(FileDropEvent::Submit { position });
        cx.run_until_parked();
        view.read_with(cx, |view, cx| {
            let files = &view.thread.read(cx).state.draft.files;
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].name, "notes.txt");
            assert_eq!(
                fs::read_to_string(&files[0].path).unwrap(),
                "Draft attachment"
            );
            assert_eq!(view.composer.read(cx).text(), "Keep this draft");
        });
        assert!(cx.debug_bounds("composer-file-0").is_some());
    }
}
