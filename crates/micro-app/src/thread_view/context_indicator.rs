use super::ThreadView;
use gpui::{
    canvas, div, point, prelude::*, px, relative, rems, App, ClickEvent, Context, Div, Entity,
    Hsla, KeyDownEvent, MouseDownEvent, Path, PathBuilder, Pixels, Point, Role, Stateful, Window,
};
use micro_types::Usage;
use std::f32::consts::TAU;

use crate::{
    components::{icon, tooltip, Button, ButtonStyle, UI_LABEL_LINE_HEIGHT},
    composer_menus,
    engine::CommandSource,
    theme::{self, ButtonSize, DynamicSpacing, IconSize, LabelSize, Theme},
    thread::{Thread, ThreadStatus},
    usage::format_tokens,
};

#[derive(Clone, Copy)]
pub(crate) struct ContextIndicator {
    usage: Usage,
    used: u64,
    capacity: u64,
}

fn ring_arc(center: Point<Pixels>, radius: Pixels, stroke: Pixels, fraction: f32) -> Option<Path> {
    if fraction <= 0. {
        return None;
    }
    let start = point(center.x, center.y - radius);
    let radii = point(radius, radius);
    let mut path = PathBuilder::stroke(stroke);
    path.move_to(start);
    if fraction > 0.5 {
        path.arc_to(
            radii,
            px(0.),
            false,
            true,
            point(center.x, center.y + radius),
        );
    }
    let end = if fraction >= 1. {
        start
    } else {
        let (sin, cos) = (fraction * TAU).sin_cos();
        point(center.x + radius * sin, center.y - radius * cos)
    };
    path.arc_to(radii, px(0.), false, true, end);
    if fraction >= 1. {
        path.close();
    }
    path.build().ok()
}

impl ContextIndicator {
    pub(crate) fn for_thread(thread: &Thread) -> Option<Self> {
        let info = thread.info.as_ref()?;
        let capacity = u64::from(info.context_window);
        if capacity == 0 {
            return None;
        }
        Some(Self {
            usage: thread.transcript.last_usage,
            used: thread.transcript.last_input_tokens()?,
            capacity,
        })
    }

    fn supports_compaction(thread: &Thread) -> bool {
        thread.state.delegated_by.is_none()
            && thread.info.as_ref().is_some_and(|info| {
                info.commands.iter().any(|command| {
                    command.name == "compact" && command.source == CommandSource::Micro
                })
            })
    }

    fn can_compact(thread: &Thread) -> bool {
        Self::supports_compaction(thread)
            && thread.status == ThreadStatus::Idle
            && !thread.is_running()
            && !thread.needs_answer()
            && thread.transcript.has_messages()
    }

    fn percent(self, tokens: u64) -> f64 {
        tokens as f64 / self.capacity as f64 * 100.
    }

    fn detail(self) -> String {
        format!(
            "{:.0}% used · {} of {} tokens in the last request",
            self.percent(self.used),
            self.used,
            self.capacity,
        )
    }

