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
                .h(px(40.))
                .gap(px(6.))
                .px(px(16.))
                .text_size(px(12.))
                .text_color(theme.text_muted)
                .hover(move |row| row.bg(hover).text_color(hover_text))
                .child(icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    px(14.),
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
                        .gap(px(12.))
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
                        .when(duration != 0, |row| {
                            row.child(
                                icon_button("reset-panel-animations", "rotate-ccw", theme)
                                    .aria_label("Reset panel animations to default")
                                    .on_click(|_, _, cx| {
                                        SettingsStore::update(cx, |s| {
                                            s.panel_animation_duration_ms = 0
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
            .h(px(40.))
            .p(px(4.))
            .overflow_hidden()
            .border_1()
            .border_color(theme.control_border())
            .rounded(theme::RADIUS_MD)
            .bg(theme.control_fill())
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(active))
            .child(
                div()
                    .w(px(16.) * progress)
                    .h_full()
                    .rounded(theme::RADIUS_SM)
                    .bg(theme.title_bar),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .px(px(4.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(3.))
                            .pt(px(4.))
                            .children([1., 0.8, 0.6].into_iter().enumerate().map(
                                |(index, width)| {
                                    div()
                                        .h(px(2.))
                                        .w(gpui::relative(width))
                                        .rounded(theme::RADIUS_SM)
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
                            .px(px(4.))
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
                    .rounded(theme::RADIUS_SM)
                    .bg(theme.badge_fill()),
            )
            .on_click(cx.listener(|page, _, _, cx| {
                page.animation_preview_open = !page.animation_preview_open;
                cx.notify();
            }))
    }
}
