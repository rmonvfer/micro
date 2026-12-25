//! Native elements for the nodes of a plugin view.
//!
//! Every kind in the component catalog is drawn from the theme and the app's own components, so a
//! plugin's views look and behave like the rest of the app. A kind this file does not know is
//! shown as a plain notice rather than breaking the view.

mod content;
mod controls;
mod feedback;
mod layout;
mod lists;

use super::tree::Node;
use super::view::PluginView;
use crate::assets::Assets;
use crate::theme::{self, ActiveThemeExt, Theme};
use gpui::{div, prelude::*, px, svg, AnyElement, Context, Hsla, IntoElement, Pixels, Svg, Window};
use serde_json::Value;

/// The view's root, or a notice when it failed or has not been drawn.
pub(crate) fn root(
    view: &mut PluginView,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> AnyElement {
    let theme = cx.theme().clone();
    if let Some(error) = view.error.clone() {
        return div()
            .p(px(16.))
            .text_size(theme::TEXT_DEFAULT)
            .text_color(theme.error_foreground())
            .child(format!("This view failed: {}", error.message))
            .into_any_element();
    }
    match view.tree.root() {
        Some(id) => node(view, id, window, cx),
        None => super::view::placeholder(),
    }
}

/// One node as an element.
pub(crate) fn node(
    view: &mut PluginView,
    id: u64,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> AnyElement {
    let Some(found) = view.tree.get(id).cloned() else {
        return div().into_any_element();
    };
    kind(view, id, &found, window, cx)
}

/// The slot a node's prop names, as an element, or nothing.
pub(crate) fn slot(
    view: &mut PluginView,
    parent: &Node,
    name: &str,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> Option<AnyElement> {
    let id = parent.slot(name)?;
    Some(node(view, id, window, cx))
}

fn kind(
    view: &mut PluginView,
    id: u64,
    found: &Node,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> AnyElement {
    if let Some(el) = layout::render(view, id, found, window, cx) {
        return el;
    }
    if let Some(el) = lists::render(view, id, found, window, cx) {
        return el;
    }
    if let Some(el) = content::render(view, id, found, window, cx) {
        return el;
    }
    if let Some(el) = controls::render(view, id, found, window, cx) {
        return el;
    }
    if let Some(el) = feedback::render(view, id, found, window, cx) {
        return el;
    }
    let theme = cx.theme().clone();
    div()
        .text_size(theme::TEXT_SMALL)
        .text_color(theme.text_muted)
        .child(format!("[{}]", clean_text(&found.kind)))
        .into_any_element()
}

pub(super) fn clean_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

pub(super) fn space_px(val: Option<f64>, default: f32) -> f32 {
    match val.map(|v| v as i64) {
        Some(0) => 0.0,
        Some(1) => 4.0,
        Some(2) => 8.0,
        Some(3) => 12.0,
        Some(4) => 16.0,
        Some(5) => 20.0,
        Some(6) => 24.0,
        Some(8) => 32.0,
        Some(other) if other > 0 => (other as f32) * 4.0,
        _ => default,
    }
}

pub(super) fn tone_color(tone: Option<&str>, theme: &Theme) -> Hsla {
    match tone {
        Some("muted") => theme.text_muted,
        Some("accent") | Some("info") => theme.text_accent,
        Some("success") => theme.success(),
        Some("warning") => theme.warning(),
        Some("danger") => theme.error_foreground(),
        _ => theme.text,
    }
}

pub(super) fn tone_surface(tone: Option<&str>, theme: &Theme) -> Hsla {
    match tone {
        Some("accent") | Some("info") => theme.surface.blend(theme.text_accent.opacity(0.12)),
        Some("success") => theme.surface.blend(theme.success().opacity(0.12)),
        Some("warning") => theme.surface.blend(theme.warning().opacity(0.12)),
        Some("danger") => theme.error_surface(),
        _ => theme.badge_fill(),
    }
}

pub(super) fn icon_svg(name: &str, size: Pixels, color: Hsla) -> Svg {
    let icon_name = if Assets::has_icon(name) {
        name
    } else {
        "puzzle"
    };
    svg()
        .path(format!("icons/{icon_name}.svg"))
        .flex_none()
        .size(size)
        .text_color(color)
}

#[allow(dead_code)]
pub(super) fn emit_cb(
    view: &PluginView,
    node: &Node,
    prop: &str,
    args: Vec<Value>,
    cx: &mut Context<PluginView>,
) {
    if let Some(cb) = node.callback(prop) {
        view.event(cb, args, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SettingsStore;
    use crate::theme;
    use gpui::TestAppContext;
    use micro_extensions::{GuiOp, GuiPatch};
    use serde_json::json;

    #[test]
    fn clean_text_strips_control_chars_except_newlines_and_tabs() {
        assert_eq!(clean_text("hello\x00world\r\n\t!"), "helloworld\n\t!");
    }

    #[test]
    fn space_px_maps_design_scale() {
        assert_eq!(space_px(Some(0.0), 8.0), 0.0);
        assert_eq!(space_px(Some(2.0), 8.0), 8.0);
        assert_eq!(space_px(Some(4.0), 8.0), 16.0);
        assert_eq!(space_px(None, 12.0), 12.0);
    }

    #[test]
    fn plugin_view_renders_catalog_nodes_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(dir.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
        });
        let (view, cx) = app.add_window_view(|_, _| PluginView::new("test-view", None));
        cx.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.apply(
                    &GuiPatch {
                        instance_id: "test-view".into(),
                        seq: 1,
                        ops: vec![
                            GuiOp::Create {
                                id: 1,
                                kind: "Page".into(),
                                props: json!({ "gap": 2 }),
                            },
                            GuiOp::Create {
                                id: 2,
                                kind: "PageHeader".into(),
                                props: json!({ "title": "Issues", "subtitle": "Repo" }),
                            },
                            GuiOp::Create {
                                id: 3,
                                kind: "Alert".into(),
                                props: json!({ "tone": "info", "title": "Ready", "text": "All good" }),
                            },
                            GuiOp::Create {
                                id: 4,
                                kind: "Button".into(),
                                props: json!({ "label": "Refresh", "variant": "primary" }),
                            },
                            GuiOp::SetChildren {
                                id: 1,
                                children: vec![2, 3, 4],
                            },
                            GuiOp::Root { id: 1 },
                        ],
                    },
                    cx,
                );
            });
        });
        cx.run_until_parked();
        cx.read(|cx| {
            assert!(view.read(cx).is_drawn());
            assert_eq!(view.read(cx).tree.len(), 4);
        });
    }
}