    fn categories(self, theme: &Theme) -> [(&'static str, u64, Hsla); 3] {
        [
            ("Uncached input", self.usage.input, theme.text_accent),
            ("Cache reads", self.usage.cache_read, theme.status.success),
            ("Cache writes", self.usage.cache_write, theme.status.warning),
        ]
    }

    fn track(self, theme: &Theme) -> Div {
        let mut available = self.capacity;
        div()
            .flex()
            .h(rems(0.25))
            .overflow_hidden()
            .rounded_full()
            .bg(theme.text_muted.opacity(0.18))
            .children(
                self.categories(theme)
                    .into_iter()
                    .filter_map(|(_, tokens, color)| {
                        let shown = tokens.min(available);
                        available -= shown;
                        (shown > 0).then(|| {
                            div()
                                .flex_none()
                                .h_full()
                                .w(relative(shown as f32 / self.capacity as f32))
                                .bg(color)
                        })
                    }),
            )
    }

    fn ring(self, theme: &Theme) -> Div {
        let progress = self.used.min(self.capacity) as f32 / self.capacity as f32;
        let track = theme.text_muted.opacity(0.35);
        let accent = theme.text_accent;
        div()
            .debug_selector(|| "composer-context-track".into())
            .size(IconSize::Medium.rems())
            .flex_none()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let stroke = rems(0.125).to_pixels(window.rem_size());
                        let radius = (bounds.size.width - stroke) / 2.;
                        let center = bounds.center();
                        if let Some(path) = ring_arc(center, radius, stroke, 1.) {
                            window.paint_path(path, track);
                        }
                        if let Some(path) = ring_arc(center, radius, stroke, progress) {
                            window.paint_path(path, accent);
                        }
                    },
                )
                .size_full(),
            )
    }

    pub(super) fn trigger(self, compact: bool, open: bool, theme: &Theme) -> Stateful<Div> {
        div()
            .id("context-indicator")
            .debug_selector(|| "composer-context-indicator".into())
            .role(Role::Button)
            .tab_index(0)
            .aria_label(format!("Context window · {}", self.detail()))
            .aria_expanded(open)
            .cursor_pointer()
            .h(ButtonSize::Default.rems())
            .px(theme.spacing(if compact {
                DynamicSpacing::Base04
            } else {
                DynamicSpacing::Base06
            }))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(theme::sizes::RADIUS_SM)
            .when(open, |indicator| indicator.bg(theme.ghost_element_active))
            .hover(|style| style.bg(theme.control_hover()))
            .focus_visible(|style| style.border_1().border_color(theme.border_focused))
            .when(!open, |indicator| indicator.tooltip(tooltip(self.detail())))
            .child(self.ring(theme))
    }

    fn panel(self, theme: &Theme) -> Div {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .text_size(LabelSize::Default.rems())
            .line_height(UI_LABEL_LINE_HEIGHT)
            .text_color(theme.text)
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Context"),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .child(div().child(format!("{:.0}% used", self.percent(self.used))))
                    .child(div().text_color(theme.text_muted).child(format!(
                        "{} / {}",
                        format_tokens(self.used),
                        format_tokens(self.capacity)
                    ))),
            )
            .child(
                self.track(theme)
                    .debug_selector(|| "context-popover-track".into())
                    .w_full(),
            )
            .child(self.breakdown(LabelSize::Default, theme))
    }

    fn breakdown(self, size: LabelSize, theme: &Theme) -> Div {
        let free = self.capacity.saturating_sub(self.used);
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .line_height(UI_LABEL_LINE_HEIGHT)
            .child(
                div()
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child("From the last model request"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .children(
                        self.categories(theme)
                            .into_iter()
                            .filter(|(_, tokens, _)| *tokens > 0)
                            .chain(std::iter::once((
                                "Free space",
                                free,
                                theme.text_muted.opacity(0.18),
                            )))
                            .map(|(label, tokens, color)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(theme.spacing(DynamicSpacing::Base08))
                                    .text_size(size.rems())
                                    .text_color(theme.text_muted)
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(rems(0.5))
                                            .rounded(theme::sizes::RADIUS_XS)
                                            .bg(color),
                                    )
                                    .child(div().flex_1().min_w_0().child(label))
                                    .child(div().flex_none().child(format_tokens(tokens)))
                                    .child(
                                        div()
                                            .flex_none()
                                            .min_w(rems(3.))
                                            .text_right()
                                            .text_color(theme.text)
                                            .child(format!("{:.1}%", self.percent(tokens))),
                                    )
                            }),
                    ),
            )
    }

    pub(crate) fn details_trigger(self, open: bool, theme: &Theme) -> Stateful<Div> {
        div()
            .id("details-context-meter")
            .group("details-context-meter")
            .debug_selector(|| "details-context-meter".into())
            .role(Role::Button)
            .tab_index(0)
            .aria_label(format!("Context window · {}", self.detail()))
            .aria_expanded(open)
            .cursor_pointer()
            .flex()
            .w_full()
            .h(ButtonSize::Default.rems())
            .px(theme.spacing(DynamicSpacing::Base08))
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .rounded(theme::sizes::RADIUS_SM)
            .text_size(LabelSize::Small.rems())
            .text_color(if open { theme.text } else { theme.text_muted })
            .hover(|style| style.text_color(theme.text_accent))
            .focus_visible(|style| style.text_color(theme.text_accent).underline())
            .when(!open, |row| row.tooltip(tooltip(self.detail())))
            .child(
                div()
                    .debug_selector(|| "details-context-label".into())
                    .flex_none()
                    .child("Context"),
            )
            .child(self.track(theme).flex_1().min_w_0())
            .child(div().flex_none().text_color(theme.text).child(format!(
                "{} / {}",
                format_tokens(self.used),
                format_tokens(self.capacity)
            )))
            .child(
                icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    IconSize::XSmall.rems(),
                    theme.text_muted,
                )
                .group_hover("details-context-meter", |style| {
                    style.text_color(theme.text_accent)
                }),
            )
    }

    pub(crate) fn details_breakdown(
        self,
        thread: &Entity<Thread>,
        theme: &Theme,
        cx: &App,
        on_compacted: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Div {
        div()
            .debug_selector(|| "details-context-breakdown".into())
            .flex()
            .flex_col()
            .min_w_0()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .px(theme.spacing(DynamicSpacing::Base08))
            .pt(theme.spacing(DynamicSpacing::Base08))
            .child(self.breakdown(LabelSize::Small, theme))
            .children(Self::compaction_controls(
                thread,
                LabelSize::Small,
                theme,
                cx,
                on_compacted,
            ))
    }

    fn popover(
        self,
        thread: &Entity<Thread>,
        window: &Window,
        theme: &Theme,
        cx: &App,
        on_compacted: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let margin = theme
            .spacing(DynamicSpacing::Base16)
            .to_pixels(window.rem_size());
        composer_menus::popover(theme)
            .id("context-popover")
            .debug_selector(|| "context-popover".into())
            .occlude()
            .w(rems(21.))
            .max_w((window.viewport_size().width - margin).max(px(0.)))
            .max_h(
                (window.viewport_size().height - theme::title_bar_height(window) - margin)
                    .max(px(0.)),
            )
            .overflow_y_scroll()
            .p(theme.spacing(DynamicSpacing::Base12))
            .child(self.panel(theme))
            .children(
                Self::compaction_controls(thread, LabelSize::Default, theme, cx, on_compacted)
                    .map(|controls| controls.mt(theme.spacing(DynamicSpacing::Base12))),
            )
    }

    fn compaction_controls(
        thread: &Entity<Thread>,
        size: LabelSize,
        theme: &Theme,
        cx: &App,
        on_compacted: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Option<Div> {
        let current = thread.read(cx);
        if !Self::supports_compaction(current) {
            return None;
        }
        let auto_compact_at = current.info.as_ref().and_then(|info| info.auto_compact_at);
        let can_compact = Self::can_compact(current);
        let thread = thread.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .pt(theme.spacing(DynamicSpacing::Base08))
                .gap(theme.spacing(DynamicSpacing::Base08))
                .border_t_1()
                .border_color(theme.border_variant)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .gap_x(theme.spacing(DynamicSpacing::Base08))
                        .text_size(size.rems())
                        .line_height(UI_LABEL_LINE_HEIGHT)
                        .text_color(theme.text_muted)
                        .child("Auto-compact at")
                        .child(auto_compact_at.map_or_else(
                            || "Off".to_owned(),
                            |tokens| format!("{} tokens", format_tokens(tokens as u64)),
                        )),
                )
                .child(
                    Button::new("compact-session", "Compact session")
                        .style(ButtonStyle::Filled)
                        .disabled(!can_compact)
                        .on_click(move |event, window, cx| {
                            let compacted = thread.update(cx, |thread, cx| {
                                if !Self::can_compact(thread) {
                                    return false;
                                }
                                thread.run_command("/compact".into(), cx);
                                true
                            });
                            if compacted {
                                on_compacted(event, window, cx);
                            }
                        })
                        .render(theme)
                        .self_end()
                        .debug_selector(|| "context-compact-session".into()),
                ),
        )
    }
}

