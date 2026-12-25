use gpui::{prelude::*, ClickEvent, Context, Div};
use std::rc::Rc;

use super::{field_frame, Button, ButtonSize, Change, DynamicSpacing, SettingsPage, Theme};

/// A compact set of mutually exclusive settings values.
pub(super) struct SegmentedControl<'a, T> {
    pub(super) id: &'static str,
    pub(super) options: &'a [(T, &'static str)],
    pub(super) selected: T,
}

impl<T: Copy + PartialEq + 'static> SegmentedControl<'_, T> {
    pub(super) fn render(
        self,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
        change: impl Fn(T, &mut SettingsPage, &mut Context<SettingsPage>) + 'static,
    ) -> Div {
        let Self {
            id,
            options,
            selected,
        } = self;
        let change: Change<T> = Rc::new(change);
        field_frame(false, theme)
            .flex_none()
            .gap(theme.spacing(DynamicSpacing::Base02))
            .px(theme.spacing(DynamicSpacing::Base02))
            .children(options.iter().enumerate().map(|(index, (value, label))| {
                let value = *value;
                let is_selected = value == selected;
                let change = change.clone();
                Button::new((id, index), *label)
                    .size(ButtonSize::Compact)
                    .toggled(is_selected)
                    .render(theme)
                    .role(gpui::Role::RadioButton)
                    .when(is_selected, |segment| {
                        segment.font_weight(gpui::FontWeight::SEMIBOLD)
                    })
                    .when(!is_selected, |segment| {
                        segment.text_color(theme.text_muted).on_click(cx.listener(
                            move |page, _: &ClickEvent, _, cx| {
                                page.open_dropdown = None;
                                page.preference_menu = None;
                                change(value, page, cx);
                                cx.notify();
                            },
                        ))
                    })
            }))
    }
}
