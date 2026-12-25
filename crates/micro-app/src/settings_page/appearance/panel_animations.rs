use super::*;

pub(super) fn advanced(
    page: &SettingsPage,
    settings: &Settings,
    theme: &Theme,
    window: &Window,
    cx: &mut Context<SettingsPage>,
) -> AnyElement {
    let open = page.appearance_advanced;
    let hover = theme.control_hover();
    let hover_text = theme.text;
    div()
        .child(
            div()
                .id("advanced-interface")
                .role(gpui::Role::Button)
                .aria_label("Advanced")
                .tab_index(0)
                .cursor_pointer()
                .flex()
                .items_center()
                .h(theme.spacing(DynamicSpacing::Base40))
                .gap(theme.spacing(DynamicSpacing::Base06))
                .px(theme.spacing(DynamicSpacing::Base16))
                .text_size(LabelSize::Small.rems())
                .text_color(theme.text_muted)
                .hover(move |row| row.bg(hover).text_color(hover_text))
                .child(icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    IconSize::Small.rems(),
                    theme.text_muted,
                ))
                .child("Advanced")
                .on_click(cx.listener(|page, _, _, cx| {
                    page.appearance_advanced = !page.appearance_advanced;
                    cx.notify();
                })),
        )
        .when(open, |advanced| {
            let duration = settings.panel_animation_duration_ms;
            advanced.child(
                page.setting_row(
                    "Panel animations",
                    "Set how fast panels open and close.",
                    theme,
                )
                .border_t_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base12))
                        .child(PanelAnimationsPreview::render(
                            page, duration, theme, window, cx,
                        ))
                        .child(slider(
                            "panel-animation-duration",
                            duration,
                            0,
                            400,
                            25,
                            " ms",
                            theme,
                            |settings, value| settings.panel_animation_duration_ms = value,
                        ))
                        .when(duration != crate::settings::PANEL_ANIMATION_MS, |row| {
                            row.child(
                                icon_button("reset-panel-animations", "rotate-ccw", theme)
                                    .aria_label("Reset panel animations to default")
                                    .on_click(|_, _, cx| {
                                        SettingsStore::update(cx, |s| {
                                            s.panel_animation_duration_ms =
                                                crate::settings::PANEL_ANIMATION_MS
                                        })
                                    }),
                            )
                        }),
                ),
            )
        })
        .into_any_element()
}

struct PanelAnimationsPreview;

impl PanelAnimationsPreview {
    fn render(
        page: &SettingsPage,
        duration: u16,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> impl IntoElement {
        let mut motion = page.animation_preview.get();
        let progress = motion.frame(
            page.animation_preview_open,
            if cx.reduce_motion() { 0 } else { duration },
            window,
            cx,
        );
        page.animation_preview.set(motion);
        let ink = theme.text_muted;
        let hover = theme.control_hover();
        let active = theme.control_active();
        div()
            .id("panel-animations-preview")
            .role(gpui::Role::Button)
            .aria_label("Replay panel animation preview")
            .tab_index(0)
            .cursor_pointer()
            .flex()
            .w(px(90.))
            .h(theme.spacing(DynamicSpacing::Base40))
            .p(theme.spacing(DynamicSpacing::Base04))
            .overflow_hidden()
            .border_1()
            .border_color(theme.control_border())
            .rounded(RADIUS_MD)
            .bg(theme.control_fill())
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(active))
            .child(
                div()
                    .w(px(16.) * progress)
                    .h_full()
                    .rounded(RADIUS_SM)
                    .bg(theme.title_bar),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .px(theme.spacing(DynamicSpacing::Base04))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(theme.spacing(DynamicSpacing::Base03))
                            .pt(theme.spacing(DynamicSpacing::Base04))
                            .children([1., 0.8, 0.6].into_iter().enumerate().map(
                                |(index, width)| {
                                    div()
                                        .h(px(2.))
                                        .w(gpui::relative(width))
                                        .rounded(RADIUS_SM)
                                        .bg(ink.opacity(0.25 - index as f32 * 0.05))
                                },
                            )),
                    )
                    .child(
                        div()
                            .h(px(8.) * progress)
                            .overflow_hidden()
                            .bg(theme.text.opacity(0.05))
                            .flex()
                            .items_center()
                            .px(theme.spacing(DynamicSpacing::Base04))
                            .child(
                                div()
                                    .w(gpui::relative(0.67))
                                    .h(px(1.))
                                    .bg(ink.opacity(0.25)),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(20.) * progress)
                    .h_full()
                    .rounded(RADIUS_SM)
                    .bg(theme.badge_fill()),
            )
            .on_click(cx.listener(|page, _, _, cx| {
                page.animation_preview_open = !page.animation_preview_open;
                cx.notify();
            }))
    }
}
