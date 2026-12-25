mod preview;

use std::cell::Cell;

use gpui::{uniform_list, KeyDownEvent, ListOffset, Role, ScrollStrategy, UniformListScrollHandle};

use crate::{components::window_popover, theme::LabelSize};

use super::topbar_scroll_fade::SCROLLBAR_WIDTH;
use super::*;

const TICK_HEIGHT: Pixels = px(12.);
const RAIL_WIDTH: Pixels = px(16.);
const ACTIVE_WIDTH: Pixels = px(9.);
const PREVIEW_GAP: Pixels = px(8.);
const PREVIEW_REPLY_OFFSET: Pixels = px(46.);

#[derive(Clone, Copy)]
struct Turn {
    row: usize,
    entry: usize,
}

pub(super) struct Timeline {
    turns: Vec<Turn>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    jump: Option<usize>,
    visible_active: Cell<Option<usize>>,
    hovered: Option<(usize, Pixels)>,
    rail_hovered: bool,
}

impl Timeline {
    pub(super) fn new(rows: &[Row], entries: &[Entry], cx: &App) -> Self {
        let mut timeline = Self {
            turns: Vec::new(),
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            jump: None,
            visible_active: Cell::new(None),
            hovered: None,
            rail_hovered: false,
        };
        timeline.update(rows, entries);
        timeline
    }

    pub(super) fn update(&mut self, rows: &[Row], entries: &[Entry]) {
        self.turns.clear();
        self.turns
            .extend(rows.iter().enumerate().filter_map(|(row, item)| {
                let Row::Entry(entry) = *item else {
                    return None;
                };
                matches!(entries.get(entry), Some(Entry::User { .. }))
                    .then_some(Turn { row, entry })
            }));
    }

    pub(super) fn clear_jump(&mut self) {
        self.jump = None;
    }

    fn active(&self, list: &ListState) -> usize {
        if list.is_following_tail() {
            return self.turns.len() - 1;
        }
        if let Some(entry) = self.jump
            && let Ok(index) = self.turns.binary_search_by_key(&entry, |turn| turn.entry)
        {
            return index;
        }
        let row = list.logical_scroll_top().item_ix;
        self.turns
            .partition_point(|turn| turn.row <= row)
            .saturating_sub(1)
    }
}

fn timeline_count(text: String, id: &'static str, theme: &Theme) -> gpui::Div {
    div()
        .debug_selector(move || id.into())
        .flex()
        .flex_none()
        .justify_center()
        .items_center()
        .h(px(14.))
        .text_size(LabelSize::XSmall.rems())
        .text_color(theme.text_muted)
        .child(text)
}

fn prompt_label(text: &str) -> String {
    let line = text.lines().find(|line| !line.trim().is_empty());
    let Some(line) = line else {
        return "Attached files or images".into();
    };
    let mut chars = line.trim().chars();
    let mut label: String = chars.by_ref().take(48).collect();
    if chars.next().is_some() {
        label.push('…');
    }
    label
}

pub(super) fn reply_has_text(entry: &Entry) -> bool {
    matches!(entry, Entry::Assistant { .. })
        && entry
            .assistant_blocks()
            .iter()
            .any(|block| matches!(block, Block::Text(text) if !text.trim().is_empty()))
}

impl ThreadView {
    pub(super) fn update_new_message_count(&mut self, cx: &App) {
        let entries = &self.thread.read(cx).transcript.entries;
        let latest = entries.iter().rposition(reply_has_text);
        if self.list.is_following_tail() || latest < self.latest_reply {
            self.new_messages = 0;
        } else if latest > self.latest_reply {
            let start = self.latest_reply.map_or(0, |index| index + 1);
            self.new_messages = self.new_messages.saturating_add(
                entries[start..]
                    .iter()
                    .filter(|entry| reply_has_text(entry))
                    .count(),
            );
        }
        self.latest_reply = latest;
    }

