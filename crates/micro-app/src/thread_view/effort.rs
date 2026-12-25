use super::*;

struct EffortLevelRow {
    index: usize,
    level: ThinkingLevel,
    selected: bool,
    highlighted: bool,
    default: bool,
}

impl EffortLevelRow {
    fn render(self, theme: &Theme, cx: &Context<ThreadView>) -> impl IntoElement {
        let level = self.level;
        let label = effort_label(level);
        let hover = theme.control_hover();
        let active = theme.control_active();
        let hairline = theme.hairline();
        div()
            .id(("effort-level", self.index))
            .debug_selector(move || format!("effort-level-{}", level.as_str()))
            .role(gpui::Role::RadioButton)
            .aria_label(label)
            .aria_toggled(gpui::Toggled::from(self.selected))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(8.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(if self.highlighted {
                hairline
            } else {
                gpui::transparent_black()
            })
            .text_size(theme::TEXT_DEFAULT)
            .text_color(theme.text)
            .cursor_pointer()
            .when(self.highlighted, |s| s.bg(hover))
            .hover(move |s| s.bg(hover).border_color(hairline))
            .active(move |s| s.bg(active).border_color(hairline))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.choose_effort(level, cx);
                window.focus(&this.effort_focus, cx);
            }))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when(self.selected, |s| {
                s.child(icon("check", px(14.), theme.text))
            })
            .when(self.default && !self.selected, |s| {
                s.child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text_muted)
                        .child("Default"),
                )
            })
    }
}

