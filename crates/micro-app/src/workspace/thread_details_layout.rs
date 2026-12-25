use gpui::{div, prelude::*, px, AnyElement, Context, MouseButton, Pixels, Window};

use super::Workspace;
use crate::{
    components::ChatLane,
    theme::{self, Elevation, Theme},
};

/// The reference card is 17.5 rem at a 16px root; Micro's default interface size is 14px.
pub(super) fn card_width(ui_font_size: f32) -> Pixels {
    px(280. * ui_font_size / 14.)
}
const GUTTER: Pixels = px(12.);
const CHAT_CLEARANCE: Pixels = ChatLane::DETAILS_CLEARANCE;
const CHAT_PADDING: Pixels = px(48.);
pub(super) fn inline_details_space(card_width: Pixels) -> Pixels {
    card_width + GUTTER + CHAT_CLEARANCE
}
const MIN_CHAT_WIDTH: Pixels = px(640.);
const POPUP_PADDING: Pixels = px(8.);
const POPUP_HEIGHT_CLEARANCE: Pixels = px(104.);

#[derive(Debug, PartialEq)]
struct DetailsPopupFrame {
    right: Pixels,
    top: Pixels,
    width: Pixels,
    max_height: Pixels,
}

impl DetailsPopupFrame {
    fn for_header(
        title_bar_height: Pixels,
        header_width: Pixels,
        card_width: Pixels,
        right_inset: Pixels,
        chat_height: Pixels,
        window_height: Pixels,
    ) -> Self {
        Self {
            right: right_inset + GUTTER,
            top: title_bar_height + POPUP_PADDING,
            width: card_width.min((header_width - 2. * GUTTER).max(px(0.))),
            max_height: (chat_height - 2. * POPUP_PADDING)
                .min(window_height - POPUP_HEIGHT_CLEARANCE)
                .max(px(0.)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DetailsPresentation {
    Inline,
    Popover,
}

impl DetailsPresentation {
    pub(super) fn for_canvas(width: Pixels, height: Pixels, card_width: Pixels) -> Self {
        if width >= card_width + GUTTER + CHAT_CLEARANCE + CHAT_PADDING + MIN_CHAT_WIDTH
            && height >= px(160.) + 2. * GUTTER
        {
            Self::Inline
        } else {
            Self::Popover
        }
    }
}

impl Workspace {
    pub(super) fn toggle_thread_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_open() {
            return;
        }
        let Some(thread) = self.active.as_ref() else {
            return;
        };
        let focused = std::mem::take(&mut self.focus_mode);
        match self.details_presentation {
            DetailsPresentation::Inline => {
                thread.update(cx, |thread, cx| {
                    thread.state.details_hidden = !focused && !thread.state.details_hidden;
                    cx.notify();
                });
                self.state_changed(cx);
            }
            DetailsPresentation::Popover => {
                if self.details_popover_open {
                    self.close_details_popover(window, cx);
                } else {
                    self.details_popover_open = true;
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn close_details_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.details_popover_open = false;
        window.focus(&self.details_trigger_focus, cx);
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn details_card(
        &mut self,
        canvas_height: Pixels,
        card_width: Pixels,
        header_width: Pixels,
        header_right_inset: Pixels,
        progress: f32,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inline = self.details_presentation == DetailsPresentation::Inline;
        let title_bar_height = theme::title_bar_height(window);
        let popup = DetailsPopupFrame::for_header(
            title_bar_height,
            header_width,
            card_width,
            header_right_inset,
            canvas_height,
            window.viewport_size().height,
        );
        let (width, height) = if inline {
            (card_width, (canvas_height - 2. * GUTTER).max(px(0.)))
        } else {
            (popup.width, popup.max_height)
        };
        let content =
            self.render_thread_details(height, !inline && self.details_popover_open, window, cx);
        let card = div()
            .id("thread-details-card")
            .debug_selector(|| "thread-details-card".into())
            .role(if inline {
                gpui::Role::Region
            } else {
                gpui::Role::Dialog
            })
            .aria_label("Thread details")
            .flex()
            .flex_col()
            .flex_none()
            .w(width * (0.98 + 0.02 * progress))
            .max_h(height)
            .rounded(theme::sizes::RADIUS_LG)
            .border_1()
            .border_color(theme.border_variant)
            .bg(theme.elevated_surface)
            .when(!inline, |card| {
                card.shadow(Elevation::ElevatedSurface.shadow(theme))
            })
            .overflow_hidden()
            .occlude()
            .child(content);
        if inline {
            return card.absolute().top(GUTTER).right(GUTTER).into_any_element();
        }
        div()
            .id("thread-details-popover")
            .debug_selector(|| "thread-details-popover".into())
            .opacity(progress)
            .absolute()
            .right(popup.right)
            .top(popup.top)
            .on_mouse_down_out(
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    if event.button == MouseButton::Left
                        && event.position.y >= title_bar_height
                        && !this
                            .thread_details
                            .as_ref()
                            .is_some_and(|(details, _)| details.read(cx).has_open_menu())
                    {
                        this.details_popover_open = false;
                        cx.notify();
                    }
                }),
            )
            .child(card)
            .when(!self.details_popover_open, |popover| {
                popover.child(div().absolute().inset_0().occlude())
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "dev-control")]
    use crate::{
        automations, bind_keys, engine, settings::SettingsStore, thread::ThreadEvent,
        transcript::Entry,
    };
    #[cfg(feature = "dev-control")]
    use gpui::{
        point, size, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    };

    #[cfg(feature = "dev-control")]
    #[test]
    fn native_chat_stays_centered_until_the_inline_details_card_needs_clearance() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
            bind_keys(cx);
            cx.set_reduce_motion(true);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        let thread = workspace.update(cx, |workspace, cx| {
            workspace.sidebar_open = false;
            let thread = workspace.active.clone().unwrap();
            thread.update(cx, |thread, cx| {
                thread.state.details_hidden = true;
                cx.notify();
            });
            cx.notify();
            thread
        });
        cx.simulate_resize(size(px(1900.), px(900.)));
        cx.run_until_parked();
        let centered = cx.debug_bounds("chat-composer-lane").unwrap();
        assert_eq!(centered.center().x, px(950.));
        assert_eq!(
            cx.debug_bounds("chat-draft-heading").unwrap().left(),
            centered.left()
        );
        cx.simulate_keystrokes("cmd-shift-b");
        cx.run_until_parked();
        let card = cx.debug_bounds("thread-details-card").unwrap();
        assert_eq!(card.right(), px(1888.));
        assert_eq!(cx.debug_bounds("chat-composer-lane").unwrap(), centered);

        cx.simulate_resize(size(px(1200.), px(900.)));
        cx.run_until_parked();
        let card = cx.debug_bounds("thread-details-card").unwrap();
        let composer = cx.debug_bounds("chat-composer-lane").unwrap();
        let heading = cx.debug_bounds("chat-draft-heading").unwrap();
        assert_eq!(card.left() - composer.right(), px(32.));
        assert_eq!(
            (heading.left(), heading.right()),
            (composer.left(), composer.right())
        );
        assert_eq!(composer.size.width, centered.size.width);

        thread.update(cx, |thread, cx| {
            thread.transcript.entries.push(Entry::User {
                timestamp: 0,
                text: "Check alignment".into(),
                files: Vec::new(),
                images: Vec::new(),
            });
            cx.emit(ThreadEvent::Updated);
        });
        cx.run_until_parked();
        let message = cx.debug_bounds("transcript-first-entry").unwrap();
        let viewport = cx.debug_bounds("transcript-viewport").unwrap();
        let lane = cx.debug_bounds("chat-composer-lane").unwrap();
        let editor = cx.debug_bounds("message-editor").unwrap();
        assert_eq!((editor.left(), editor.right()), (lane.left(), lane.right()));
        assert_eq!(lane.bottom(), viewport.bottom());
        assert!(editor.top() < viewport.bottom());
        assert!(lane.bottom() - editor.bottom() >= px(14.));
        let fade = cx.debug_bounds("transcript-top-fade").unwrap();
        assert_eq!(
            (message.left(), message.right()),
            (composer.left(), composer.right())
        );
        assert_eq!(viewport.size.width, px(1200.));
        assert_eq!(fade.right(), viewport.right() - px(6.));
        assert_eq!(fade.left(), viewport.left());

        cx.update(|_, cx| SettingsStore::update(cx, |settings| settings.ui_font_size = 18.));
        let card = cx.debug_bounds("thread-details-card").unwrap();
        assert_eq!(card.size.width, px(360.));
        assert_eq!(
            card.left() - cx.debug_bounds("transcript-first-entry").unwrap().right(),
            px(32.)
        );
        cx.simulate_resize(size(px(950.), px(900.)));
        assert!(cx.debug_bounds("thread-details-card").is_none());
        cx.simulate_keystrokes("cmd-shift-b");
        let popup = cx.debug_bounds("thread-details-card").unwrap();
        assert!(cx.debug_bounds("thread-details-popover").is_some());
        assert_eq!(popup.size.width, px(360.));
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn jump_to_latest_centers_in_the_transcript_with_workspace_panels() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
            bind_keys(cx);
            cx.set_reduce_motion(true);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        cx.simulate_resize(size(px(2000.), px(900.)));
        workspace.update(cx, |workspace, cx| {
            workspace.sidebar_open = false;
            workspace.active.as_ref().unwrap().update(cx, |thread, cx| {
                thread.state.details_hidden = true;
                thread.transcript.entries = (0..60)
                    .map(|timestamp| Entry::User {
                        timestamp,
                        text: format!("Message {timestamp}"),
                        files: Vec::new(),
                        images: Vec::new(),
                    })
                    .collect();
                cx.emit(ThreadEvent::Updated);
            });
            cx.notify();
        });
        cx.run_until_parked();
        let initial_viewport = cx.debug_bounds("transcript-viewport").unwrap();
        cx.simulate_event(ScrollEvent {
            position: initial_viewport.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(1100.))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();

        let initial_arrow = cx.debug_bounds("scroll-to-bottom").unwrap();
        assert!((initial_arrow.center().x - initial_viewport.center().x).abs() <= px(1.));
        cx.simulate_keystrokes("cmd-b cmd-alt-b");
        let viewport_with_drawers = cx.debug_bounds("transcript-viewport").unwrap();
        let arrow_with_drawers = cx.debug_bounds("scroll-to-bottom").unwrap();
        assert!(viewport_with_drawers.left() > initial_viewport.left());
        assert!(viewport_with_drawers.right() < initial_viewport.right());
        assert!((arrow_with_drawers.center().x - viewport_with_drawers.center().x).abs() <= px(1.));

        cx.simulate_keystrokes("cmd-shift-b");
        let viewport = cx.debug_bounds("transcript-viewport").unwrap();
        let card = cx.debug_bounds("thread-details-card").unwrap();
        assert!(cx.debug_bounds("thread-details-popover").is_none());
        let visible_right = card.left() - ChatLane::DETAILS_CLEARANCE;
        let expected = (viewport.left() + visible_right) / 2.;
        let jump = cx.debug_bounds("scroll-to-bottom").unwrap();
        assert!((jump.center().x - expected).abs() <= px(1.));
        assert!(jump.bottom() < cx.debug_bounds("message-editor").unwrap().top());

        cx.simulate_click(jump.center(), Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("scroll-to-bottom").is_none());
    }

    #[test]
    fn inline_card_requires_clearance_for_both_the_card_and_the_conversation() {
        assert_eq!(
            DetailsPresentation::for_canvas(px(1012.), px(184.), card_width(14.)),
            DetailsPresentation::Inline
        );
        assert_eq!(
            DetailsPresentation::for_canvas(px(1011.), px(500.), card_width(14.)),
            DetailsPresentation::Popover
        );
        assert_eq!(
            DetailsPresentation::for_canvas(px(1600.), px(183.), card_width(14.)),
            DetailsPresentation::Popover
        );
    }

    #[test]
    fn popover_aligns_to_the_chat_header_and_clears_a_docked_panel_and_terminal() {
        let docked = DetailsPopupFrame::for_header(
            px(34.),
            px(640.),
            card_width(14.),
            px(360.),
            px(400.),
            px(920.),
        );
        assert_eq!(docked.right, px(372.));
        assert_eq!(docked.width, px(280.));
        assert_eq!(docked.top, px(42.));
        assert_eq!(docked.max_height, px(384.));
        let narrow = DetailsPopupFrame::for_header(
            px(34.),
            px(258.),
            card_width(14.),
            px(0.),
            px(590.),
            px(630.),
        );
        assert_eq!(narrow.width, px(234.));
        assert_eq!(narrow.right, px(12.));
        assert_eq!(narrow.max_height, px(526.));
    }
}
