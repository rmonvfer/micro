use super::*;
use crate::markdown::{TextMatches, TextReveal};
use crate::theme::{DynamicSpacing, LabelSize};
use gpui::{HighlightStyle, ListOffset, StyledText};

gpui::actions!(chat, [OpenThreadFind, PreviousThreadMatch]);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    User,
    Assistant(usize, bool),
}

#[derive(Clone, PartialEq, Eq)]
struct Hit {
    entry: usize,
    part: Part,
    leaf: usize,
    bytes: Range<usize>,
}

pub(super) struct ThreadFind {
    input: Entity<TextInput>,
    return_focus: Option<FocusHandle>,
    query: String,
    hits: Vec<Hit>,
    active: usize,
    work: Option<usize>,
    pending_reveal: Option<Hit>,
}

impl ThreadFind {
    pub(super) fn new(cx: &mut Context<ThreadView>) -> Self {
        Self {
            input: cx.new(|cx| TextInput::new("Find in thread", cx)),
            return_focus: None,
            query: String::new(),
            hits: Vec::new(),
            active: 0,
            work: None,
            pending_reveal: None,
        }
    }

    fn open(&self) -> bool {
        self.return_focus.is_some()
    }

    fn active(&self) -> Option<&Hit> {
        self.hits.get(self.active)
    }

    pub(super) fn revealed_work(&self) -> Option<usize> {
        self.work
    }

    pub(super) fn forces_work(&self, index: usize) -> bool {
        self.work == Some(index)
    }

    pub(super) fn forces_thought(&self, key: (usize, usize)) -> bool {
        self.active()
            .is_some_and(|hit| hit.entry == key.0 && hit.part == Part::Assistant(key.1, true))
    }

    pub(super) fn bind(&self, window: &mut Window, cx: &mut Context<ThreadView>) -> Subscription {
        cx.subscribe_in(
            &self.input,
            window,
            |view, input, event, window, cx| match event {
                TextInputEvent::Changed => {
                    let query: String = input.read(cx).text().trim().chars().take(200).collect();
                    if view.thread_find.query != query {
                        view.thread_find.query = query;
                        view.refresh_thread_find(true, cx);
                        view.reveal_thread_find(cx);
                    }
                }
                TextInputEvent::Confirmed => view.step_thread_find(false, cx),
                TextInputEvent::Cancelled => view.close_thread_find(window, cx),
            },
        )
    }

    fn label(&self) -> String {
        if self.query.is_empty() {
            String::new()
        } else if self.hits.is_empty() {
            "0/0".into()
        } else {
            format!("{}/{}", self.active + 1, self.hits.len())
        }
    }

    fn highlights(
        &self,
        entry: usize,
        part: Part,
        leaf: usize,
        theme: &Theme,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let start = self
            .hits
            .partition_point(|hit| (hit.entry, hit.part, hit.leaf) < (entry, part, leaf));
        self.hits[start..]
            .iter()
            .take_while(|hit| (hit.entry, hit.part, hit.leaf) == (entry, part, leaf))
            .enumerate()
            .map(|(index, hit)| {
                let active = start + index == self.active;
                (
                    hit.bytes.clone(),
                    HighlightStyle {
                        background_color: Some(theme.text_accent.opacity(if active {
                            0.60
                        } else {
                            0.23
                        })),
                        ..Default::default()
                    },
                )
            })
            .collect()
    }
}

