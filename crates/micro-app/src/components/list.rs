use gpui::{
    div, prelude::*, rems, transparent_black, AnyElement, Div, ElementId, SharedString, Stateful,
};

use super::{label::label_style, Divider, Label, LabelColor};
use crate::theme::{
    sizes::{LIST_INDENT, LIST_ROW_HEIGHT, LIST_SUBHEADER_HEIGHT, RADIUS_SM},
    ButtonSize, DynamicSpacing, LabelSize, Theme,
};

#[derive(Clone, Copy, Default)]
pub enum ListItemSpacing {
    #[default]
    Dense,
    ExtraDense,
    Sparse,
}

/// A full-width row with leading and trailing slots.
pub struct ListItem {
    id: ElementId,
    spacing: ListItemSpacing,
    inset: bool,
    indent: usize,
    selected: bool,
    focused: bool,
    disabled: bool,
    start_slot: Option<AnyElement>,
    content: Option<AnyElement>,
    end_slot: Option<AnyElement>,
    end_slot_on_hover: bool,
}

impl ListItem {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            spacing: ListItemSpacing::Dense,
            inset: false,
            indent: 0,
            selected: false,
            focused: false,
            disabled: false,
            start_slot: None,
            content: None,
            end_slot: None,
            end_slot_on_hover: false,
        }
    }

    pub fn spacing(mut self, spacing: ListItemSpacing) -> Self {
        self.spacing = spacing;
        self
    }

    pub fn inset(mut self, inset: bool) -> Self {
        self.inset = inset;
        self
    }

    pub fn indent(mut self, level: usize) -> Self {
        self.indent = level;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn start_slot(mut self, slot: impl IntoElement) -> Self {
        self.start_slot = Some(slot.into_any_element());
        self
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub fn end_slot(mut self, slot: impl IntoElement) -> Self {
        self.end_slot = Some(slot.into_any_element());
        self
    }

    pub fn end_slot_on_hover(mut self, on_hover: bool) -> Self {
        self.end_slot_on_hover = on_hover;
        self
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let spacing = |token: DynamicSpacing| token.for_density(theme.ui_density);
        let hover = theme.ghost_hover;
        let active = theme.ghost_element_active;
        let indent = LIST_INDENT * self.indent as f32;
        let inset = spacing(DynamicSpacing::Base04);
        let padding = spacing(DynamicSpacing::Base06);
        let (height, vertical_padding) = match self.spacing {
            ListItemSpacing::Dense => (LIST_ROW_HEIGHT, rems(0.)),
            ListItemSpacing::ExtraDense => (ButtonSize::Default.rems(), rems(0.)),
            ListItemSpacing::Sparse => {
                let padding = spacing(DynamicSpacing::Base04);
                (LIST_ROW_HEIGHT + padding * 2., padding)
            }
        };
        label_style(div().id(self.id), LabelSize::Default)
            .relative()
            .group("list-item")
            .flex()
            .flex_none()
            .items_center()
            .min_w_0()
            .min_h(height)
            .gap(padding)
            .pl(padding + if self.inset { rems(0.) } else { indent })
            .pr(padding)
            .py(vertical_padding)
            .rounded(RADIUS_SM)
            .border_1()
            .border_r_2()
            .border_color(transparent_black())
            .when(self.inset, |row| row.ml(inset + indent).mr(inset))
            .when(self.disabled, |row| row.text_color(theme.text_disabled()))
            .when(!self.disabled, |row| {
                row.text_color(theme.text)
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(active))
                    .when(self.selected, |row| row.bg(theme.ghost_selected))
                    .when(self.focused, |row| row.border_color(theme.border_focused))
            })
            .children(self.start_slot)
            .children(
                self.content
                    .map(|content| div().min_w_0().flex_1().child(content)),
            )
            .children(self.end_slot.map(|slot| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .when(self.end_slot_on_hover, |end| {
                        end.invisible()
                            .group_hover("list-item", |style| style.visible())
                    })
                    .child(slot)
            }))
    }
}

/// A header for a section of list items.
pub struct ListHeader(ElementId);

impl ListHeader {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self(id.into())
    }

    pub fn render(self, theme: &Theme) -> Stateful<Div> {
        let spacing = |token: DynamicSpacing| token.for_density(theme.ui_density);
        label_style(div().id(self.0), LabelSize::Small)
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(ButtonSize::Medium.rems())
            .px(spacing(DynamicSpacing::Base06))
            .gap(spacing(DynamicSpacing::Base04))
            .text_color(theme.text_muted)
    }
}

pub struct ListSubHeader(SharedString);

impl ListSubHeader {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self(label.into())
    }

    pub fn render(self, theme: &Theme) -> Div {
        let spacing = |token: DynamicSpacing| token.for_density(theme.ui_density);
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(LIST_SUBHEADER_HEIGHT)
            .px(spacing(DynamicSpacing::Base04) + spacing(DynamicSpacing::Base06))
            .child(
                Label::new(self.0)
                    .size(LabelSize::Small)
                    .color(LabelColor::Muted)
                    .render(theme),
            )
    }
}

pub struct ListSeparator;

impl ListSeparator {
    pub fn render(self, theme: &Theme) -> Div {
        Divider::horizontal()
            .muted(true)
            .render(theme)
            .my(DynamicSpacing::Base06.for_density(theme.ui_density))
    }
}
