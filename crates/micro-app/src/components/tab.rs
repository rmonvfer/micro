use gpui::{div, prelude::*, AnyElement, Div, ElementId, Role, SharedString, Stateful};

use super::{label::label_style, Divider};
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize, Theme, TAB_BAR_HEIGHT};

/// One tab with an optional leading status or icon slot and trailing close slot.
pub struct Tab {
    id: ElementId,
    index: usize,
    active_index: usize,
    group: SharedString,
    start_slot: Option<AnyElement>,
    end_slot: Option<AnyElement>,
}

impl Tab {
    pub fn new(id: impl Into<ElementId>, index: usize, active_index: usize) -> Self {
        Self {
            id: id.into(),
            index,
            active_index,
            group: "tab".into(),
            start_slot: None,
            end_slot: None,
        }
    }

    pub fn group(mut self, group: impl Into<SharedString>) -> Self {
        self.group = group.into();
        self
    }

    pub fn start_slot(mut self, slot: impl IntoElement) -> Self {
        self.start_slot = Some(slot.into_any_element());
        self
    }

    pub fn end_slot(mut self, slot: impl IntoElement) -> Self {
        self.end_slot = Some(slot.into_any_element());
        self
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let height = TAB_BAR_HEIGHT.for_density(theme.ui_density);
        let padding = DynamicSpacing::Base04.for_density(theme.ui_density);
        let selected = self.index == self.active_index;
        // The pane supplies the leading edge. Each remaining seam belongs to
        // the tab closest to the active tab.
        let left = self.index > 0 && self.index <= self.active_index;
        let right = self.index >= self.active_index;
        let close_size = ButtonSize::None.rems();
        let trailing_padding = if self.end_slot.is_some() {
            padding + close_size
        } else {
            padding
        };
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
        label_style(div().id(self.id), LabelSize::Small)
            .relative()
            .group(self.group.clone())
            .role(Role::Tab)
            .aria_selected(selected)
            .flex()
            .flex_none()
            .items_center()
            .cursor_pointer()
            .h(height)
            .when(left, |tab| tab.border_l_1().pl(padding))
            .when(!left, |tab| {
                tab.pl(padding.to_pixels(theme.ui_rem_size) + gpui::px(1.))
            })
            .when(right, |tab| tab.border_r_1().pr(trailing_padding))
            .when(!right, |tab| {
                tab.pr(trailing_padding.to_pixels(theme.ui_rem_size) + gpui::px(1.))
            })
            .gap(padding)
            .border_color(theme.border)
            .when(selected, |tab| {
                tab.pb_px()
                    .bg(theme.tab_active_background)
                    .text_color(theme.text)
            })
            .when(!selected, |tab| {
                tab.border_b_1()
                    .bg(theme.tab_inactive_background)
                    .text_color(theme.text_muted)
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(active))
            })
            .children(self.start_slot.map(|slot| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(IconSize::XSmall.rems())
                    .child(slot)
            }))
            .children(self.end_slot.map(|slot| {
                div()
                    .absolute()
                    .right(padding)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(close_size)
                    .invisible()
                    .group_hover(self.group, |style| style.visible())
                    .child(slot)
            }))
    }
}

/// The surface behind a horizontal strip of tabs and its surrounding controls.
pub struct TabBar {
    id: ElementId,
    pub start_slot: Option<AnyElement>,
    tabs: Option<AnyElement>,
    end_slot: Option<AnyElement>,
}

impl TabBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            start_slot: None,
            tabs: None,
            end_slot: None,
        }
    }

    pub fn tabs(mut self, tabs: impl IntoElement) -> Self {
        self.tabs = Some(tabs.into_any_element());
        self
    }

    pub fn end_slot(mut self, slot: impl IntoElement) -> Self {
        self.end_slot = Some(slot.into_any_element());
        self
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let spacing = |token: DynamicSpacing| token.for_density(theme.ui_density);
        let controls = |slot: AnyElement| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h_full()
                .px(spacing(DynamicSpacing::Base06))
                .gap(spacing(DynamicSpacing::Base04))
                .border_color(theme.border)
                .child(slot)
        };
        div()
            .id(self.id)
            .role(Role::TabList)
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .h(spacing(TAB_BAR_HEIGHT))
            .bg(theme.tab_bar_background)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .border_b_1()
                    .border_color(theme.border),
            )
            .when_some(self.start_slot, |bar, slot| {
                bar.child(controls(slot))
                    .child(Divider::vertical().render(theme))
            })
            .children(self.tabs.map(|tabs| {
                div()
                    .id("tab-strip")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_x_scroll()
                    .child(tabs)
            }))
            .when_some(self.end_slot, |bar, slot| {
                bar.child(Divider::vertical().render(theme))
                    .child(controls(slot))
            })
    }
}
