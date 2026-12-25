use gpui::{div, prelude::*, px, relative, AnyElement, Role};

use super::composer_controls::toolbar_control_height;
use crate::{
    components::tooltip,
    theme::{self, Theme},
};

pub(super) struct ContextIndicator {
    pub used: u64,
    pub capacity: u64,
}

impl ContextIndicator {
    pub(super) fn render(self, compact: bool, theme: &Theme) -> AnyElement {
        let fraction = (self.used as f32 / self.capacity as f32).min(1.);
        let percent = (fraction * 100.).round() as u32;
        let bar_color = match percent {
            90.. => theme.status.error,
            80.. => theme.status.warning,
            _ => theme.text_muted,
        };
        let percent_label = format!("{percent}%");
        let detail = format!(
            "{percent}% used · {} of {} tokens",
            self.used, self.capacity,
        );
        div()
            .id("context-indicator")
            .debug_selector(|| "composer-context-indicator".into())
            .role(Role::Meter)
            .aria_label("Context window")
            .aria_value(detail.clone())
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .aria_numeric_value(f64::from(percent))
            .h(toolbar_control_height(compact))
            .px(px(if compact { 4. } else { 6. }))
            .gap(px(5.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(theme::RADIUS_MD)
            .hover(|style| style.bg(theme.control_hover()))
            .tooltip(tooltip(format!("Context window\n{detail}")))
            .child(
                div()
                    .debug_selector(|| "composer-context-track".into())
                    .w(px(if compact { 20. } else { 28. }))
                    .h(px(3.))
                    .overflow_hidden()
                    .rounded_full()
                    .bg(theme.text_muted.opacity(0.25))
                    .when(fraction > 0., |bar| {
                        bar.child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .min_w(px(1.))
                                .rounded_full()
                                .bg(bar_color),
                        )
                    }),
            )
            .when(!compact, |indicator| {
                indicator.child(
                    div()
                        .debug_selector(|| "composer-context-percent".into())
                        .w(px(29.))
                        .text_right()
                        .text_size(theme::TEXT_SMALL)
                        .line_height(px(16.))
                        .text_color(bar_color)
                        .child(percent_label),
                )
            })
            .into_any_element()
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{
        engine::{self, SessionInfo},
        settings::SettingsStore,
        store::ThreadState,
        thread::{Thread, ThreadEvent},
        thread_view::ThreadView,
    };
    use gpui::{size, TestAppContext};
    use micro_types::ThinkingLevel;

    #[test]
    fn context_meter_aligns_with_the_composer_at_both_widths() {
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
                thread.info = Some(SessionInfo {
                    id: "session".into(),
                    provider: "test".into(),
                    model_id: "test-model".into(),
                    model_name: "Test model".into(),
                    context_window: 128_000,
                    thinking: ThinkingLevel::Off,
                    thinking_levels: vec![ThinkingLevel::Off],
                    sandbox: "default".into(),
                    commands: Vec::new(),
                });
                thread.transcript.last_usage.input = 104_000;
                cx.emit(ThreadEvent::Updated);
            });
        });
        for (width, compact) in [(900., false), (380., true)] {
            cx.simulate_resize(size(px(width), px(620.)));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx));
            });
            cx.run_until_parked();
            let meter = cx.debug_bounds("composer-context-indicator").unwrap();
            let track = cx.debug_bounds("composer-context-track").unwrap();
            let model = cx.debug_bounds("composer-model").unwrap();
            let access = cx.debug_bounds("composer-access").unwrap();
            let send = cx.debug_bounds("composer-send-button").unwrap();
            assert_eq!(meter.size.height, model.size.height);
            for element in [track, model, access, send] {
                assert!((meter.center().y - element.center().y).abs() <= px(0.5));
            }
            assert!(meter.right() <= model.left());
            assert_eq!(
                cx.debug_bounds("composer-context-percent").is_none(),
                compact
            );
        }
    }
}
