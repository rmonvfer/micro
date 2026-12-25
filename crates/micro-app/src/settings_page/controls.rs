use gpui::{div, prelude::*, px, ClickEvent, Context, Div};
use std::rc::Rc;

use super::{theme, Change, SettingsPage, Theme};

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
        let fill = theme.control_fill();
        let selected_border = theme.control_border();
        let hover = theme.control_hover();
        let pressed = theme.control_active();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.badge_fill())
            .children(options.iter().enumerate().map(|(index, (value, label))| {
                let value = *value;
                let is_selected = value == selected;
                let change = change.clone();
                div()
                    .id((id, index))
                    .role(gpui::Role::RadioButton)
                    .aria_label(*label)
                    .aria_toggled(gpui::Toggled::from(is_selected))
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .px(px(10.))
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .text_size(theme::TEXT_SMALL)
                    .map(|segment| {
                        if is_selected {
                            segment
                                .border_color(selected_border)
                                .bg(fill)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme.text)
                        } else {
                            segment
                                .border_color(gpui::transparent_black())
                                .cursor_pointer()
                                .text_color(theme.text_muted)
                                .hover(move |style| style.bg(hover))
                                .active(move |style| style.bg(pressed))
                                .on_click(cx.listener(move |page, _: &ClickEvent, _, cx| {
                                    page.open_dropdown = None;
                                    change(value, page, cx);
                                    cx.notify();
                                }))
                        }
                    })
                    .child(*label)
            }))
    }
}