impl ThreadView {
    pub(super) fn render_context_panel(
        &self,
        meter: ContextIndicator,
        window: &Window,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        meter
            .popover(
                &self.thread,
                window,
                theme,
                cx,
                cx.listener(|this, _: &ClickEvent, window, cx| this.close_menu(window, cx)),
            )
            .track_focus(&self.context_focus)
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.dismiss_menu(window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close_menu(window, cx);
                    cx.stop_propagation();
                }
            }))
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{
        engine::{self, Command, SessionInfo, SlashCommand},
        settings::SettingsStore,
        store::ThreadState,
        thread::{Thread, ThreadEvent},
        thread_view::ThreadView,
        transcript::Entry,
    };
    use gpui::{size, Modifiers, TestAppContext};
    use micro_types::ThinkingLevel;

    fn session_info(commands: Vec<SlashCommand>) -> SessionInfo {
        SessionInfo {
            id: "session".into(),
            provider: "test".into(),
            model_id: "test-model".into(),
            model_name: "Test model".into(),
            context_window: 128_000,
            auto_compact_at: Some(110_000),
            thinking: ThinkingLevel::Off,
            thinking_levels: vec![ThinkingLevel::Off],
            commands,
        }
    }

    #[test]
    fn ring_draws_partial_and_full_context_usage() {
        let center = point(px(8.), px(8.));
        let arc = |fraction| ring_arc(center, px(7.), px(2.), fraction);
        assert!(arc(0.).is_none());
        for fraction in [0.01, 0.25, 0.5, 0.75, 0.99, 1.] {
            assert!(arc(fraction).is_some(), "ring for {fraction}");
        }
    }

    #[test]
    fn context_popover_runs_the_compact_command_and_preserves_the_draft() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Context", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            ThreadView::new(thread, window, cx)
        });
        cx.simulate_resize(size(px(240.), px(480.)));
        let mut commands = cx.update(|_, cx| {
            let thread = view.read(cx).thread.clone();
            let commands = thread.update(cx, Thread::test_start_follow_up_turn);
            thread.update(cx, |thread, cx| {
                thread.status = ThreadStatus::Idle;
                thread.info = Some(session_info(Vec::new()));
                thread.transcript.last_usage = Usage {
                    input: 12_000,
                    cache_read: 72_000,
                    cache_write: 20_000,
                    output: 4_000,
                };
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: "Previous prompt".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                });
                cx.emit(ThreadEvent::Updated);
            });
            view.update(cx, |view, cx| {
                view.set_canvas_width(px(240.), false, cx);
                view.side_question_test_draft("Draft prompt", None, cx);
            });
            commands
        });
        cx.run_until_parked();
        let meter = cx.debug_bounds("composer-context-indicator").unwrap();
        cx.simulate_click(meter.center(), Modifiers::default());
        let popover = cx.debug_bounds("context-popover").unwrap();
        assert!(popover.top() >= px(34.));
        assert!(popover.left() >= px(0.));
        assert!(popover.right() <= px(240.));
        assert!(popover.bottom() < meter.top());
        assert!(cx.debug_bounds("context-popover-track").is_some());
        assert!(cx.debug_bounds("context-compact-session").is_none());
        cx.simulate_keystrokes("escape");
        assert!(cx.debug_bounds("context-popover").is_none());

        cx.update(|_, cx| {
            let thread = view.read(cx).thread.clone();
            thread.update(cx, |thread, cx| {
                thread.info = Some(session_info(vec![SlashCommand {
                    name: "compact".into(),
                    argument: None,
                    description: "Compact the conversation".into(),
                    source: CommandSource::Micro,
                }]));
                cx.emit(ThreadEvent::Updated);
            });
        });
        let meter = cx.debug_bounds("composer-context-indicator").unwrap();
        cx.simulate_click(meter.center(), Modifiers::default());
        let button = cx.debug_bounds("context-compact-session").unwrap();
        cx.simulate_click(button.center(), Modifiers::default());
        assert!(matches!(commands.try_recv().unwrap(), Command::Slash(line) if line == "/compact"));
        assert!(commands.try_recv().is_err());
        assert!(cx.debug_bounds("context-popover").is_none());
        cx.update(|_, cx| {
            assert_eq!(view.read(cx).draft_text(cx), "Draft prompt");
        });
    }

    #[test]
    fn composer_keeps_left_controls_and_context_aligned_at_every_width() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Draft", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            ThreadView::new(thread, window, cx)
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("composer-context-indicator").is_none());
        cx.update(|_, cx| {
            let thread = view.read(cx).thread.clone();
            thread.update(cx, |thread, cx| {
                thread.info = Some(session_info(Vec::new()));
                thread.transcript.last_usage.input = 104_000;
                cx.emit(ThreadEvent::Updated);
            });
        });
        for width in [900., 380., 240.] {
            cx.simulate_resize(size(px(width), px(620.)));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx));
            });
            cx.run_until_parked();
            let meter = cx.debug_bounds("composer-context-indicator").unwrap();
            let track = cx.debug_bounds("composer-context-track").unwrap();
            assert_eq!(track.size.width, track.size.height);
            assert!((meter.center().x - track.center().x).abs() <= px(0.5));
            let model = cx.debug_bounds("composer-model").unwrap();
            let add = cx.debug_bounds("composer-add").unwrap();
            let send = cx.debug_bounds("composer-send-button").unwrap();
            assert_eq!(meter.size.height, model.size.height);
            for element in [track, model, add, send] {
                assert!((meter.center().y - element.center().y).abs() <= px(0.5));
            }
            let toolbar = cx.debug_bounds("composer-toolbar").unwrap();
            assert!(toolbar.left() <= add.left());
            assert!(add.right() <= meter.left());
            assert!(meter.right() <= model.left());
            assert!(model.right() <= send.left());
            assert!(send.right() <= toolbar.right());
        }
    }
}
