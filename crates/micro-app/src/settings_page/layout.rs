use super::*;
use crate::components::UI_LABEL_LINE_HEIGHT;

pub(super) fn group_caption(title: impl Into<SharedString>, theme: &Theme) -> impl IntoElement {
    div()
        .px(theme.spacing(DynamicSpacing::Base16))
        .min_h(ButtonSize::Medium.rems())
        .mb(theme.spacing(DynamicSpacing::Base08))
        .flex()
        .items_center()
        .text_size(LabelSize::Large.rems())
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.text)
        .child(title.into())
}

pub(super) fn card(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(RADIUS_LG)
        .border_1()
        .border_color(theme.border_variant)
        .bg(theme.panel_background)
}

pub(super) struct SettingsGroup;

impl SettingsGroup {
    pub(super) fn render(rows: Vec<AnyElement>, theme: &Theme) -> Div {
        let separator = theme.border_variant;
        card(theme).children(rows.into_iter().enumerate().map(move |(index, row)| {
            div()
                .when(index > 0, |wrapper| {
                    wrapper.border_t_1().border_color(separator)
                })
                .child(row)
        }))
    }
}

pub(super) struct SettingsSection;

impl SettingsSection {
    pub(super) fn render(
        title: impl Into<SharedString>,
        rows: Vec<AnyElement>,
        theme: &Theme,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .child(group_caption(title, theme))
            .child(SettingsGroup::render(rows, theme))
    }
}

pub(super) struct SettingsRow;

impl SettingsRow {
    pub(super) fn render(
        label: impl Into<SharedString>,
        description: impl Into<SharedString>,
        theme: &Theme,
    ) -> Div {
        let description = description.into();
        Self::render_with_description(
            label,
            (!description.is_empty()).then_some(description),
            theme,
        )
    }

    pub(super) fn render_with_description(
        label: impl Into<SharedString>,
        description: Option<impl IntoElement>,
        theme: &Theme,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(theme.spacing(DynamicSpacing::Base16))
            .px(theme.spacing(DynamicSpacing::Base16))
            .py(theme.spacing(DynamicSpacing::Base12))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .child(
                        div()
                            .text_size(LabelSize::Default.rems())
                            .line_height(UI_LABEL_LINE_HEIGHT)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child(label.into()),
                    )
                    .when_some(description, |text, description| {
                        text.child(
                            div()
                                .text_size(LabelSize::Small.rems())
                                .line_height(relative(1.375))
                                .text_color(theme.text_muted)
                                .child(description),
                        )
                    }),
            )
    }
}
