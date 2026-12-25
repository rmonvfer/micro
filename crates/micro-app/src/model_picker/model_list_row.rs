use crate::components::TruncateText;
use gpui::{
    div, prelude::*, AnyElement, ClickEvent, Context, HighlightStyle, MouseButton, SharedString,
    StyledText, Window,
};

use super::{context_label, ModelPickerDelegate, PickerEntry};
use crate::{
    components::{icon, tooltip, KeyBinding, ListItem, ListItemSpacing, ProviderInstanceIcon},
    engine::ModelChoice,
    picker::Picker,
    theme::{sizes::RADIUS_SM, ActiveThemeExt, ButtonSize, DynamicSpacing, IconSize, LabelSize},
};

pub(super) struct ModelListRow<'a> {
    pub model: &'a ModelChoice,
    pub qualifier: Option<String>,
    pub ix: usize,
    pub entry: &'a PickerEntry,
    pub highlighted: bool,
    pub current: bool,
    pub favorites_tab: bool,
}

impl ModelListRow<'_> {
    pub fn render(
        self,
        _window: &Window,
        cx: &mut Context<Picker<ModelPickerDelegate>>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let highlight = HighlightStyle {
            color: Some(theme.text_accent),
            ..Default::default()
        };
        let highlights = self
            .entry
            .highlights
            .iter()
            .map(|range| (range.clone(), highlight));
        let is_favorite = self.entry.is_favorite;
        let toggle_model = self.model.clone();
        let qualified = format!("{}/{}", self.model.provider, self.model.id);
        let mut description = format!(
            "{} · {} · {qualified}",
            self.model.name, self.model.provider_name,
        );
        if self.model.context_window > 0 {
            description.push_str(&format!(
                " · {} context",
                context_label(self.model.context_window)
            ));
        }
        let accessible_name = self.qualifier.as_ref().map_or_else(
            || format!("{}, {}", self.model.name, self.model.provider_name),
            |qualifier| format!("{}, {qualifier}", self.model.name),
        );

        let star_hover = theme.ghost_hover;
        let star_active = theme.ghost_element_active;
        let favorite_label = if is_favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        };
        let reveal_favorite = !self.highlighted && (!is_favorite || self.favorites_tab);
        let favorite = div()
            .id(("toggle-favorite", self.ix))
            .role(gpui::Role::Button)
            .aria_label(favorite_label)
            .aria_toggled(is_favorite.into())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(ButtonSize::Compact.rems())
            .rounded(RADIUS_SM)
            .cursor_pointer()
            .when(self.ix < 9 && reveal_favorite, |star| {
                star.invisible()
                    .group_hover("list-item", |star| star.visible())
            })
            .hover(move |style| style.bg(star_hover))
            .active(move |style| style.bg(star_active))
            .tooltip(tooltip(favorite_label))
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
                IconSize::XSmall.rems(),
                if is_favorite {
                    theme.warning()
                } else {
                    theme.text_muted
                },
            ));

        ListItem::new(("model-option", self.ix))
            .spacing(ListItemSpacing::Sparse)
            .inset(true)
            .selected(self.highlighted)
            .start_slot(
                ProviderInstanceIcon::provider(&self.model.provider, &self.model.provider_name)
                    .render(IconSize::Medium.px(&theme), &theme),
            )
            .content(
                div()
                    .id(("model-name", self.ix))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .tooltip(tooltip(description))
                    .child(
                        div().min_w_0().truncate_text().child(
                            StyledText::new(SharedString::from(self.model.name.clone()))
                                .with_highlights(highlights),
                        ),
                    )
                    .children(self.qualifier.map(|qualifier| {
                        div()
                            .min_w_0()
                            .max_w(gpui::rems(8.))
                            .truncate_text()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child(qualifier)
                    }))
                    .when(self.current, |name| {
                        name.child(icon("check", IconSize::Small.rems(), theme.text_accent))
                    }),
            )
            .end_slot_on_hover(self.ix >= 9 && reveal_favorite)
            .end_slot(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .child(favorite)
                    .when(self.ix < 9, |end| {
                        end.child(KeyBinding::new(format!("cmd-{}", self.ix + 1)).render(&theme))
                    }),
            )
            .render(&theme)
            .role(gpui::Role::ListBoxOption)
            .aria_label(accessible_name)
            .aria_selected(self.current)
            .debug_selector({
                let ix = self.ix;
                move || format!("model-option-{ix}")
            })
            .into_any_element()
    }
}