impl ThreadView {
    pub(super) fn open_thread_find(
        &mut self,
        _: &OpenThreadFind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.image_gallery.is_some() {
            return;
        }
        let find = &mut self.thread_find;
        if !find.open() {
            find.return_focus = Some(
                window
                    .focused(cx)
                    .unwrap_or_else(|| self.composer.focus_handle(cx)),
            );
        }
        find.input
            .update(cx, |input, cx| input.set_text(input.text().to_owned(), cx));
        window.focus(&find.input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn close_thread_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let find = &mut self.thread_find;
        if let Some(focus) = find.return_focus.take() {
            find.input.update(cx, |input, cx| input.set_text("", cx));
            find.query.clear();
            find.hits.clear();
            find.active = 0;
            find.work = None;
            find.pending_reveal = None;
            self.sync_list(cx);
            self.relayout(cx);
            window.focus(&focus, cx);
        }
    }

    pub(super) fn step_thread_find(&mut self, previous: bool, cx: &mut Context<Self>) {
        let find = &mut self.thread_find;
        let count = find.hits.len();
        if count != 0 {
            find.active = if previous {
                (find.active + count - 1) % count
            } else {
                (find.active + 1) % count
            };
            self.reveal_thread_find(cx);
        }
    }

    pub(super) fn refresh_thread_find(&mut self, from_viewport: bool, cx: &mut Context<Self>) {
        if !self.thread_find.open() || self.thread_find.query.is_empty() {
            self.thread_find.hits.clear();
            return;
        }
        let query = self.thread_find.query.to_lowercase();
        let prior = self.thread_find.active().cloned();
        let thread = self.thread.clone();
        let entries = &thread.read(cx).transcript.entries;
        let mut hits = Vec::new();
        for (entry, item) in entries.iter().enumerate() {
            if let Entry::User { text, .. } = item {
                append_hits(&mut hits, entry, Part::User, 0, text, &query);
            }
            for (index, block) in item.assistant_blocks().into_iter().enumerate() {
                let (part, cache_key, text) = match block {
                    Block::Text(text) => (Part::Assistant(index, false), index, text),
                    Block::Thinking(text) => (Part::Assistant(index, true), index + 500, text),
                    Block::Image(_) => continue,
                };
                let markdown = self.markdown_for((entry, cache_key), text);
                markdown.visit_text(|leaf, text| {
                    append_hits(&mut hits, entry, part, leaf, text, &query)
                });
            }
        }
        let find = &mut self.thread_find;
        find.active = if from_viewport {
            let top = self
                .rows
                .get(self.list.logical_scroll_top().item_ix)
                .and_then(row_entry)
                .unwrap_or(0);
            let first = hits.partition_point(|hit| hit.entry < top);
            if first < hits.len() {
                first
            } else {
                0
            }
        } else {
            prior
                .as_ref()
                .and_then(|prior| hits.iter().position(|hit| hit == prior))
                .unwrap_or_else(|| find.active.min(hits.len().saturating_sub(1)))
        };
        find.hits = hits;
    }

    pub(super) fn find_visibility(
        &self,
        rows: &[Row],
        visibility: ToolCallVisibility,
    ) -> ToolCallVisibility {
        if visibility == ToolCallVisibility::Zen
            && self
                .thread_find
                .active()
                .is_some_and(|hit| match_row(rows, hit).is_none())
        {
            ToolCallVisibility::HideAll
        } else {
            visibility
        }
    }

    pub(super) fn update_thread_find_work(
        &mut self,
        rows: &[Row],
        visibility: ToolCallVisibility,
        cx: &mut Context<Self>,
    ) {
        self.thread_find.work = None;
        let Some(hit) = self.thread_find.active() else {
            return;
        };
        if match_row(rows, hit).is_some() {
            return;
        }
        let expanded = thread_rows(self.thread.read(cx), &HashSet::new(), true, visibility);
        if let Some(row) = match_row(&expanded, hit) {
            self.thread_find.work = expanded[..row].iter().rev().find_map(|row| match row {
                Row::Work { index, .. } | Row::Stopped { index, .. } => Some(*index),
                _ => None,
            });
        }
    }

    fn reveal_thread_find(&mut self, cx: &mut Context<Self>) {
        self.sync_list(cx);
        self.thread_find.pending_reveal = self.thread_find.active().cloned();
        if let Some(row) = self
            .thread_find
            .active()
            .and_then(|hit| match_row(&self.rows, hit))
        {
            self.timeline.clear_jump();
            self.list.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            });
        }
        self.relayout(cx);
    }

    fn text_matches(
        &self,
        entry: usize,
        part: Part,
        leaf: usize,
        theme: &Theme,
        vertical: Option<&ScrollHandle>,
        cx: &Context<Self>,
    ) -> TextMatches {
        let find = &self.thread_find;
        let highlights = find.highlights(entry, part, leaf, theme);
        let reveal = find
            .pending_reveal
            .as_ref()
            .filter(|hit| (hit.entry, hit.part, hit.leaf) == (entry, part, leaf))
            .map(|hit| {
                let entity = cx.weak_entity();
                let hit = hit.clone();
                let vertical = vertical.cloned();
                TextReveal::new(hit.bytes.start, move |mut point, _, cx| {
                    let _ = entity.update(cx, |view, cx| {
                        if view.thread_find.pending_reveal.as_ref() != Some(&hit) {
                            return;
                        }
                        view.thread_find.pending_reveal = None;
                        if let Some(scroll) = vertical {
                            let bounds = scroll.bounds();
                            let min = bounds.top() + px(8.);
                            let max = bounds.bottom() - px(24.);
                            if min < max {
                                let offset = scroll.offset();
                                let delta = point.y - point.y.clamp(min, max);
                                let y = (offset.y - delta).clamp(-scroll.max_offset().y, px(0.));
                                if y != offset.y {
                                    scroll.set_offset(gpui::point(offset.x, y));
                                    point.y += y - offset.y;
                                    cx.notify();
                                }
                            }
                        }
                        let viewport = view.list.viewport_bounds();
                        if (point.y < viewport.top() + px(4.)
                            || point.y > viewport.bottom() - view.composer_overlap - px(28.))
                            && let Some(row) = match_row(&view.rows, &hit)
                            && let Some(bounds) = view.list.bounds_for_item(row)
                        {
                            view.list.scroll_to(ListOffset {
                                item_ix: row,
                                offset_in_item: (point.y - bounds.top() - px(24.)).max(px(0.)),
                            });
                            cx.notify();
                        }
                    });
                })
            });
        TextMatches { highlights, reveal }
    }

    pub(super) fn render_found_user_text(
        &self,
        entry: usize,
        text: &str,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let TextMatches { highlights, reveal } =
            self.text_matches(entry, Part::User, 0, theme, None, cx);
        let text = StyledText::new(text.to_owned()).with_highlights(highlights);
        let overlay = reveal.map(|reveal| reveal.overlay(&text, None));
        let capture = self.composer_glass.capture(&text);
        div()
            .relative()
            .child(text)
            .children(overlay)
            .child(capture)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_found_markdown(
        &self,
        key: (usize, usize),
        vertical: Option<&ScrollHandle>,
        markdown: &Markdown,
        id: impl Into<gpui::ElementId>,
        theme: &Theme,
        style: &MarkdownStyle,
        cx: &Context<Self>,
    ) -> AnyElement {
        let part = Part::Assistant(key.1, vertical.is_some());
        let matches = |leaf| self.text_matches(key.0, part, leaf, theme, vertical, cx);
        markdown.render_with_capture(id, theme, style, &matches, Some(&self.composer_glass))
    }

    pub(super) fn render_thread_find_bar(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let find = &self.thread_find;
        if !find.open() {
            return None;
        }
        let can_step = !find.hits.is_empty();
        let button = |id, glyph, label, previous| {
            icon_button(id, glyph, theme)
                .aria_label(SharedString::new_static(label))
                .when(can_step, |button| {
                    button.tooltip(tooltip(label)).on_click(
                        cx.listener(move |view, _, _, cx| view.step_thread_find(previous, cx)),
                    )
                })
                .when(!can_step, |button| button.opacity(0.35))
        };
        let previous = button("thread-find-previous", "chevron-up", "Previous match", true);
        let next = button("thread-find-next", "chevron-down", "Next match", false);
        let label = find.label();
        Some(
            div()
                .id("thread-find")
                .debug_selector(|| "thread-find".into())
                .key_context("ThreadFind")
                .on_action(cx.listener(|view, _: &PreviousThreadMatch, _, cx| {
                    view.step_thread_find(true, cx)
                }))
                .flex()
                .items_center()
                .gap(theme.spacing(DynamicSpacing::Base04))
                .ml_auto()
                .mr(theme.spacing(DynamicSpacing::Base12))
                .my(theme.spacing(DynamicSpacing::Base06))
                .w(px(340.))
                .max_w_full()
                .px(theme.spacing(DynamicSpacing::Base08))
                .py(theme.spacing(DynamicSpacing::Base04))
                .rounded(theme::sizes::RADIUS_MD)
                .border_1()
                .border_color(theme.control_border())
                .bg(theme.card_surface())
                .child(div().min_w_0().flex_1().child(find.input.clone()))
                .child(
                    div()
                        .id("thread-find-count")
                        .role(gpui::Role::Status)
                        .text_size(LabelSize::Small.rems())
                        .text_color(if can_step || label.is_empty() {
                            theme.text_muted
                        } else {
                            theme.error()
                        })
                        .child(label),
                )
                .child(previous)
                .child(next)
                .child(
                    icon_button("thread-find-close", "x", theme)
                        .aria_label("Close find")
                        .tooltip(tooltip("Close find"))
                        .on_click(
                            cx.listener(|view, _, window, cx| view.close_thread_find(window, cx)),
                        ),
                )
                .into_any_element(),
        )
    }
}