    pub(super) fn render_timeline(
        &self,
        theme: &Theme,
        overlap: Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let timeline = &self.timeline;
        if timeline.turns.len() < 2 {
            return None;
        }
        let inset = self.lane.details_inset();
        let right = if inset > px(0.) {
            inset - (ChatLane::DETAILS_CLEARANCE + RAIL_WIDTH) / 2.
        } else {
            SCROLLBAR_WIDTH
        }
        .max(SCROLLBAR_WIDTH);
        let auto_hide = inset == px(0.) && self.lane.gutter < right + RAIL_WIDTH;
        let edge = if auto_hide { px(0.) } else { right };
        let rail = div()
            .id("timeline-rail")
            .debug_selector(|| "timeline-edge".into())
            .on_hover(cx.listener(|view, over: &bool, _, cx| {
                view.timeline.rail_hovered = *over;
                if !over {
                    view.timeline.hovered = None;
                }
                cx.notify();
            }))
            .absolute()
            .top(px(20.))
            .bottom(overlap + px(20.))
            .right(edge)
            .pr(right - edge)
            .w(RAIL_WIDTH + right - edge)
            .flex()
            .flex_col()
            .justify_center();
        // Keep the edge available to transcript scrolling until the rail is revealed.
        if auto_hide
            && !timeline.rail_hovered
            && !(timeline.focus.is_focused(window) && window.last_input_was_keyboard())
        {
            timeline.visible_active.set(None);
            return Some(
                rail.track_focus(&timeline.focus)
                    .tab_index(0)
                    .on_key_down(cx.listener(Self::timeline_key_down))
                    .into_any_element(),
            );
        }
        let active = timeline.active(&self.list);
        if timeline.visible_active.replace(Some(active)) != Some(active) {
            timeline
                .scroll
                .scroll_to_item(active, ScrollStrategy::Center);
        }
        let scroll = timeline.scroll.0.borrow().base_handle.clone();
        let previous_height = scroll.bounds().size.height;
        let owner = cx.weak_entity();
        let entries = &self.thread.read(cx).transcript.entries;
        let active_color = theme.text.opacity(0.85);
        let muted = theme.text_muted.opacity(0.30);
        let hover = theme.text;
        let focus = theme.text.opacity(0.08);
        let ticks = uniform_list(
            "timeline-visible-ticks",
            timeline.turns.len(),
            cx.processor(move |view, range: Range<usize>, _, cx| {
                let timeline = &view.timeline;
                let entries = &view.thread.read(cx).transcript.entries;
                range
                    .filter_map(|index| {
                        let turn = timeline.turns.get(index)?;
                        let Entry::User { text, .. } = entries.get(turn.entry)? else {
                            return None;
                        };
                        let selected = active == index;
                        let label = prompt_label(text);
                        let entry = turn.entry;
                        let hovered = timeline
                            .hovered
                            .is_some_and(|(entry, _)| entry == turn.entry);
                        let width = if selected || hovered {
                            ACTIVE_WIDTH
                        } else {
                            px(6.)
                        };
                        let color = if hovered {
                            hover
                        } else if selected {
                            active_color
                        } else {
                            muted
                        };
                        Some(
                            div()
                                .id(("timeline-tick", turn.entry))
                                .debug_selector(move || format!("timeline-tick-{index}"))
                                .role(Role::ListBoxOption)
                                .aria_label(format!("Message {}. {label}", index + 1))
                                .aria_selected(selected)
                                .when(selected, |tick| tick.aria_active_descendant())
                                .on_hover(cx.listener(move |view, hovering: &bool, window, cx| {
                                    if *hovering {
                                        view.timeline.hovered =
                                            Some((entry, window.mouse_position().y));
                                    } else if view
                                        .timeline
                                        .hovered
                                        .is_some_and(|(hovered, _)| hovered == entry)
                                    {
                                        view.timeline.hovered = None;
                                    } else {
                                        return;
                                    }
                                    cx.notify();
                                }))
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .w_full()
                                .h(TICK_HEIGHT)
                                .cursor_pointer()
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.timeline.hovered = None;
                                    window.focus(&view.timeline.focus, cx);
                                    view.jump_to_turn(index, cx);
                                }))
                                .child(
                                    div()
                                        .debug_selector(move || format!("timeline-mark-{index}"))
                                        .h(px(2.))
                                        .flex_none()
                                        .w(width)
                                        .rounded_full()
                                        .bg(color),
                                ),
                        )
                    })
                    .collect()
            }),
        )
        .w_full()
        .h_full()
        .track_scroll(&timeline.scroll);
        let hover_content = self.render_timeline_preview(right, RAIL_WIDTH, entries, theme);
        Some(
            rail.child(
                    div()
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .when(auto_hide, |stack| stack.bg(theme.editor_background.opacity(0.96)).rounded(theme::sizes::RADIUS_MD))
                        .on_children_prepainted(move |children, window, cx| {
                            let Some(bounds) = children.get(1) else {
                                return;
                            };
                            if bounds.size.height != previous_height {
                                let owner = owner.clone();
                                window.defer(cx, move |_, cx| {
                                    let _ = owner.update(cx, |view, cx| {
                                        view.timeline.visible_active.set(None);
                                        cx.notify();
                                    });
                                });
                            }
                        })
                        .child(
                            timeline_count("0".to_owned(), "timeline-first-count", theme)
                                .when(!timeline.rail_hovered, |count| count.invisible()),
                        )
                        .child(
                            div()
                                .id("thread-timeline")
                                .debug_selector(|| "thread-timeline".into())
                                .role(Role::ListBox)
                                .aria_label("Conversation timeline")
                                .aria_description("Use Up or Down to jump to a message. Home and End jump to the first and last messages.")
                                .track_focus(&timeline.focus)
                                .tab_index(0)
                                .focus_visible(move |style| style.bg(focus))
                                .on_key_down(cx.listener(Self::timeline_key_down))
                                .w_full()
                                .min_h_0()
                                .rounded_full()
                                .flex()
                                .flex_col()
                                .h(TICK_HEIGHT * timeline.turns.len() as f32)
                                .overflow_hidden()
                                .child(ticks),
                        )
                        .child(
                            timeline_count(
                                timeline.turns.len().to_string(),
                                "timeline-turn-count",
                                theme,
                            )
                            .when(!timeline.rail_hovered, |count| count.invisible()),
                        ),
                )
                .children(hover_content)
                .into_any_element(),
        )
    }

    fn render_timeline_preview(
        &self,
        right: Pixels,
        rail_width: Pixels,
        entries: &[Entry],
        theme: &Theme,
    ) -> Option<AnyElement> {
        let timeline = &self.timeline;
        let (entry, y) = timeline.hovered?;
        let index = timeline
            .turns
            .binary_search_by_key(&entry, |turn| turn.entry)
            .ok()?;
        let Entry::User { text, .. } = entries.get(entry)? else {
            return None;
        };
        let prompt = if text.trim().is_empty() {
            "Attached files or images"
        } else {
            text.as_str()
        };
        let end = timeline
            .turns
            .get(index + 1)
            .map_or(entries.len(), |turn| turn.entry);
        let reply = entries[entry + 1..end]
            .iter()
            .flat_map(Entry::assistant_blocks)
            .find_map(|block| match block {
                Block::Text(text) if !text.trim().is_empty() => Some(text.as_str()),
                _ => None,
            });
        let mut neighbors = [None; 3];
        let nearby = timeline.turns[index + 1..]
            .iter()
            .chain(timeline.turns[..index].iter().rev());
        for (slot, turn) in neighbors.iter_mut().zip(nearby) {
            if let Some(Entry::User { text, .. }) = entries.get(turn.entry) {
                *slot = Some(if text.trim().is_empty() {
                    "Attached files or images"
                } else {
                    text.as_str()
                });
            }
        }
        let rail = timeline.scroll.0.borrow().base_handle.bounds();
        let width = px(390.).min(self.lane.width - right - rail_width - PREVIEW_GAP * 2.);
        if width < px(120.) || rail.size.width == px(0.) {
            return None;
        }
        Some(
            deferred(window_popover(
                Anchor::TopRight,
                Some(point(rail.left() - PREVIEW_GAP, y - PREVIEW_REPLY_OFFSET)),
                px(0.),
                preview::render(prompt, reply, neighbors, width, theme),
            ))
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn timeline_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.timeline.turns.is_empty() || event.keystroke.modifiers.modified() {
            return;
        }
        let current = self.timeline.active(&self.list);
        let last = self.timeline.turns.len() - 1;
        match event.keystroke.key.as_str() {
            "up" => self.jump_to_turn(current.saturating_sub(1), cx),
            "down" => self.jump_to_turn((current + 1).min(last), cx),
            "home" => self.jump_to_turn(0, cx),
            "end" => self.jump_to_turn(last, cx),
            "enter" | "space" => self.jump_to_turn(current, cx),
            "escape" => {
                if self.thread.read(cx).child_accepts_input() {
                    window.focus(&self.composer.focus_handle(cx), cx);
                } else {
                    window.focus(&self.readonly_focus, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn jump_to_turn(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(turn) = self.timeline.turns.get(index) else {
            return;
        };
        self.timeline.jump = Some(turn.entry);
        self.list.set_follow_mode(FollowMode::Normal);
        self.list.scroll_to(ListOffset {
            item_ix: turn.row,
            offset_in_item: px(0.),
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "dev-control")]
    #[test]
    fn timeline_jumps_to_history_and_counts_a_new_reply_once() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let thread = cx.new(|_| {
                let state = crate::store::ThreadState::new("Long discussion", None);
                let mut thread = Thread::new(directory.path().to_owned(), state);
                for index in 0..100 {
                    thread.transcript.entries.push(Entry::User {
                        timestamp: index,
                        text: format!("Prompt {index}"),
                        images: Vec::new(),
                        files: Vec::new(),
                    });
                    thread.transcript.entries.push(Entry::Assistant {
                        blocks: vec![Block::Text("A substantial answer. ".repeat(20))],
                        streaming: Default::default(),
                    });
                }
                thread
            });
            ThreadView::new(thread, window, cx)
        });
        for width in [280., 480., 1080.] {
            cx.simulate_resize(gpui::size(px(width), px(640.)));
            view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx));
            cx.run_until_parked();
            let viewport = cx.debug_bounds("transcript-viewport").unwrap();
            let composer = cx.debug_bounds("chat-composer-lane").unwrap();
            if width < 640. {
                assert!(cx.debug_bounds("thread-timeline").is_none());
                assert_eq!(composer.left() - viewport.left(), px(8.));
                let edge = cx.debug_bounds("timeline-edge").unwrap();
                cx.simulate_mouse_move(edge.center(), None, gpui::Modifiers::default());
                cx.run_until_parked();
                assert!(cx.debug_bounds("thread-timeline").is_some());
                assert_eq!(cx.debug_bounds("chat-composer-lane").unwrap(), composer);
                cx.simulate_mouse_move(viewport.center(), None, gpui::Modifiers::default());
                cx.run_until_parked();
                assert!(cx.debug_bounds("thread-timeline").is_none());
                assert!(cx.debug_bounds("timeline-preview").is_none());
            }
            assert!(
                ((composer.left() - viewport.left()) - (viewport.right() - composer.right())).abs()
                    <= px(1.),
                "{width}px: composer {composer:?}, viewport {viewport:?}"
            );
            if width >= 640. {
                let rail = cx.debug_bounds("thread-timeline").unwrap();
                assert!(rail.left() >= composer.right());
                assert!(rail.right() <= viewport.right() - SCROLLBAR_WIDTH);
            }
        }

        cx.simulate_resize(gpui::size(px(480.), px(640.)));
        view.update(cx, |view, cx| {
            view.set_chat_lane(
                ChatLane::for_width(px(480.)).with_details(px(100.)),
                false,
                cx,
            );
        });
        cx.run_until_parked();
        let rail = cx.debug_bounds("thread-timeline").unwrap();
        let viewport = cx.debug_bounds("transcript-viewport").unwrap();
        assert_eq!(rail.size.width, RAIL_WIDTH);
        let clearance_start = viewport.right() - px(100.);
        assert!(rail.left() >= clearance_start);
        assert!(rail.right() <= clearance_start + ChatLane::DETAILS_CLEARANCE);
        assert!(
            rail.bottom()
                <= viewport.bottom() - view.read_with(cx, |view, _| view.composer_overlap)
        );
        assert!(rail.size.height < TICK_HEIGHT * 100.);
        assert_eq!(view.read_with(cx, |view, _| view.timeline.turns.len()), 100);
        assert_eq!(
            view.read_with(cx, |view, _| view.timeline.active(&view.list)),
            99
        );

        assert!(
            cx.debug_bounds("timeline-tick-20").is_none(),
            "offscreen ticks should not be painted"
        );
        let last = cx.debug_bounds("timeline-tick-99").unwrap();
        assert!(
            rail.contains(&last.center()),
            "last tick {last:?}, rail {rail:?}, offset {:?}, max {:?}",
            view.read_with(cx, |view, _| view
                .timeline
                .scroll
                .0
                .borrow()
                .base_handle
                .offset()),
            view.read_with(cx, |view, _| view
                .timeline
                .scroll
                .0
                .borrow()
                .base_handle
                .max_offset()),
        );
        assert_eq!(
            cx.debug_bounds("timeline-mark-99").unwrap().size.width,
            ACTIVE_WIDTH
        );
        cx.simulate_mouse_move(last.center(), None, gpui::Modifiers::default());
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("timeline-mark-99").unwrap().size.width,
            ACTIVE_WIDTH
        );
        let preview = cx.debug_bounds("timeline-preview").unwrap();
        assert!(preview.right() <= rail.left() - PREVIEW_GAP);
        assert!(cx.debug_bounds("timeline-find").is_none());
        cx.simulate_mouse_move(viewport.center(), None, gpui::Modifiers::default());
        cx.run_until_parked();
        let last = cx.debug_bounds("timeline-tick-99").unwrap();
        cx.simulate_click(last.center(), gpui::Modifiers::default());
        assert!(view.read_with(cx, |view, _| !view.list.is_following_tail()));
        cx.simulate_keystrokes("home down");
        assert_eq!(
            view.read_with(cx, |view, _| view.timeline.active(&view.list)),
            1
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.list.logical_scroll_top().item_ix),
            2
        );

        let first = cx.debug_bounds("timeline-tick-0").unwrap();
        assert!(rail.contains(&first.center()));
        cx.simulate_click(first.center(), gpui::Modifiers::default());
        assert_eq!(
            view.read_with(cx, |view, _| view.timeline.active(&view.list)),
            0
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.list.logical_scroll_top().item_ix),
            0
        );
        cx.simulate_event(gpui::ScrollEvent {
            position: viewport.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-600.))),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| view.timeline.active(&view.list)) > 0);
        view.update(cx, |view, cx| {
            view.thread.update(cx, |thread, cx| {
                thread.transcript.entries.push(Entry::Assistant {
                    blocks: vec![Block::Text("New response.".into())],
                    streaming: Default::default(),
                });
                cx.emit(ThreadEvent::Updated);
                cx.emit(ThreadEvent::Updated);
            });
        });
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |view, _| view.new_messages), 1);
        let button = cx.debug_bounds("scroll-to-bottom").unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::default());
        assert!(view.read_with(cx, |view, _| view.list.is_following_tail()));
        assert_eq!(view.read_with(cx, |view, _| view.new_messages), 0);
        assert_eq!(
            view.read_with(cx, |view, _| view.timeline.active(&view.list)),
            99
        );
    }

    #[test]
    fn timeline_labels_the_first_nonempty_line_and_attachment_only_messages() {
        assert_eq!(
            prompt_label("\n  Read the project.\nMore text"),
            "Read the project."
        );
        assert_eq!(prompt_label("  "), "Attached files or images");
        assert_eq!(
            prompt_label(&"é".repeat(80)),
            format!("{}…", "é".repeat(48))
        );
    }
}
