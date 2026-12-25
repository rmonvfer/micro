//! A searchable list with keyboard and mouse selection, ported from Zed's
//! `picker` crate. A [`PickerDelegate`] owns the items and renders them; the
//! [`Picker`] owns the query field, the scrolling list and the selection keys.

use gpui::{
    actions, div, list, prelude::*, px, AnyElement, App, ClickEvent, Context, DismissEvent, Div,
    Entity, EventEmitter, FocusHandle, Focusable, KeyBinding, ListAlignment, ListSizingBehavior,
    ListState, Rems, SharedString, Subscription, Window,
};

use crate::{
    components::{icon, Button, ButtonStyle, KeyBinding as Shortcut, Label, LabelColor, Tooltip},
    text_input::{TextInput, TextInputEvent},
    theme::{
        elevated,
        sizes::{PICKER_MAX_HEIGHT, PICKER_QUERY_HEIGHT, PICKER_WIDTH},
        ActiveThemeExt, ButtonSize, DynamicSpacing, Elevation, IconSize, LabelSize, Theme,
    },
};

actions!(
    picker,
    [SelectNext, SelectPrevious, SelectFirst, SelectLast]
);

pub const KEY_CONTEXT: &str = "Picker";
/// Rows kept above the selection when the list opens on it.
const REVEAL_CONTEXT: usize = 3;

/// Which way to look for the nearest selectable item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

/// What happens to the list's scroll position after the matches change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollBehavior {
    /// Scroll so the selected item is visible.
    RevealSelected,
    /// Keep the current scroll offset.
    PreserveOffset,
}

/// The items a [`Picker`] shows and what choosing one does.
pub trait PickerDelegate: Sized + 'static {
    type ListItem: IntoElement;

    fn match_count(&self) -> usize;
    fn selected_index(&self) -> usize;
    fn set_selected_index(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    );

    /// Whether the item can take the selection; headers and separators can't.
    fn can_select(&self, _ix: usize) -> bool {
        true
    }

    fn placeholder_text(&self) -> SharedString;

    /// Shown in place of the list when nothing matches.
    fn no_matches_text(&self) -> Option<SharedString> {
        Some("No matches".into())
    }

    /// Recompute the matches for `query`, including the selected index.
    fn update_matches(&mut self, query: &str, window: &mut Window, cx: &mut Context<Picker<Self>>);

    /// Act on the selected item.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>);

    /// The picker is closing without a choice.
    fn dismissed(&mut self, _window: &mut Window, _cx: &mut Context<Picker<Self>>) {}

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem>;

    /// Shown between the query field and the list.
    fn render_header(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        None
    }

    fn search_icon(&self) -> bool {
        false
    }

    fn render_sidebar(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        None
    }

    fn render_footer(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        None
    }
}

pub struct Picker<D: PickerDelegate> {
    pub delegate: D,
    query: Entity<TextInput>,
    list_state: ListState,
    max_height: Option<Rems>,
    _subscription: Subscription,
}

impl<D: PickerDelegate> EventEmitter<DismissEvent> for Picker<D> {}

impl<D: PickerDelegate> Focusable for Picker<D> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl<D: PickerDelegate> Picker<D> {
    pub fn new(delegate: D, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = delegate.placeholder_text();
        let query = cx.new(|cx| TextInput::new(placeholder, cx));
        let subscription = cx.subscribe_in(
            &query,
            window,
            |this, _, event: &TextInputEvent, window, cx| match event {
                TextInputEvent::Changed => this.refresh(window, cx),
                TextInputEvent::Confirmed => this.confirm(window, cx),
                TextInputEvent::Cancelled => this.cancel(window, cx),
            },
        );
        let mut this = Self {
            delegate,
            query,
            list_state: ListState::new(0, ListAlignment::Top, px(1000.)),
            max_height: None,
            _subscription: subscription,
        };
        this.update_matches(ScrollBehavior::RevealSelected, window, cx);
        this
    }