fn row_entry(row: &Row) -> Option<usize> {
    match row {
        Row::Entry(entry) | Row::AnswerText(entry) | Row::AssistantImages(entry) => Some(*entry),
        Row::Tools(range) | Row::Subagents(range) => Some(range.start),
        Row::Work { index, .. } | Row::Stopped { index, .. } => Some(*index),
        Row::Working | Row::TurnDiff(_) | Row::FollowUps => None,
    }
}

fn match_row(rows: &[Row], hit: &Hit) -> Option<usize> {
    rows.iter().position(|row| match row {
        Row::Entry(entry) => *entry == hit.entry,
        Row::AnswerText(entry) => {
            *entry == hit.entry && matches!(hit.part, Part::Assistant(_, false))
        }
        _ => false,
    })
}

fn append_hits(
    hits: &mut Vec<Hit>,
    entry: usize,
    part: Part,
    leaf: usize,
    text: &str,
    query: &str,
) {
    if text.is_ascii() {
        let lower = text.to_ascii_lowercase();
        hits.extend(lower.match_indices(query).map(|(start, value)| Hit {
            entry,
            part,
            leaf,
            bytes: start..start + value.len(),
        }));
        return;
    }
    let mut lower = String::new();
    let mut boundaries = HashMap::new();
    for (offset, ch) in text.char_indices() {
        boundaries.insert(lower.len(), offset);
        lower.extend(ch.to_lowercase());
    }
    boundaries.insert(lower.len(), text.len());
    hits.extend(lower.match_indices(query).filter_map(|(start, value)| {
        Some(Hit {
            entry,
            part,
            leaf,
            bytes: *boundaries.get(&start)?..*boundaries.get(&(start + value.len()))?,
        })
    }));
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::store::ThreadState;

    #[test]
    fn cmd_f_finds_virtualized_messages_and_restores_focus() {
        find_virtualized_reasoning(ToolCallVisibility::ShowAll);
    }

    #[test]
    fn cmd_f_reveals_folded_reasoning_in_zen() {
        find_virtualized_reasoning(ToolCallVisibility::Zen);
    }

    fn find_virtualized_reasoning(visibility: ToolCallVisibility) {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| settings.tool_call_visibility = visibility);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Find transcript", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;
                thread.transcript.entries = (0..100)
                    .map(|index| Entry::User {
                        timestamp: 0,
                        text: if index == 0 {
                            "first needle".into()
                        } else {
                            format!("Prompt {index}")
                        },
                        images: Vec::new(),
                        files: Vec::new(),
                    })
                    .chain([
                        Entry::Assistant {
                            blocks: vec![Block::Thinking("One **NEEDLE** here".into())],
                            streaming: Default::default(),
                        },
                        Entry::Assistant {
                            blocks: vec![Block::Text("Done".into())],
                            streaming: Default::default(),
                        },
                        Entry::Worked { seconds: 12 },
                    ])
                    .collect();
                cx.emit(ThreadEvent::Updated);
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        });

        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.list.scroll_to(ListOffset::default());
                cx.notify();
            });
        });
        cx.simulate_keystrokes("cmd-f");
        assert!(cx.debug_bounds("thread-find").is_some());
        cx.update(|window, cx| {
            assert!(view
                .read(cx)
                .thread_find
                .input
                .focus_handle(cx)
                .is_focused(window));
        });
        cx.simulate_input("needle");
        assert_eq!(
            view.read_with(cx, |view, _| view.thread_find.label()),
            "1/2"
        );
        assert_eq!(
            view.read_with(cx, |view, _| view.list.logical_scroll_top().item_ix),
            0
        );
        cx.simulate_keystrokes("enter");
        assert_eq!(
            view.read_with(cx, |view, _| view.thread_find.label()),
            "2/2"
        );
        assert!(view.read_with(cx, |view, _| view.list.logical_scroll_top().item_ix > 0));
        assert_eq!(
            view.read_with(cx, |view, _| view.thread_find.forces_work(101)),
            visibility == ToolCallVisibility::Zen
        );
        assert!(cx.debug_bounds("reasoning-detail-100000").is_some());
        cx.simulate_keystrokes("shift-enter");
        assert_eq!(
            view.read_with(cx, |view, _| view.thread_find.label()),
            "1/2"
        );
        cx.simulate_keystrokes("cmd-f");
        cx.simulate_input("missing");
        assert_eq!(
            view.read_with(cx, |view, _| view.thread_find.label()),
            "0/0"
        );
        cx.simulate_keystrokes("enter shift-enter escape");
        assert!(cx.debug_bounds("thread-find").is_none());
        cx.update(|window, cx| {
            assert!(view.read(cx).composer.focus_handle(cx).is_focused(window));
            assert!(view.read(cx).toggled_work.is_empty());
        });
    }
}
