use super::context_indicator::ContextIndicator;
use super::*;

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
                .p(px(12.))
                .text_color(theme.text_muted)
                .child("Rewinding conversation…")
                .into_any_element();
        }
        let focused = self.composer.focus_handle(cx).contains_focused(window, cx);
        let palette = self.palette(cx);
        let reveal = std::mem::take(&mut self.reveal_selection);
        let popover = match &self.menu {
            Some(Menu::Access) => None,
            Some(Menu::Models(picker)) => {
                Some(self.render_model_menu(picker, true, window, theme, cx))
            }
            Some(Menu::Attempts) => Some(composer_popup(
                self.render_attempts(theme, cx),
                Anchor::BottomLeft,
                px(POPOVER_INSET),
            )),
            Some(Menu::AttemptModel(picker)) => {
                Some(self.render_model_menu(picker, false, window, theme, cx))
            }
            Some(Menu::Add) | None => None,
        };
        let attachments = self.render_attachments(theme, cx);
        let text_area = div()
            .debug_selector(|| "composer-text-area".into())
            .px(px(16.))
            .pt(px(if attachments.is_some() { 8. } else { 16. }))
            .pb(px(8.))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.focus(&this.composer.focus_handle(cx), cx)
                }),
            )
            .child(
                div()
                    .min_h(px(COMPOSER_MIN_TEXT_HEIGHT))
                    .child(self.composer.clone()),
            );

        let drop_border = theme.text_accent.opacity(0.6);
        let card_border = if focused {
            theme.control_border()
        } else {
            theme.hairline()
        };
        div()
            .relative()
            .w_full()
            .child(
                div()
                    .id("composer-card")
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(COMPOSER_RADIUS))
                    .border_1()
                    .border_color(card_border)
                    .bg(theme.composer_surface())
                    .drag_over::<ExternalPaths>(move |style, _, _, _| {
                        style.border_color(drop_border)
                    })
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                        this.attach_paths(paths.paths().to_vec(), window, cx)
                    }))
                    .children(attachments)
                    .child(text_area)
                    .child(self.render_toolbar(theme, cx)),
            )
            .children(palette.map(|palette| self.render_palette(palette, reveal, theme, cx)))
            .children(popover)
            .into_any_element()
    }

    fn render_toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let thread = self.thread.read(cx);
        let running = thread.is_running();
        let open = self.menu.as_ref().map(Menu::anchor);
        let status: Option<AnyElement> = match &thread.status {
            ThreadStatus::Starting => Some(spinner(
                "composer-starting",
                theme::ICON_SMALL,
                theme.text_muted,
            )),
            ThreadStatus::Running => Some(match &thread.transcript.retry {
                Some(retry) => div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(theme.text_muted)
                    .child(spinner(
                        "composer-retry",
                        theme::ICON_SMALL,
                        theme.warning(),
                    ))
                    .child(shimmer(
                        "composer-status",
                        format!("Retrying {}/{}…", retry.attempt, retry.max_attempts),
                        true,
                    ))
                    .into_any_element(),
                None => spinner("composer-running", theme::ICON_SMALL, theme.text_muted),
            }),
            ThreadStatus::Failed(_) | ThreadStatus::Dormant | ThreadStatus::Idle => None,
        };
        let model_name = thread.model_label().to_owned();
        let provider_model = thread.model_identity();
        let effort =
            (thread.thinking_levels().len() > 1).then(|| effort_label(thread.thinking_level()));
        let access = thread.access();
        let has_content = !self.composer.read(cx).is_empty()
            || !self.images.is_empty()
            || !thread.state.draft.files.is_empty();
        let pending = self.file_batch_pending();
        let stop = running && !has_content && !pending;
        let send_enabled = stop || (has_content && self.images_ready() && !pending);
        let action_fill = if stop {
            theme.error()
        } else {
            theme.controls.message_action
        };
        let action_ink = if send_enabled {
            theme.controls.message_action_foreground
        } else {
            theme.text_muted
        };
        let queue = (thread.state.delegated_by.is_none() && SettingsStore::get(cx).queue_followups)
            || !thread.can_steer();
        let action_label = match (stop, running, queue) {
            (true, _, _) => "Stop generation",
            (false, true, true) => "Queue message",
            (false, true, false) => "Steer",
            _ => "Send message",
        };
        let context = thread
            .info
            .as_ref()
            .filter(|info| info.context_window > 0)
            .zip(thread.transcript.last_input_tokens())
            .map(|(info, used)| ContextIndicator {
                used,
                capacity: u64::from(info.context_window),
            });
        let dark = theme.appearance == theme::Appearance::Dark;
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .py(px(6.))
            .px(px(TOOLBAR_PADDING))
            .border_t_1()
            .border_color(theme.hairline())
            .bg(theme.text.opacity(if dark { 0.03 } else { 0.02 }))
            .child(
                composer_control(
                    "composer-add",
                    "Attach files or a folder",
                    open == Some(MenuAnchor::Add),
                    self.lane.compact,
                    theme,
                )
                .size(px(28.))
                .px_0()
                .tooltip(tooltip("Attach files or a folder"))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_menu(MenuAnchor::Add, window, cx)
                }))
                .child(icon("paperclip", px(16.), theme.controls.ink)),
            )
            .child(div().flex_1().min_w_0())
            .children(status.map(|status| div().min_w_0().mr(px(4.)).truncate().child(status)))
            .children(context.map(|usage| usage.render(self.lane.compact, theme)))
            .child(
                composer_control(
                    "composer-model",
                    "Choose model and effort",
                    open == Some(MenuAnchor::Model),
                    self.lane.compact,
                    theme,
                )
                .min_w_0()
                .flex_shrink(1.)
                .tooltip(tooltip("Model · ⇧⌘M   Effort · ⇧⌘E"))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_menu(MenuAnchor::Model, window, cx)
                }))
                .children(provider_model.map(|(provider, id)| {
                    crate::components::ProviderInstanceIcon::model(provider, id)
                        .render(px(16.), theme)
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(short_model_name(&model_name).to_owned()),
                )
                .children(effort.map(|label| {
                    div()
                        .flex_none()
                        .text_color(theme.controls.ink)
                        .child(label)
                }))
                .child(icon("chevron-down", px(12.), theme.controls.ink)),
            )
            .child(div().flex_none().w(px(1.)).h(px(12.)).bg(theme.hairline()))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(
                        composer_control(
                            "composer-access",
                            "Permissions",
                            open == Some(MenuAnchor::Access),
                            self.lane.compact,
                            theme,
                        )
                        .tooltip(tooltip(access.map_or("Permissions", Access::label)))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.toggle_menu(MenuAnchor::Access, window, cx)
                        }))
                        .child(icon(
                            access.map_or("shield", access_icon),
                            px(16.),
                            theme.controls.ink,
                        ))
                        .when(!self.lane.compact, |chip| {
                            chip.child(access.map_or("Permissions", Access::label))
                        }),
                    )
                    .when(open == Some(MenuAnchor::Access), |anchor| {
                        anchor.child(composer_popup(
                            self.render_access(theme, cx),
                            Anchor::BottomRight,
                            px(0.),
                        ))
                    }),
            )
            .child(
                div()
                    .id("send")
                    .debug_selector(|| "composer-send-button".into())
                    .role(gpui::Role::Button)
                    .aria_label(action_label)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .ml(px(4.))
                    .size(px(SEND_SIZE))
                    .rounded(theme::RADIUS_MD)
                    .border_1()
                    .border_color(if send_enabled {
                        action_fill.blend(gpui::black().opacity(0.16))
                    } else {
                        theme.hairline()
                    })
                    .bg(if send_enabled {
                        action_fill
                    } else {
                        theme.badge_fill()
                    })
                    .when(send_enabled, |send| {
                        let ring = theme.text_accent;
                        let hover_fill = action_fill.blend(gpui::white().opacity(0.10));
                        let pressed_fill = action_fill.blend(gpui::black().opacity(0.12));
                        send.tab_index(0)
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover_fill))
                            .active(move |style| style.bg(pressed_fill))
                            .focus_visible(move |style| {
                                style
                                    .border_color(ring)
                                    .shadow(crate::components::focus_ring(ring.opacity(0.55), 1.5))
                            })
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                if stop {
                                    this.thread.update(cx, |thread, cx| thread.stop(cx));
                                } else if this.palette_kind.is_some() {
                                    this.accept_palette(false, window, cx);
                                } else {
                                    this.submit(event.modifiers().secondary(cx), cx);
                                }
                            }))
                    })
                    .tooltip(tooltip(action_label))
                    .child(if stop {
                        div().size(px(8.)).bg(gpui::white()).into_any_element()
                    } else {
                        let (glyph, size) = match (running, queue) {
                            (true, true) => ("list-plus", 16.),
                            (true, false) => ("corner-up-right", 16.),
                            (false, _) => ("composer-send", 14.),
                        };
                        icon(glyph, px(size), action_ink).into_any_element()
                    }),
            )
    }
}

