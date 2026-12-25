use super::*;

pub(super) struct ThemeWireframe<'a> {
    pub light: &'a Preview,
    pub dark: &'a Preview,
    pub mode: ColorScheme,
}

impl ThemeWireframe<'_> {
    pub(super) fn render(self) -> gpui::Img {
        let Self { light, dark, mode } = self;
        let panes = match mode {
            ColorScheme::Light => pane(light),
            ColorScheme::Dark => pane(dark),
            ColorScheme::System => format!(
                r#"<g clip-path="url(#left)">{}</g><g clip-path="url(#right)">{}</g>"#,
                pane(light),
                pane(dark)
            ),
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="140" viewBox="0 0 240 140" preserveAspectRatio="none"><defs><clipPath id="left"><rect width="119" height="140"/></clipPath><clipPath id="right"><rect x="121" width="119" height="140"/></clipPath></defs>{panes}</svg>"#
        );
        preview_image(svg)
            .w_full()
            .h(px(140.))
            .object_fit(gpui::ObjectFit::Fill)
    }
}

fn pane(p: &Preview) -> String {
    let Preview {
        canvas,
        sidebar,
        surface,
        accent_surface,
        message_surface,
        action,
        ..
    } = p;
    format!(
        r##"
    <rect width="240" height="140" fill="{canvas}"/>
    <rect width="52.8" height="140" fill="{sidebar}"/><path d="M52.3 0v140" stroke="#7f7f7f" stroke-opacity=".25"/>
    <rect x="7.2" y="11.2" width="38.4" height="11.2" rx="4" fill="{surface}" stroke="#7f7f7f" stroke-opacity=".25"/>
    <rect x="7.2" y="30.8" width="38.4" height="9.8" rx="4" fill="{accent_surface}"/>
    <g fill="{message_surface}">
      <rect x="7.2" y="44.8" width="38.4" height="9.8" rx="4" opacity=".7"/>
      <rect x="7.2" y="58.8" width="38.4" height="9.8" rx="4" opacity=".5"/>
      <rect x="115.2" y="15.4" width="57.6" height="12.6" rx="6"/>
    </g>
    <g fill="#7f7f7f" fill-opacity=".25"><rect x="64.8" y="39.2" width="81.6" height="7" rx="3"/><rect x="64.8" y="53.2" width="62.4" height="7" rx="3"/></g>
    <rect x="62.4" y="107.8" width="163.2" height="21" rx="5" fill="{surface}" stroke="#7f7f7f" stroke-opacity=".25"/>
    <rect x="67" y="115.6" width="55" height="5.5" rx="2.75" fill="#7f7f7f" fill-opacity=".18"/><circle cx="215.3" cy="118.3" r="6.1" fill="{action}"/>
    <rect x="180" y="12.8" width="48" height="64.4" rx="6" fill="#000" opacity=".08"/>
    <rect x="180" y="11.2" width="48" height="64.4" rx="6" fill="{surface}" stroke="#7f7f7f" stroke-opacity=".25"/>
    <circle cx="188" cy="24" r="2" fill="#34d399" opacity=".55"/><circle cx="188" cy="43.3" r="2" fill="{action}" opacity=".55"/><circle cx="188" cy="62.6" r="2" fill="#fbbf24" opacity=".55"/>
    <g fill="#7f7f7f" fill-opacity=".25"><rect x="194" y="22" width="20" height="4" rx="2"/><rect x="194" y="41.3" width="20" height="4" rx="2"/><rect x="194" y="60.6" width="20" height="4" rx="2"/></g>"##
    )
}
