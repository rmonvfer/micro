use super::*;
use crate::components::TruncateText;

use crate::{
    components::{ContextMenu, Label, LabelColor},
    picker,
    theme::{
        sizes::{PICKER_EFFORT_WIDTH, PICKER_MAX_HEIGHT, PICKER_QUERY_HEIGHT},
        title_bar_height, DynamicSpacing, IconSize, LabelSize,
    },
};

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
        let row = ContextMenu::list_row(("effort-level", self.index))
            .selected(self.selected)
            .focused(self.highlighted)
            .start_slot(
                div()
                    .when(!self.selected, |check| check.invisible())
                    .child(icon("check", IconSize::Small.rems(), theme.text_accent)),
            )
            .content(div().truncate_text().child(label));
        let row = if self.default && !self.selected {
            row.end_slot(
                Label::new("Default")
                    .size(LabelSize::Small)
                    .color(LabelColor::Muted)
                    .render(theme),
            )
        } else {
            row
        };
        row.render(theme)
            .debug_selector(move || format!("effort-level-{}", level.as_str()))
            .role(gpui::Role::RadioButton)
            .aria_label(label)
            .aria_toggled(gpui::Toggled::from(self.selected))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.choose_effort(level, cx);
                window.focus(&this.effort_focus, cx);
            }))
    }
}

impl ThreadView {
    pub(super) fn focus_effort(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            "enter" | "space" if levels.len() > 1 => self.choose_effort(levels[index], cx),
            "up" | "down" | "home" | "end" if levels.len() > 1 => {
                let next = match key {
                    "up" => index.saturating_sub(1),
                    "down" => (index + 1).min(levels.len() - 1),
                    "home" => 0,
                    _ => levels.len() - 1,
                };
                self.effort_highlight = Some(levels[next]);
            }
            letter if levels.len() > 1 && letter.len() == 1 => {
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
            .gap(theme.spacing(DynamicSpacing::Base06))
            .px(theme.spacing(DynamicSpacing::Base08))
            .h(PICKER_QUERY_HEIGHT)
            .border_b_1()
            .border_color(theme.border_variant)
            .child(Label::new("Effort").render(theme))
            .child(
                Label::new(thread.model_label())
                    .size(LabelSize::Small)
                    .color(LabelColor::Muted)
                    .render(theme)
                    .truncate_text(),
            );
        let rows = div()
            .id("effort-levels")
            .role(gpui::Role::RadioGroup)
            .aria_label("Thinking level")
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(theme.spacing(DynamicSpacing::Base04))
            .when(levels.len() < 2, |rows| {
                rows.child(
                    div()
                        .px(theme.spacing(DynamicSpacing::Base08))
                        .py(theme.spacing(DynamicSpacing::Base06))
                        .text_size(LabelSize::Default.rems())
                        .text_color(theme.text_muted)
                        .child(match levels.as_slice() {
                            [level] if *level != ThinkingLevel::Off => effort_label(*level),
                            _ if thread.model_identity().is_none() => "Loading model…",
                            _ => "No effort levels",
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
            .bg(theme.panel_background)
            .border_color(theme.border_variant)
            .map(|column| {
                if stacked {
                    column.w_full().flex_1().border_t_1()
                } else {
                    column.w(PICKER_EFFORT_WIDTH).flex_none().border_l_1()
                }
            })
            .on_key_down(cx.listener(Self::effort_key))
            .child(header)
            .child(rows)
    }

    pub(super) fn render_model_menu(
        &self,
        picker: &Entity<ModelPicker>,
        window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let viewport = window.viewport_size();
        let stacked = viewport.width < px(640.);
        let spacing = |size| theme.spacing(size);
        let margin = spacing(DynamicSpacing::Base08).to_pixels(window.rem_size());
        let available = (viewport.height - title_bar_height(window) - margin * 2.).max(px(0.));
        let height = PICKER_MAX_HEIGHT
            .to_pixels(window.rem_size())
            .min(available);
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(stacked, |body| body.flex_col())
            .child(picker.clone())
            .child(self.effort_column(stacked, theme, window, cx));
        let card = picker::surface(theme, window)
            .id("model-menu")
            .debug_selector(|| "model-menu".into())
            .role(gpui::Role::Dialog)
            .aria_label("Model picker")
            .occlude()
            .overflow_hidden()
            .h(height)
            .on_mouse_down_out(
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.dismiss_menu(window, cx)),
            )
            .child(body);
        composer_popup(card, Anchor::BottomRight, margin)
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::engine::SessionInfo;
    use crate::store::ThreadState;
    use micro_models::Catalog;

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
                        auto_compact_at: None,
                        thinking: ThinkingLevel::High,
                        thinking_levels: vec![
                            ThinkingLevel::High,
                            ThinkingLevel::Max,
                            ThinkingLevel::Ultra,
                        ],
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

        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                let catalog = Catalog::bundled();
                let model = catalog.get("openrouter", "x-ai/grok-4.7").unwrap();
                let info = thread.info.as_mut().unwrap();
                info.provider.clone_from(&model.provider);
                info.model_id.clone_from(&model.id);
                info.model_name.clone_from(&model.name);
                info.thinking_levels = model.thinking_levels();
                cx.emit(ThreadEvent::Updated);
            });
        });
        cx.run_until_parked();
        for id in [
            "effort-level-low",
            "effort-level-medium",
            "effort-level-high",
            "effort-level-xhigh",
        ] {
            assert!(cx.debug_bounds(id).is_some());
        }
        for id in [
            "effort-level-off",
            "effort-level-minimal",
            "effort-level-max",
            "effort-level-ultra",
        ] {
            assert!(cx.debug_bounds(id).is_none());
        }
    }
}