    /// Cap the height of the list; it shrinks below this to fit few items.
    pub fn max_height(mut self, height: Rems) -> Self {
        self.max_height = Some(height);
        self
    }

    pub fn query(&self, cx: &App) -> String {
        self.query.read(cx).text().to_string()
    }

    pub(super) fn query_caret_at_end(&self, cx: &App) -> bool {
        self.query.read(cx).caret_at_end()
    }

    pub(super) fn clear_query(&mut self, cx: &mut Context<Self>) {
        self.query.update(cx, |input, cx| input.set_text("", cx));
    }

    /// Rerun the current query and reveal the selected item.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_matches(ScrollBehavior::RevealSelected, window, cx);
    }

    /// Rerun the current query without moving the list.
    pub fn refresh_preserving_scroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_matches(ScrollBehavior::PreserveOffset, window, cx);
    }

    fn update_matches(
        &mut self,
        scroll_behavior: ScrollBehavior,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.query(cx);
        self.delegate.update_matches(&query, window, cx);
        let match_count = self.delegate.match_count();
        match scroll_behavior {
            ScrollBehavior::RevealSelected => {
                self.list_state.reset(match_count);
                // Freshly reset items have no measured heights yet, so
                // revealing an item would do nothing; start the list a few
                // rows above the selection instead.
                self.list_state.scroll_to(gpui::ListOffset {
                    item_ix: self
                        .delegate
                        .selected_index()
                        .saturating_sub(REVEAL_CONTEXT),
                    offset_in_item: px(0.),
                });
            }
            ScrollBehavior::PreserveOffset => {
                let offset = self.list_state.logical_scroll_top();
                self.list_state.reset(match_count);
                self.list_state.scroll_to(offset);
            }
        }
        cx.notify();
    }

    /// Select `ix`. With a `fallback_direction`, an unselectable `ix` moves to
    /// the nearest selectable item that way, wrapping around; without one, it
    /// leaves the selection alone.
    pub fn set_selected_index(
        &mut self,
        ix: usize,
        fallback_direction: Option<Direction>,
        scroll_to_index: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let match_count = self.delegate.match_count();
        if match_count == 0 {
            return;
        }
        let ix = match fallback_direction {
            Some(direction) => {
                match nearest_selectable(ix, match_count, direction, |ix| {
                    self.delegate.can_select(ix)
                }) {
                    Some(ix) => ix,
                    None => return,
                }
            }
            None if self.delegate.can_select(ix) => ix,
            None => return,
        };
        if ix != self.delegate.selected_index() {
            self.delegate.set_selected_index(ix, window, cx);
            if scroll_to_index {
                self.list_state.scroll_to_reveal_item(ix);
            }
        }
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.delegate.match_count();
        if count > 0 {
            let index = self.delegate.selected_index();
            let ix = if index + 1 >= count { 0 } else { index + 1 };
            self.set_selected_index(ix, Some(Direction::Down), true, window, cx);
        }
    }

    fn select_previous(&mut self, _: &SelectPrevious, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.delegate.match_count();
        if count > 0 {
            let index = self.delegate.selected_index();
            let ix = if index == 0 { count - 1 } else { index - 1 };
            self.set_selected_index(ix, Some(Direction::Up), true, window, cx);
        }
    }

    fn select_first(&mut self, _: &SelectFirst, window: &mut Window, cx: &mut Context<Self>) {
        if self.delegate.match_count() > 0 {
            self.set_selected_index(0, Some(Direction::Down), true, window, cx);
        }
    }

    fn select_last(&mut self, _: &SelectLast, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.delegate.match_count();
        if count > 0 {
            self.set_selected_index(count - 1, Some(Direction::Up), true, window, cx);
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.delegate.selected_index();
        if ix < self.delegate.match_count() && self.delegate.can_select(ix) {
            self.delegate.confirm(window, cx);
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.delegate.dismissed(window, cx);
        cx.emit(DismissEvent);
    }

    fn handle_click(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.prevent_default();
        if !self.delegate.can_select(ix) {
            return;
        }
        self.set_selected_index(ix, None, false, window, cx);
        self.delegate.confirm(window, cx);
    }

    fn set_hovered_index(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix < self.delegate.match_count()
            && self.delegate.can_select(ix)
            && ix != self.delegate.selected_index()
        {
            self.delegate.set_selected_index(ix, window, cx);
            cx.notify();
        }
    }

    fn render_element(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let selectable = ix < self.delegate.match_count() && self.delegate.can_select(ix);
        div()
            .id(("picker-item", ix))
            .when(selectable, |row| row.cursor_pointer())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.handle_click(ix, window, cx)
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if *hovered {
                    this.set_hovered_index(ix, window, cx);
                }
            }))
            .children(self.delegate.render_match(
                ix,
                ix == self.delegate.selected_index(),
                window,
                cx,
            ))
            .into_any_element()
    }
}