pub(super) fn toolbar_control_height(compact: bool) -> Pixels {
    px(if compact { 24. } else { 26. })
}

pub(super) fn composer_control(
    id: &'static str,
    label: &'static str,
    pressed: bool,
    compact: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let ring = theme.text_accent;
    let hover_bg = theme.control_hover();
    let active_bg = theme.control_active();
    let hairline = theme.hairline();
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
        .gap(px(if compact { 4. } else { 6. }))
        .h(toolbar_control_height(compact))
        .px(px(if compact { 6. } else { 8. }))
        .rounded(theme::RADIUS_MD)
        .border_1()
        .border_color(if pressed {
            hairline
        } else {
            gpui::transparent_black()
        })
        .when(pressed, |c| c.bg(active_bg))
        .cursor_pointer()
        .font_family(theme::FONT_FAMILY)
        .text_size(px(11.5))
        .text_color(if pressed {
            theme.text
        } else {
            theme.text_muted
        })
        .hover({
            let text = theme.text;
            move |c| {
                c.bg(if pressed { active_bg } else { hover_bg })
                    .border_color(hairline)
                    .text_color(text)
            }
        })
        .active(move |c| c.bg(active_bg).border_color(hairline))
        .focus_visible(move |c| {
            c.border_color(ring)
                .shadow(crate::components::focus_ring(ring.opacity(0.55), 1.5))
        })
}
