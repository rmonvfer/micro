use std::time::{Duration, Instant};

use gpui::{App, Window};
use objc2_app_kit::NSWorkspace;

pub(super) fn sync_system_motion(cx: &mut App) {
    cx.set_reduce_motion(NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion());
}

/// A panel's normalized open extent. Changing direction continues from the currently painted extent.
#[derive(Clone, Copy, Default)]
pub(super) struct PanelMotion {
    start: Option<Instant>,
    from: f32,
    target: Option<bool>,
    duration: Duration,
    ease: Easing,
}

#[derive(Clone, Copy, Default)]
pub(super) enum Easing {
    #[default]
    Out,
    InOut,
}

impl PanelMotion {
    pub(super) fn ease_in_out() -> Self {
        Self {
            ease: Easing::InOut,
            ..Self::default()
        }
    }

    pub(super) fn frame(&mut self, open: bool, duration_ms: u16, window: &Window, cx: &App) -> f32 {
        self.frame_with_easing(open, duration_ms, self.ease, window, cx)
    }

    pub(super) fn frame_with_easing(
        &mut self,
        open: bool,
        duration_ms: u16,
        easing: Easing,
        window: &Window,
        cx: &App,
    ) -> f32 {
        let changed = self.target != Some(open);
        let value = self.sample(open, duration_ms, cx.background_executor().now());
        if changed {
            self.ease = easing;
        }
        if self.start.is_some() {
            window.request_animation_frame();
        }
        value
    }

    pub(super) fn running(&self) -> bool {
        self.start.is_some()
    }

    pub(super) fn remaining_close_fraction(&self, extent: f32) -> f32 {
        if self.from > 0. {
            (extent / self.from).clamp(0., 1.)
        } else {
            0.
        }
    }

    fn sample(&mut self, open: bool, duration_ms: u16, now: Instant) -> f32 {
        let target = u8::from(open) as f32;
        if duration_ms == 0 || self.target.is_none() {
            self.start = None;
            self.target = Some(open);
            return target;
        }
        let previous = u8::from(self.target.unwrap_or(open)) as f32;
        let value = match self.start {
            Some(start) if now.duration_since(start) < self.duration => {
                let t = now.duration_since(start).as_secs_f32() / self.duration.as_secs_f32();
                self.from + (previous - self.from) * self.ease.sample(t)
            }
            _ => {
                self.start = None;
                previous
            }
        };
        if open != self.target.unwrap_or(open) {
            self.from = value;
            self.target = Some(open);
            self.start = Some(now);
            self.duration =
                Duration::from_millis(duration_ms.into()).mul_f32((value - target).abs());
        }
        value
    }
}

impl Easing {
    /// CSS ease-out (0, 0, 0.2, 1) and ease-in-out (0.4, 0, 0.2, 1).
    fn sample(self, x: f32) -> f32 {
        let control_x = match self {
            Self::Out => 0.,
            Self::InOut => 0.4,
        };
        let (mut low, mut high) = (0., 1.);
        for _ in 0..15 {
            let t = (low + high) / 2.;
            let u = 1. - t;
            let position = 3. * u * u * t * control_x + (0.6 * u + t) * t * t;
            if position < x {
                low = t;
            } else {
                high = t;
            }
        }
        let t = (low + high) / 2.;
        (3. - 2. * t) * t * t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_frame_is_settled_and_reversing_keeps_the_painted_extent() {
        let start = Instant::now();
        let mut motion = PanelMotion::default();
        assert_eq!(motion.sample(false, 200, start), 0.);
        assert_eq!(motion.sample(true, 200, start), 0.);
        let middle = start + Duration::from_millis(100);
        let value = motion.sample(true, 200, middle);
        assert!((value - 0.8392).abs() < 0.001);
        assert_eq!(motion.sample(false, 200, middle), value);
        assert!(motion.sample(false, 200, middle + Duration::from_millis(20)) < value);
        assert_eq!(
            motion.sample(false, 200, middle + Duration::from_millis(200)),
            0.
        );
    }

    #[test]
    fn suppressed_motion_stops_and_does_not_resume_a_stale_transition() {
        let start = Instant::now();
        let mut motion = PanelMotion::default();
        assert_eq!(motion.sample(true, 200, start), 1.);
        motion.sample(false, 200, start);
        assert_eq!(motion.sample(false, 0, start), 0.);
        assert_eq!(motion.sample(false, 200, start), 0.);
        assert!(motion.start.is_none());
    }
}

#[cfg(test)]
pub(crate) fn settle_panels(cx: &mut gpui::VisualTestContext) {
    let duration =
        cx.update(|_, app| crate::settings::SettingsStore::get(app).panel_animation_duration_ms);
    cx.executor()
        .advance_clock(Duration::from_millis(duration.into()));
    cx.update(|window, app| window.simulate_next_frame(app));
    cx.run_until_parked();
}

#[cfg(test)]
mod workspace_tests {
    use super::*;
    use crate::{
        automations, bind_keys, engine, settings::SettingsStore, theme, workspace::Workspace,
    };
    use gpui::{px, TestAppContext};