/// The first index from `start` in `direction`, wrapping around, that
/// `can_select` accepts.
fn nearest_selectable(
    start: usize,
    count: usize,
    direction: Direction,
    can_select: impl Fn(usize) -> bool,
) -> Option<usize> {
    let mut ix = start.min(count.checked_sub(1)?);
    for _ in 0..count {
        if can_select(ix) {
            return Some(ix);
        }
        ix = match direction {
            Direction::Down => (ix + 1) % count,
            Direction::Up => ix.checked_sub(1).unwrap_or(count - 1),
        };
    }
    None
}

impl<D: PickerDelegate> Render for Picker<D> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let match_count = self.delegate.match_count();
        let header = self.delegate.render_header(window, cx);
        let footer = self.delegate.render_footer(window, cx);

        let sidebar = self.delegate.render_sidebar(window, cx);
        let search_icon = self.delegate.search_icon();
        let search_focused = self.query.focus_handle(cx).is_focused(window);
        let spacing = |token| theme.spacing(token);
        let column = div()
            .key_context(KEY_CONTEXT)
            .min_w_0()
            .min_h_0()
            .when(search_icon, |column| column.flex_1().size_full())
            .flex()
            .flex_col()
            .w_full()
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_first))
            .on_action(cx.listener(Self::select_last))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(PICKER_QUERY_HEIGHT)
                    .px(spacing(DynamicSpacing::Base08) + spacing(DynamicSpacing::Base02))
                    .gap(spacing(DynamicSpacing::Base06))
                    .border_b_1()
                    .border_color(if search_focused {
                        theme.border_focused
                    } else {
                        theme.border_variant
                    })
                    .when(search_icon, |row| {
                        row.child(icon("search", IconSize::Medium.rems(), theme.text_muted))
                    })
                    .child(div().flex_1().min_w_0().child(self.query.clone())),
            )
            .children(header)
            .when(match_count > 0, |picker| {
                picker.child(
                    div()
                        .id("picker-items")
                        .when(search_icon, |items| {
                            items.role(gpui::Role::ListBox).aria_label("Models")
                        })
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_grow(1.)
                        .min_h_0()
                        .pt(spacing(DynamicSpacing::Base04))
                        .when_some(self.max_height, |items, height| items.max_h(height))
                        .overflow_hidden()
                        .child(
                            list(
                                self.list_state.clone(),
                                cx.processor(|this, ix: usize, window, cx| {
                                    this.render_element(ix, window, cx)
                                }),
                            )
                            .with_sizing_behavior(ListSizingBehavior::Infer)
                            .flex_grow(1.)
                            .mb(spacing(DynamicSpacing::Base06)),
                        ),
                )
            })
            .when(match_count == 0, |picker| {
                picker.children(self.delegate.no_matches_text().map(|text| {
                    div()
                        .flex()
                        .items_center()
                        .h(PICKER_QUERY_HEIGHT)
                        .mx(spacing(DynamicSpacing::Base06))
                        .mb(spacing(DynamicSpacing::Base06))
                        .px(spacing(DynamicSpacing::Base08))
                        .text_size(LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .when(search_icon, |row| row.justify_center().text_center())
                        .child(text)
                }))
            })
            .child(
                div()
                    .flex_none()
                    .px(spacing(DynamicSpacing::Base06))
                    .py(spacing(DynamicSpacing::Base06))
                    .border_t_1()
                    .border_color(theme.border_variant)
                    .child(
                        footer
                            .unwrap_or_else(|| self.shortcut_footer(&theme, cx).into_any_element()),
                    ),
            );
        match sidebar {
            Some(rail) => div()
                .flex()
                .w_full()
                .min_h_0()
                .flex_1()
                .child(rail)
                .child(column)
                .into_any_element(),
            None => column.into_any_element(),
        }
    }
}

