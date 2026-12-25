use gpui::{
    div, prelude::*, px, AnyElement, ClickEvent, Context, FontWeight, HighlightStyle, MouseButton,
    SharedString, StyledText, Window,
};

use super::{context_label, ModelPickerDelegate, PickerEntry, MODEL_ROW_HEIGHT};
use crate::{
    components::{icon, tooltip, ProviderInstanceIcon},
    engine::ModelChoice,
    picker::Picker,
    theme::{self, ActiveThemeExt},
};

pub(super) struct ModelListRow<'a> {
    pub model: &'a ModelChoice,
    pub ix: usize,
    pub entry: &'a PickerEntry,
    pub highlighted: bool,
    pub current: bool,
    pub favorites_tab: bool,
}

impl ModelListRow<'_> {
    pub fn render(
        self,
        window: &Window,
        cx: &mut Context<Picker<ModelPickerDelegate>>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let highlight = HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let highlights = self
            .entry
            .highlights
            .iter()
            .map(|range| (range.clone(), highlight));
        let group = SharedString::from(format!("model-row-{}", self.ix));
        let is_favorite = self.entry.is_favorite;
        let toggle_model = self.model.clone();
        let star_size = if window.viewport_size().width < px(640.) {
            14.
        } else {
            12.
        };
        let description = if self.model.context_window > 0 {
            format!(
                "{} · {} · {} context",
                self.model.name,
                self.model.provider_name,
                context_label(self.model.context_window)
            )
        } else {
            format!("{} · {}", self.model.name, self.model.provider_name)
        };

        let row_hover = theme.control_hover();
        let row_active = theme.control_active();
        let star_hover = theme.control_hover();
        let star_active = theme.control_active();
        let hairline = theme.hairline();
        let badge_fill = theme.badge_fill();

        div()
            .id(("model-option", self.ix))
            .role(gpui::Role::ListBoxOption)
            .aria_label(format!("{}, {}", self.model.name, self.model.provider_name))
            .aria_selected(self.current)
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(MODEL_ROW_HEIGHT))
            .mx(px(4.))
            .mb(px(2.))
            .px(px(8.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(if self.highlighted {
                hairline
            } else {
                gpui::transparent_black()
            })
            .when(self.highlighted, |row| row.bg(row_active))
            .when(!self.highlighted, |row| row.hover(move |s| s.bg(row_hover)))
            .active(move |s| s.bg(row_active))
            .child(
                ProviderInstanceIcon::provider(&self.model.provider, &self.model.provider_name)
                    .render(px(16.), &theme),
            )
            .debug_selector({
                let ix = self.ix;
                move || format!("model-option-{ix}")
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .id(("model-name", self.ix))
                            .min_w_0()
                            .truncate()
                            .tooltip(tooltip(description))
                            .text_size(px(14.))
                            .text_color(theme.text)
                            .font_weight(FontWeight::NORMAL)
                            .child(
                                StyledText::new(SharedString::from(self.model.name.clone()))
                                    .with_highlights(highlights),
                            ),
                    )
                    .when(self.current, |name| {
                        name.child(icon("check", px(14.), theme.controls.ink))
                    }),
            )
            .child(
                div()
                    .id(("toggle-favorite", self.ix))
                    .role(gpui::Role::Button)
                    .aria_label(if is_favorite {
                        "Remove from favorites"
                    } else {
                        "Add to favorites"
                    })
                    .aria_toggled(is_favorite.into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(theme::RADIUS_SM)
                    .cursor_pointer()
                    .when(
                        !self.highlighted && (!is_favorite || self.favorites_tab),
                        |star| star.invisible().group_hover(group, |star| star.visible()),
                    )
                    .hover(move |style| style.bg(star_hover))
                    .active(move |style| style.bg(star_active))
                    .tooltip(tooltip(if is_favorite {
                        "Remove from favorites"
                    } else {
                        "Add to favorites"
                    }))
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |picker, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        picker.delegate.toggle_favorite(&toggle_model);
                        picker.refresh_preserving_scroll(window, cx);
                    }))
                    .child(icon(
                        if is_favorite { "star-filled" } else { "star" },
                        px(star_size),
                        if is_favorite {
                            theme.warning()
                        } else {
                            theme.controls.ink
                        },
                    )),
            )
            .when(self.ix < 9, |row| {
                row.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .h(px(20.))
                        .min_w(px(20.))
                        .px(px(4.))
                        .rounded(theme::RADIUS_SM)
                        .border_1()
                        .border_color(hairline)
                        .bg(badge_fill)
                        .text_size(px(12.))
                        .text_color(theme.controls.ink)
                        .font_weight(FontWeight::MEDIUM)
                        .child(format!("⌘{}", self.ix + 1)),
                )
            })
            .into_any_element()
    }
}