    fn advance(cx: &mut gpui::VisualTestContext, milliseconds: u64) {
        cx.executor()
            .advance_clock(Duration::from_millis(milliseconds));
        cx.update(|window, app| {
            window.simulate_next_frame(app);
        });
        cx.run_until_parked();
    }

    fn test_app() -> (tempfile::TempDir, TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let sessions = micro_session::SessionStore::new(directory.path().join("sessions"));
        let app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| settings.panel_animation_duration_ms = 200);
            theme::init(cx);
            automations::init(cx);
            engine::init(sessions, cx);
            bind_keys(cx);
        });
        (directory, app)
    }

    #[test]
    fn native_sidebar_reverses_at_its_current_width_and_respects_reduced_motion() {
        let (_directory, mut app) = test_app();
        let (_, cx) = app.add_window_view(Workspace::new);
        let width = cx.debug_bounds("sidebar-drawer").unwrap().size.width;
        cx.simulate_keystrokes("cmd-b");
        advance(cx, 100);
        let closing = cx.debug_bounds("sidebar-drawer").unwrap().size.width;
        assert!(
            closing > width * 0.15 && closing < width * 0.17,
            "{closing:?} of {width:?}"
        );
        cx.simulate_keystrokes("cmd-b");
        let reversing = cx.debug_bounds("sidebar-drawer").unwrap().size.width;
        assert_eq!(closing, reversing);
        advance(cx, 200);
        assert_eq!(cx.debug_bounds("sidebar-drawer").unwrap().size.width, width);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        cx.simulate_keystrokes("cmd-b");
        assert!(cx.debug_bounds("sidebar-drawer").is_none());
    }

    #[test]
    fn dock_controls_keep_their_anchors_as_the_drawer_opens_and_resizes() {
        let (_directory, mut app) = test_app();
        let (_, cx) = app.add_window_view(Workspace::new);
        cx.simulate_resize(gpui::size(px(1240.), px(820.)));
        let panel_toggle = cx.debug_bounds("toggle-panel").unwrap();
        let terminal_toggle = cx.debug_bounds("toggle-terminal").unwrap();
        let closed_details = cx.debug_bounds("toggle-thread-details").unwrap();
        assert!(cx.debug_bounds("maximize-surface").is_none());
        cx.simulate_click(panel_toggle.center(), gpui::Modifiers::default());
        for elapsed in [70, 130] {
            advance(cx, elapsed);
            let header = cx.debug_bounds("chat-header").unwrap();
            let details = cx.debug_bounds("toggle-thread-details").unwrap();
            assert_eq!(details.right(), header.right() - px(12.));
            assert_eq!(cx.debug_bounds("toggle-panel").unwrap(), panel_toggle);
            assert_eq!(cx.debug_bounds("toggle-terminal").unwrap(), terminal_toggle);
            assert_eq!(cx.debug_bounds("maximize-surface").unwrap(), closed_details);
        }
        let drawer = cx.debug_bounds("surface-drawer").unwrap();
        let grip = gpui::point(drawer.left() + px(2.), drawer.center().y);
        let destination = gpui::point(grip.x + px(60.), grip.y);
        cx.simulate_mouse_down(grip, gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_move(
            destination,
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        cx.simulate_mouse_up(
            destination,
            gpui::MouseButton::Left,
            gpui::Modifiers::default(),
        );
        let resized = cx.debug_bounds("surface-drawer").unwrap();
        assert!(resized.left() > drawer.left() + px(50.));
        let details = cx.debug_bounds("toggle-thread-details").unwrap();
        assert_eq!(details.right(), resized.left() - px(12.));
        assert_eq!(cx.debug_bounds("toggle-panel").unwrap(), panel_toggle);
        cx.simulate_click(details.center(), gpui::Modifiers::default());
        advance(cx, 200);
        let card = cx.debug_bounds("thread-details-card").unwrap();
        assert_eq!(card.right(), details.right());
        assert!(card.top() >= cx.debug_bounds("chat-header").unwrap().bottom());
        cx.simulate_keystrokes("escape");
        advance(cx, 200);

        cx.simulate_click(closed_details.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("chat-header").is_none());
        assert!(cx.debug_bounds("toggle-thread-details").is_none());
        assert_eq!(cx.debug_bounds("toggle-panel").unwrap(), panel_toggle);
        cx.simulate_click(closed_details.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("chat-header").is_some());
        let open_details = cx.debug_bounds("toggle-thread-details").unwrap();
        cx.simulate_click(panel_toggle.center(), gpui::Modifiers::default());
        let settled_details = cx.debug_bounds("toggle-thread-details").unwrap();
        assert!((settled_details.origin.x - open_details.origin.x).abs() <= px(0.5));
        assert!((settled_details.origin.y - open_details.origin.y).abs() <= px(0.5));
        assert_eq!(settled_details.size, open_details.size);
        advance(cx, 100);
        let returning = cx.debug_bounds("toggle-thread-details").unwrap();
        assert!(returning.left() > open_details.left() && returning.left() < closed_details.left());
        assert_eq!(cx.debug_bounds("toggle-panel").unwrap(), panel_toggle);
        advance(cx, 100);
        assert_eq!(
            cx.debug_bounds("toggle-thread-details").unwrap(),
            closed_details
        );
    }

    #[test]
    fn dock_resize_targets_straddle_the_edges_and_double_click_resets_width() {
        let (_directory, mut app) = test_app();
        let (_, cx) = app.add_window_view(Workspace::new);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        cx.simulate_resize(gpui::size(px(1440.), px(820.)));
        cx.simulate_keystrokes("cmd-alt-b");
        assert_eq!(cx.debug_bounds("chat-header").unwrap().size.height, px(34.));
        let rem = cx.update(|window, _| window.rem_size());
        assert_eq!(
            cx.debug_bounds("sidebar-header").unwrap().size.height,
            rem * (34. / 16.)
        );
        assert_eq!(
            cx.debug_bounds("sidebar-footer").unwrap().size.height,
            rem * (36. / 16.)
        );

        for (handle, panel, left_dock) in [
            ("resize-sidebar", "sidebar-drawer", true),
            ("resize-diff", "surface-drawer", false),
        ] {
            let drawer = cx.debug_bounds(panel).unwrap();
            let grip = cx.debug_bounds(handle).unwrap();
            assert_eq!(grip.size.width, px(6.));
            assert_eq!(
                grip.center().x,
                if left_dock {
                    drawer.right()
                } else {
                    drawer.left()
                }
            );

            let start = grip.center() + gpui::point(px(if left_dock { 2. } else { -2. }), px(0.));
            let end = start + gpui::point(px(if left_dock { 50. } else { 60. }), px(0.));
            let modifiers = gpui::Modifiers::default();
            let button = gpui::MouseButton::Left;
            cx.simulate_mouse_down(start, button, modifiers);
            cx.simulate_mouse_move(end, button, modifiers);
            cx.simulate_mouse_up(end, button, modifiers);
            assert_ne!(
                cx.debug_bounds(panel).unwrap().size.width,
                drawer.size.width
            );

            let position = cx.debug_bounds(handle).unwrap().center();
            cx.simulate_event(gpui::MouseDownEvent {
                position,
                modifiers,
                button,
                click_count: 2,
                first_mouse: false,
            });
            cx.simulate_mouse_up(position, button, modifiers);
            assert_eq!(
                cx.debug_bounds(panel).unwrap().size.width,
                drawer.size.width
            );
        }
    }

    #[test]
    fn narrow_panel_owns_its_header_and_dismisses_back_to_the_same_chat() {
        let (_directory, mut app) = test_app();
        let (_, cx) = app.add_window_view(Workspace::new);
        for (window_width, sheet_width) in [(980., 411.6), (760., 384.), (640., 384.)] {
            cx.simulate_resize(gpui::size(px(window_width), px(730.)));
            let panel = cx.debug_bounds("toggle-panel").unwrap();
            let header = cx.debug_bounds("chat-header").unwrap();
            cx.simulate_click(panel.center(), gpui::Modifiers::default());
            if window_width == 980. {
                advance(cx, 100);
                let offset = cx.debug_bounds("surface-drawer").unwrap().right() - px(window_width);
                assert!(offset >= px(6.) && offset <= px(8.), "{offset:?}");
                cx.update(|_, cx| cx.set_reduce_motion(true));
                cx.run_until_parked();
            }
            let sheet = cx.debug_bounds("surface-drawer").unwrap();
            assert!((sheet.size.width - px(sheet_width)).abs() < px(1.));
            assert_eq!(sheet.right(), px(window_width));
            let chat = cx.debug_bounds("chat-header").unwrap();
            assert_eq!(chat.right(), sheet.left());
            assert_eq!(chat.top(), header.top());
            assert_eq!(sheet.top(), chat.top());
            let details = cx.debug_bounds("toggle-thread-details").unwrap();
            assert_eq!(details.top(), panel.top());
            assert_eq!(details.right(), sheet.left() - px(12.));
            if window_width == 760. {
                cx.simulate_click(details.center(), gpui::Modifiers::default());
                assert!(cx.debug_bounds("thread-details-popover").is_some());
                cx.simulate_keystrokes("escape");
                assert!(cx.debug_bounds("thread-details-popover").is_none());
                cx.simulate_event(gpui::KeyDownEvent {
                    keystroke: gpui::Keystroke::parse("escape").unwrap(),
                    is_held: true,
                    prefer_character_input: false,
                });
                assert!(cx.debug_bounds("right-panel-backdrop").is_some());
                cx.simulate_keystrokes("space");
                cx.simulate_event(gpui::KeyUpEvent {
                    keystroke: gpui::Keystroke::parse("space").unwrap(),
                });
                assert!(cx.debug_bounds("thread-details-popover").is_some());
                cx.simulate_keystrokes("escape");
                cx.simulate_keystrokes("escape");
            } else {
                cx.simulate_click(
                    gpui::point(sheet.left() - px(4.), px(110.)),
                    gpui::Modifiers::default(),
                );
            }
            assert!(cx.debug_bounds("right-panel-backdrop").is_none());
            assert_eq!(cx.debug_bounds("toggle-panel").unwrap(), panel);
        }
    }

    #[test]
    fn open_panel_moves_between_its_tab_header_and_the_window_controls_on_resize() {
        let (_directory, mut app) = test_app();
        let (_, cx) = app.add_window_view(Workspace::new);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        cx.simulate_resize(gpui::size(px(1120.), px(750.)));
        cx.simulate_keystrokes("cmd-alt-b");
        let dock_button = cx.debug_bounds("toggle-panel").unwrap();
        cx.simulate_resize(gpui::size(px(980.), px(750.)));
        assert!(cx.debug_bounds("right-panel-backdrop").is_some());
        let maximize = cx.debug_bounds("maximize-surface").unwrap();
        assert_eq!(maximize.top(), dock_button.top());
        cx.simulate_click(maximize.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("right-panel-backdrop").is_none());
        assert!(cx.debug_bounds("chat-header").is_none());
        assert_eq!(
            cx.debug_bounds("toggle-panel").unwrap().top(),
            dock_button.top()
        );
        cx.simulate_keystrokes("cmd-b");
        assert!(cx.debug_bounds("sidebar-drawer").is_none());
        let chrome = cx.debug_bounds("sidebar-titlebar").unwrap();
        assert_eq!(chrome.left(), px(0.));
        assert!(chrome.right() >= theme::TRAFFIC_LIGHT_PADDING + px(22.));
        let restore = cx.debug_bounds("maximize-surface").unwrap();
        cx.simulate_click(restore.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("right-panel-backdrop").is_some());
        cx.simulate_resize(gpui::size(px(1120.), px(750.)));
        assert!(cx.debug_bounds("right-panel-backdrop").is_none());
        assert_eq!(cx.debug_bounds("toggle-panel").unwrap(), dock_button);
        let header = cx.debug_bounds("chat-header").unwrap();
        assert_eq!(
            cx.debug_bounds("toggle-thread-details").unwrap().right(),
            header.right() - px(12.)
        );
    }

    #[test]
    fn right_panel_and_settings_retain_their_content_until_their_exit_finishes() {
        let (_directory, mut app) = test_app();
        let (_, cx) = app.add_window_view(Workspace::new);
        cx.simulate_keystrokes("cmd-alt-b");
        advance(cx, 200);
        let width = cx.debug_bounds("surface-drawer").unwrap().size.width;
        cx.simulate_keystrokes("cmd-alt-b");
        advance(cx, 100);
        let closing = cx.debug_bounds("surface-drawer").unwrap().size.width;
        assert!(closing > width * 0.15 && closing < width * 0.17);
        advance(cx, 100);
        assert!(cx.debug_bounds("surface-drawer").is_none());

        cx.simulate_keystrokes("cmd-,");
        let opening = cx.debug_bounds("settings-dialog").unwrap().size.width;
        advance(cx, 150);
        let full = cx.debug_bounds("settings-dialog").unwrap().size.width;
        assert!((opening / full - 0.985).abs() < 0.001);
        cx.simulate_keystrokes("escape");
        advance(cx, 75);
        let closing = cx.debug_bounds("settings-dialog").unwrap().size.width;
        assert!(closing > opening && closing < full);
        advance(cx, 125);
        assert!(cx.debug_bounds("settings-dialog").is_none());
    }
}
