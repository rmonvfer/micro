use super::*;
use crate::components::TruncateText;

/// A preview of the theme's canvas, accent surface, and action color.
pub(super) fn preset_card(candidate: Arc<Theme>, selected: bool, chrome: &Theme) -> Stateful<Div> {
    let light = candidate.appearance == Appearance::Light;
    let (accent_x, accent_y, action_x, action_y, middle_alpha) = if light {
        (72, 22, 18, 82, 0.72)
    } else {
        (28, 78, 82, 18, 0.62)
    };
    let base_target = if light {
        gpui::white()
    } else {
        gpui::rgb(0x09090b).into()
    };
    let rgb = |color: Hsla| u32::from(color.to_rgb()) >> 8;
    let canvas = rgb(candidate.surface.blend(base_target.opacity(0.2)));
    let accent = rgb(candidate.element_background);
    let action = rgb(candidate.text_accent);
    let preview = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="56" height="56" viewBox="0 0 56 56">
      <defs>
        <radialGradient id="accent" cx="{accent_x}%" cy="{accent_y}%" r="62%">
          <stop stop-color="#{accent:06x}"/>
          <stop offset=".48" stop-color="#{accent:06x}" stop-opacity="{middle_alpha}"/>
          <stop offset="1" stop-color="#{accent:06x}" stop-opacity="0"/>
        </radialGradient>
        <radialGradient id="action" cx="{action_x}%" cy="{action_y}%" r="60%">
          <stop stop-color="#{action:06x}" stop-opacity=".45"/>
          <stop offset="1" stop-color="#{action:06x}" stop-opacity="0"/>
        </radialGradient>
      </defs>
      <circle cx="28" cy="28" r="28" fill="#{canvas:06x}"/>
      <circle cx="28" cy="28" r="28" fill="url(#action)"/>
      <circle cx="28" cy="28" r="28" fill="url(#accent)"/>
    </svg>"##
    );
    let source = match candidate.source {
        ThemeSource::Bundled => None,
        ThemeSource::User => Some("Custom"),
        ThemeSource::Ghostty => Some("Ghostty"),
    };
    let hover = chrome.control_hover();
    let active_fill = chrome.control_active();
    let name = candidate.name.clone();
    div()
        .id(SharedString::from(format!("theme-card-{name}")))
        .flex()
        .flex_col()
        .min_w_0()
        .rounded(RADIUS_LG)
        .border_1()
        .border_color(if selected {
            chrome.text_accent
        } else {
            chrome.hairline()
        })
        .bg(if selected {
            active_fill
        } else {
            chrome.card_surface()
        })
        .cursor_pointer()
        .when(!selected, |card| card.hover(move |style| style.bg(hover)))
        .on_click(move |_: &ClickEvent, _, cx| {
            theme::select_theme(&name, cx);
        })
        .child(
            div()
                .flex()
                .justify_center()
                .items_center()
                .pt(chrome.spacing(DynamicSpacing::Base12))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(66.))
                        .rounded_full()
                        .border_1()
                        .border_color(if selected {
                            chrome.text_accent
                        } else {
                            gpui::transparent_black()
                        })
                        .child(
                            div()
                                .size(px(56.))
                                .rounded_full()
                                .overflow_hidden()
                                .border_1()
                                .border_color(chrome.hairline())
                                .child(
                                    gpui::img(Arc::new(gpui::Image::from_bytes(
                                        gpui::ImageFormat::Svg,
                                        preview.into_bytes(),
                                    )))
                                    .size_full(),
                                ),
                        )
                        .when(selected, |ring| {
                            ring.child(
                                div()
                                    .absolute()
                                    .bottom(px(1.))
                                    .right_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(18.))
                                    .rounded(RADIUS_SM)
                                    .bg(chrome.surface)
                                    .border_1()
                                    .border_color(chrome.hairline())
                                    .child(icon("check", IconSize::XSmall.rems(), chrome.text)),
                            )
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(chrome.spacing(DynamicSpacing::Base08))
                .px(chrome.spacing(DynamicSpacing::Base12))
                .pt(chrome.spacing(DynamicSpacing::Base08))
                .pb(chrome.spacing(DynamicSpacing::Base12))
                .child(
                    div()
                        .flex_1()
                        .truncate_text()
                        .text_size(LabelSize::Default.rems())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(candidate.name.clone()),
                )
                .children(source.map(|source| {
                    div()
                        .px(chrome.spacing(DynamicSpacing::Base06))
                        .py(chrome.spacing(DynamicSpacing::Base02))
                        .rounded(RADIUS_SM)
                        .border_1()
                        .border_color(chrome.hairline())
                        .bg(chrome.badge_fill())
                        .text_size(LabelSize::Small.rems())
                        .text_color(chrome.text_muted)
                        .child(source)
                })),
        )
}
