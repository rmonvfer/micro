use super::*;

pub(super) fn group_caption(title: impl Into<SharedString>, theme: &Theme) -> impl IntoElement {
    div()
        .px(px(16.))
        .min_h(px(28.))
        .mb(px(10.))
        .flex()
        .items_center()
        .text_size(px(16.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.text)
        .child(title.into())
}

pub(super) fn card(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(theme::RADIUS_LG)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.card_surface())
}

pub(super) struct SettingsGroup;

impl SettingsGroup {
    pub(super) fn render(rows: Vec<AnyElement>, theme: &Theme) -> Div {
        let separator = theme.hairline();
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
            .gap(px(32.))
            .px(px(16.))
            .py(px(12.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .min_h(px(20.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(label.into()),
                    )
                    .when_some(description, |text, description| {
                        text.child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .text_color(theme.text_muted)
                                .child(description),
                        )
                    }),
            )
    }
}
