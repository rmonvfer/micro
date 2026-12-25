use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, Bounds, Hsla,
    Pixels,
};

pub(super) const FADE_HEIGHT: Pixels = px(24.);
const SCROLLBAR_WIDTH: Pixels = px(6.);
const MASK_STOPS: [(f32, f32); 7] = [
    (0., 0.),
    (0.10, 0.10),
    (0.24, 0.30),
    (0.42, 0.58),
    (0.62, 0.82),
    (0.82, 0.96),
    (1., 1.),
];

/// Compositing the chat canvas over the transcript produces the scroll mask on its opaque surface.
pub(super) fn topbar_scroll_fade(surface: Hsla) -> impl IntoElement {
    div()
        .debug_selector(|| "transcript-top-fade".into())
        .absolute()
        .top_0()
        .left_0()
        .right(SCROLLBAR_WIDTH)
        .h(FADE_HEIGHT)
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let ramp_height = FADE_HEIGHT + px(1.);
                    for (&(start, start_alpha), &(end, end_alpha)) in
                        MASK_STOPS.iter().zip(&MASK_STOPS[1..])
                    {
                        let band = Bounds::from_corners(
                            point(bounds.left(), bounds.top() + ramp_height * start),
                            point(bounds.right(), bounds.top() + ramp_height * end),
                        );
                        window.paint_quad(fill(
                            band,
                            linear_gradient(
                                180.,
                                linear_color_stop(surface.opacity(1. - start_alpha), 0.),
                                linear_color_stop(surface.opacity(1. - end_alpha), 1.),
                            ),
                        ));
                    }
                },
            )
            .size_full(),
        )
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{
        engine,
        settings::SettingsStore,
        store::ThreadState,
        theme,
        thread::{Thread, ThreadEvent, ThreadStatus},
        thread_view::ThreadView,
        transcript::Entry,
    };
    use gpui::{size, ListOffset, Modifiers, ScrollDelta, ScrollEvent, TestAppContext, TouchPhase};

    #[test]
    fn native_transcript_scrolls_through_the_top_fade_and_keeps_banners_clear() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Scroll", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            ThreadView::new(thread, window, cx)
        });
        cx.simulate_resize(size(px(820.), px(600.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("transcript-top-fade").is_none());
        let thread = view.read_with(cx, |view, _| view.thread.clone());
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;
                thread.transcript.entries = (0..60)
                    .map(|i| Entry::User {
                        timestamp: 0,
                        text: format!("Message {i}"),
                        files: Vec::new(),
                        images: Vec::new(),
                    })
                    .collect();
                cx.emit(ThreadEvent::Updated);
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.list.scroll_to(ListOffset::default());
                cx.notify();
            })
        });
        cx.run_until_parked();
        let viewport = cx.debug_bounds("transcript-viewport").unwrap();
        let mask = cx.debug_bounds("transcript-top-fade").unwrap();
        assert_eq!(mask.top(), viewport.top());
        assert_eq!(mask.size.height, FADE_HEIGHT);
        assert_eq!(mask.right(), viewport.right() - SCROLLBAR_WIDTH);
        let first = cx.debug_bounds("transcript-first-entry").unwrap();
        assert_eq!(first.top(), mask.bottom());
        cx.simulate_event(ScrollEvent {
            position: mask.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-16.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        let first = cx.debug_bounds("transcript-first-entry").unwrap();
        assert!(
            mask.top() < first.top() && first.top() < mask.bottom(),
            "{first:?} vs {mask:?}"
        );
        assert_eq!(cx.debug_bounds("transcript-top-fade").unwrap(), mask);
        cx.update(|_, cx| {
            thread.update(cx, |thread, cx| {
                thread.show_error("Disconnected".into(), cx)
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("transcript-top-fade").is_none());
        cx.update(|_, cx| thread.update(cx, |thread, cx| thread.dismiss_failure(cx)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("transcript-top-fade").is_some());
    }
}