pub(crate) fn surface(theme: &Theme, window: &Window) -> Div {
    let viewport = window.viewport_size();
    let margin = theme
        .spacing(DynamicSpacing::Base08)
        .to_pixels(window.rem_size());
    elevated(Elevation::ModalSurface, theme)
        .flex()
        .flex_col()
        .overflow_hidden()
        .w(PICKER_WIDTH)
        .max_w((viewport.width - margin * 2.).max(px(0.)))
        .max_h(PICKER_MAX_HEIGHT)
}

impl<D: PickerDelegate> Picker<D> {
    fn shortcut_footer(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .child(Shortcut::new("up down").render(theme))
                    .child(
                        Label::new("Navigate")
                            .size(LabelSize::Small)
                            .color(LabelColor::Muted)
                            .render(theme),
                    ),
            )
            .child(
                Button::new("select-match", "Select")
                    .style(ButtonStyle::Transparent)
                    .size(ButtonSize::Compact)
                    .label_size(LabelSize::Small)
                    .keybinding(Shortcut::new("enter"))
                    .disabled(self.delegate.selected_index() >= self.delegate.match_count())
                    .on_click(cx.listener(|picker, _, window, cx| picker.confirm(window, cx)))
                    .render(theme)
                    .tooltip(
                        Tooltip::new("Select match")
                            .keybinding(Shortcut::new("enter"))
                            .build(),
                    ),
            )
            .child(
                Button::new("dismiss-picker", "Dismiss")
                    .style(ButtonStyle::Transparent)
                    .size(ButtonSize::Compact)
                    .label_size(LabelSize::Small)
                    .keybinding(Shortcut::new("escape"))
                    .on_click(cx.listener(|picker, _, window, cx| picker.cancel(window, cx)))
                    .render(theme),
            )
    }
}

/// Key bindings for every picker. Enter and escape reach the picker through
/// its query field.
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("ctrl-p", SelectPrevious, context),
        KeyBinding::new("ctrl-n", SelectNext, context),
        KeyBinding::new("cmd-up", SelectFirst, context),
        KeyBinding::new("cmd-down", SelectLast, context),
        KeyBinding::new("pageup", SelectFirst, context),
        KeyBinding::new("pagedown", SelectLast, context),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_selectable_skips_and_wraps() {
        let selectable = |ix: usize| ix != 0 && ix != 3;
        assert_eq!(
            nearest_selectable(0, 5, Direction::Down, selectable),
            Some(1)
        );
        assert_eq!(
            nearest_selectable(3, 5, Direction::Down, selectable),
            Some(4)
        );
        assert_eq!(nearest_selectable(3, 5, Direction::Up, selectable), Some(2));
        assert_eq!(nearest_selectable(0, 5, Direction::Up, selectable), Some(4));
        assert_eq!(
            nearest_selectable(9, 5, Direction::Down, selectable),
            Some(4)
        );
    }

    #[test]
    fn nearest_selectable_none_when_nothing_selectable() {
        assert_eq!(nearest_selectable(0, 3, Direction::Down, |_| false), None);
        assert_eq!(nearest_selectable(0, 0, Direction::Down, |_| true), None);
    }
}