impl ThreadView {
    pub(super) fn focus_effort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picker_permissions_open = false;
        self.effort_highlight = Some(self.thread.read(cx).thinking_level());
        window.focus(&self.effort_focus, cx);
        cx.notify();
    }

    fn choose_effort(&mut self, level: ThinkingLevel, cx: &mut Context<Self>) {
        self.thread.update(cx, |thread, cx| {
            if let Some(default) = thread.default_thinking()
                && clamp_thinking_level(&thread.thinking_levels(), default) == level
            {
                thread.reset_thinking(default, cx);
            } else {
                thread.set_thinking(level, cx);
            }
        });
        self.effort_highlight = Some(level);
        cx.notify();
    }

    fn effort_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Menu::Models(picker)) = &self.menu
            && ModelPicker::handle_shortcut(picker, event, window, cx)
        {
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        let thread = self.thread.read(cx);
        let levels = thread.thinking_levels();
        let current = self
            .effort_highlight
            .unwrap_or_else(|| thread.thinking_level());
        let index = levels
            .iter()
            .position(|level| *level == current)
            .unwrap_or_default();
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.close_menu(window, cx),
            "left" | "tab" => {
                if let Some(Menu::Models(picker)) = &self.menu {
                    window.focus(&picker.focus_handle(cx), cx);
                }
            }
            "enter" | "space" if !levels.is_empty() => self.choose_effort(levels[index], cx),
            "up" | "down" if !levels.is_empty() => {
                let next = if key == "up" {
                    index.saturating_sub(1)
                } else {
                    (index + 1).min(levels.len() - 1)
                };
                self.effort_highlight = Some(levels[next]);
            }
            letter if letter.len() == 1 => {
                let Some(level) = levels
                    .iter()
                    .cycle()
                    .skip(index + 1)
                    .take(levels.len())
                    .find(|level| effort_label(**level).to_lowercase().starts_with(letter))
                else {
                    return;
                };
                self.effort_highlight = Some(*level);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn effort_column(
        &self,
        stacked: bool,
        theme: &Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let thread = self.thread.read(cx);
        let levels = thread.thinking_levels();
        let current = thread.thinking_level();
        let default = thread
            .default_thinking()
            .filter(|_| !levels.is_empty())
            .map(|default| clamp_thinking_level(&levels, default));
        let focused = self.effort_focus.is_focused(window);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .mx(px(12.))
            .h(px(43.))
            .border_b_1()
            .border_color(theme.hairline())
            .text_color(theme.text_muted)
            .child(div().text_size(theme::TEXT_DEFAULT).child("Effort"))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::TEXT_SMALL)
                    .child(thread.model_label().to_owned()),
            );
        let rows = div()
            .id("effort-levels")
            .role(gpui::Role::RadioGroup)
            .aria_label("Thinking level")
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(8.))
            .pt(px(10.))
            .pb(px(6.))
            .when(levels.len() < 2, |rows| {
                rows.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(theme::TEXT_DEFAULT)
                        .text_color(theme.text_muted)
                        .child(if thread.model_identity().is_none() {
                            "Loading model…"
                        } else {
                            "No effort levels"
                        }),
                )
            })
            .when(levels.len() > 1, |rows| {
                rows.children(levels.iter().copied().enumerate().map(|(index, level)| {
                    EffortLevelRow {
                        index,
                        level,
                        selected: level == current,
                        highlighted: focused && self.effort_highlight == Some(level),
                        default: default == Some(level),
                    }
                    .render(theme, cx)
                }))
            });
        div()
            .id("model-effort")
            .track_focus(&self.effort_focus)
            .tab_index(0)
            .flex()
            .flex_col()
            .min_h_0()
            .bg(theme
                .menu_surface()
                .blend(theme.muted_surface().opacity(0.4)))
            .border_color(theme.hairline())
            .map(|column| {
                if stacked {
                    column.w_full().flex_1().border_t_1()
                } else {
                    column.w(px(EFFORT_WIDTH)).flex_none().border_l_1()
                }
            })
            .on_key_down(cx.listener(Self::effort_key))
            .child(header)
            .child(rows)
    }

    pub(super) fn render_model_menu(
        &self,
        picker: &Entity<ModelPicker>,
        main: bool,
        window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let viewport = window.viewport_size();
        let stacked = viewport.width < px(640.);
        let available = (viewport.height - theme::TITLEBAR_HEIGHT - px(16.)).max(px(0.));
        let height = if stacked { px(480.) } else { px(346.) };
        let access = self.thread.read(cx).access();
        let footer_height = if main { px(41.) } else { px(0.) };
        let body = div()
            .flex()
            .min_h_0()
            .h(height.min((available - footer_height).max(px(0.))))
            .when(stacked, |body| body.flex_col())
            .when(self.picker_permissions_open, |body| {
                body.capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                    this.picker_permissions_open = false;
                    this.access_preview = None;
                    cx.notify();
                }))
            })
            .child(picker.clone())
            .when(main, |body| {
                body.child(self.effort_column(stacked, theme, window, cx))
            });
        let card = composer_menus::popover(theme::RADIUS_LG, theme)
            .id("model-menu")
            .debug_selector(|| "model-menu".into())
            .relative()
            .role(gpui::Role::Dialog)
            .aria_label("Model picker")
            .occlude()
            .overflow_hidden()
            .w(px(if main && !stacked {
                360. + EFFORT_WIDTH
            } else {
                360.
            })
            .min((viewport.width - px(16.)).max(px(0.))))
            .on_mouse_down_out(
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.dismiss_menu(window, cx)),
            )
            .child(body)
            .when(main, |card| {
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .flex_none()
                        .h(footer_height)
                        .px(px(12.))
                        .border_t_1()
                        .border_color(theme.hairline())
                        .bg(theme
                            .menu_surface()
                            .blend(theme.muted_surface().opacity(0.4)))
                        .child(
                            super::composer_controls::composer_control(
                                "picker-permissions",
                                "Permissions",
                                self.picker_permissions_open,
                                true,
                                theme,
                            )
                            .track_focus(&self.picker_permissions_trigger)
                            .debug_selector(|| "picker-permissions".into())
                            .aria_label(format!(
                                "Permissions: {}",
                                access.map_or("Permissions", Access::label)
                            ))
                            .h(px(28.))
                            .px(px(8.))
                            .gap(px(6.))
                            .text_color(if self.picker_permissions_open {
                                theme.text
                            } else {
                                theme.text_muted
                            })
                            .rounded(theme::RADIUS_MD)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.toggle_picker_permissions(window, cx)
                            }))
                            .on_key_down(cx.listener(
                                |this, key: &gpui::KeyDownEvent, window, cx| {
                                    match key.keystroke.key.as_str() {
                                        "escape" => this.close_menu(window, cx),
                                        "up" | "enter" | "space" => {
                                            this.toggle_picker_permissions(window, cx)
                                        }
                                        _ => return,
                                    }
                                    window.prevent_default();
                                    cx.stop_propagation();
                                },
                            ))
                            .child(icon(
                                access.map_or("shield", access_icon),
                                px(14.),
                                theme.text_muted,
                            ))
                            .child(access.map_or("Permissions", Access::label))
                            .child(
                                icon("chevron-down", px(12.), theme.text_muted)
                                    .with_transformation(gpui::Transformation::rotate(
                                        gpui::percentage(0.5),
                                    )),
                            ),
                        ),
                )
            })
            .when(main && self.picker_permissions_open, |card| {
                card.child(
                    div()
                        .absolute()
                        .right(px(12.))
                        .bottom(footer_height + px(2.))
                        .max_w_full()
                        .child(self.render_access(theme, cx)),
                )
            });
        let anchor = if main {
            Anchor::BottomRight
        } else {
            Anchor::BottomLeft
        };
        composer_popup(card, anchor, px(TOOLBAR_PADDING))
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::engine::SessionInfo;
    use crate::store::ThreadState;

    #[test]
    fn ultra_can_be_selected_only_when_the_active_model_advertises_it() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Effort", None);
            let thread = cx.new(|_| Thread::new(directory.path().into(), state));
            ThreadView::new(thread, window, cx)
        });
        cx.update(|window, cx| {
            let picker = cx.new(|cx| ModelPicker::for_test(window, cx));
            view.update(cx, |view, cx| {
                view.thread.update(cx, |thread, cx| {
                    thread.shut_down();
                    thread.info = Some(SessionInfo {
                        id: "session".into(),
                        provider: "openai-codex".into(),
                        model_id: "gpt-6.2-sol".into(),
                        model_name: "GPT-6.2 Sol".into(),
                        context_window: 128_000,
                        thinking: ThinkingLevel::High,
                        thinking_levels: vec![
                            ThinkingLevel::High,
                            ThinkingLevel::Max,
                            ThinkingLevel::Ultra,
                        ],
                        sandbox: "default".into(),
                        commands: Vec::new(),
                    });
                    cx.emit(ThreadEvent::Updated);
                });
                view.menu = Some(Menu::Models(picker));
                view.focus_effort(window, cx);
            });
        });
        cx.run_until_parked();
        let ultra = cx
            .debug_bounds("effort-level-ultra")
            .expect("advertised effort row");
        cx.simulate_click(ultra.center(), gpui::Modifiers::default());
        let thread = view.read_with(cx, |view, _| view.thread.clone());
        assert_eq!(
            thread.read_with(cx, |thread, _| thread.state.thinking),
            Some(ThinkingLevel::Ultra)
        );
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.info.as_mut().unwrap().thinking_levels.pop();
                cx.emit(ThreadEvent::Updated);
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("effort-level-ultra").is_none());
        assert!(cx.debug_bounds("effort-level-max").is_some());
        assert_eq!(
            thread.read_with(cx, |thread, _| thread.thinking_level()),
            ThinkingLevel::Max
        );
    }
}
