//! Interactive control components for plugin views.

use super::{clean_text, icon_svg, node, slot};
use crate::components::{self, Switch};
use crate::markdown::{Markdown, MarkdownStyle};
use crate::plugin::tree::Node;
use crate::plugin::view::{InputState, PluginView};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{self, ActiveThemeExt};
use gpui::{div, prelude::*, px, AnyElement, Context, IntoElement, MouseButton, Window};
use serde_json::Value;

pub(super) fn render(
    view: &mut PluginView,
    id: u64,
    found: &Node,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let el = match found.kind.as_str() {
        "Button" => {
            let label = clean_text(found.text("label").unwrap_or_default());
            let disabled = found.flag("disabled") || found.flag("loading");
            let on_click = found.callback("onClick");
            let icon = found
                .text("icon")
                .map(|name| icon_svg(name, theme::ICON_SMALL, theme.controls.ink));
            let variant = found.text("variant").unwrap_or("outline");
            let mut btn = match variant {
                "primary" => components::primary_button(("plugin-btn", id), label, &theme),
                "muted" => components::muted_button(("plugin-btn", id), None, label, &theme),
                _ => components::button(("plugin-btn", id), None, label, &theme),
            };
            if let Some(icon_el) = icon {
                btn = btn.child(icon_el);
            }
            if disabled {
                btn = btn.opacity(0.5);
            } else if let Some(cb) = on_click {
                btn = btn.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, cx| {
                        view.event(cb, Vec::new(), cx);
                    }),
                );
            }
            btn.into_any_element()
        }
        "IconButton" => {
            let name = found.text("icon").unwrap_or("puzzle");
            let disabled = found.flag("disabled");
            let on_click = found.callback("onClick");
            let mut btn = div()
                .id(("plugin-ibtn", id))
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded(theme::RADIUS_MD)
                .child(icon_svg(name, theme::ICON_SMALL, theme.text_muted));
            if let Some(tip) = found.text("tooltip") {
                btn = btn.tooltip(components::tooltip(clean_text(tip)));
            }
            if disabled {
                btn = btn.opacity(0.45);
            } else {
                btn = btn.cursor_pointer().hover(|s| s.bg(theme.control_hover()));
                if let Some(cb) = on_click {
                    btn = btn.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, _, cx| {
                            view.event(cb, Vec::new(), cx);
                        }),
                    );
                }
            }
            btn.into_any_element()
        }
        "SearchInput" | "TextInput" => {
            let is_search = found.kind == "SearchInput";
            let placeholder = clean_text(found.text("placeholder").unwrap_or(if is_search {
                "Search..."
            } else {
                ""
            }));
            let prop_val = found.text("value").unwrap_or_default().to_string();
            let prop_ver = found.number("version").unwrap_or(0.0) as u64;
            let secret = found.flag("secret");
            let on_change = found.callback("onChange");
            let on_submit = found.callback("onSubmit");

            let entity = ensure_input(
                view,
                id,
                placeholder,
                prop_val,
                prop_ver,
                secret,
                on_change,
                on_submit,
                cx,
            );
            div()
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .h(px(30.))
                .px(px(8.))
                .gap(px(6.))
                .rounded(theme::RADIUS_MD)
                .bg(theme.controls.input_fill)
                .border_1()
                .border_color(theme.control_border())
                .children(
                    is_search.then(|| icon_svg("search", theme::ICON_SMALL, theme.text_muted)),
                )
                .child(div().flex_1().min_w_0().child(entity))
                .into_any_element()
        }
        "MarkdownComposer" => {
            let placeholder = clean_text(found.text("placeholder").unwrap_or("Write markdown..."));
            let prop_val = found.text("value").unwrap_or_default().to_string();
            let prop_ver = found.number("version").unwrap_or(0.0) as u64;
            let submit_label = clean_text(found.text("submitLabel").unwrap_or("Submit"));
            let on_change = found.callback("onChange");
            let on_submit = found.callback("onSubmit");
            let previewing = view.previews.contains(&id);

            let entity = ensure_input(
                view,
                id,
                placeholder,
                prop_val,
                prop_ver,
                false,
                on_change,
                on_submit,
                cx,
            );
            let current_text = entity.read(cx).text().to_string();
            let body = if previewing {
                Markdown::new(&current_text).render_with_matches(
                    ("plugin-composer-preview", id),
                    &theme,
                    &MarkdownStyle::default(),
                    &|_| Default::default(),
                )
            } else {
                div()
                    .w_full()
                    .min_h(px(64.))
                    .p(px(8.))
                    .child(entity)
                    .into_any_element()
            };

            div()
                .flex()
                .flex_col()
                .w_full()
                .rounded(theme::RADIUS_MD)
                .bg(theme.controls.input_fill)
                .border_1()
                .border_color(theme.control_border())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(8.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(theme.hairline())
                        .child(
                            div()
                                .id(("plugin-comp-toggle", id))
                                .text_size(theme::TEXT_SMALL)
                                .text_color(theme.text_muted)
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |view, _, _, cx| {
                                        if !view.previews.remove(&id) {
                                            view.previews.insert(id);
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child(if previewing { "Write" } else { "Preview" }),
                        )
                        .child(
                            components::primary_button(
                                ("plugin-comp-submit", id),
                                submit_label,
                                &theme,
                            )
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |view, _, _, cx| {
                                    if let Some(cb) = on_submit {
                                        let val = view
                                            .inputs
                                            .get(&id)
                                            .map(|st| st.entity.read(cx).text().to_string())
                                            .unwrap_or_default();
                                        view.event(cb, vec![Value::String(val)], cx);
                                    }
                                }),
                            ),
                        ),
                )
                .child(body)
                .into_any_element()
        }
        "Switch" => {
            let checked = found.flag("checked");
            let disabled = found.flag("disabled");
            let label = found.text("label").map(clean_text);
            let on_change = found.callback("onChange");
            let sw = Switch {
                id: format!("plugin-switch-{id}").into(),
                checked,
                enabled: !disabled,
                animate: true,
            }
            .render(&theme);
            let mut row = div()
                .id(("plugin-switch-wrap", id))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(sw)
                .children(label.map(|l| {
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text)
                        .child(l)
                }));
            if !disabled {
                row = row.cursor_pointer();
                if let Some(cb) = on_change {
                    row = row.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, _, cx| {
                            view.event(cb, vec![Value::Bool(!checked)], cx);
                        }),
                    );
                }
            }
            row.into_any_element()
        }
        "Select" | "FilterMenu" | "CandidatePicker" => {
            let options = found
                .props
                .get("options")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let current = found
                .text("value")
                .or_else(|| found.text("selected"))
                .map(clean_text);
            let label = current
                .clone()
                .or_else(|| found.text("label").map(clean_text))
                .or_else(|| found.text("placeholder").map(clean_text))
                .unwrap_or_else(|| "Select...".to_string());
            let is_open = view.open.contains(&id);
            let on_change = found
                .callback("onChange")
                .or_else(|| found.callback("onApply"));

            let trigger = div()
                .id(("plugin-select", id))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .h(px(28.))
                .px(px(10.))
                .rounded(theme::RADIUS_MD)
                .bg(theme.control_fill())
                .border_1()
                .border_color(theme.control_border())
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, cx| {
                        if !view.open.remove(&id) {
                            view.open.insert(id);
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text)
                        .child(label),
                )
                .child(icon_svg(
                    "chevron-down",
                    theme::ICON_XSMALL,
                    theme.text_muted,
                ));

            let menu = is_open.then(|| {
                components::menu_surface(&theme).mt(px(4.)).children(
                    options.iter().enumerate().map(|(idx, opt)| {
                        let opt_val = opt
                            .get("value")
                            .or_else(|| opt.get("id"))
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let opt_label = clean_text(
                            opt.get("label")
                                .and_then(|v| v.as_str())
                                .unwrap_or(&opt_val),
                        );
                        let is_sel = current.as_deref() == Some(opt_val.as_str());
                        components::menu_choice(
                            ("plugin-opt", id * 1000 + idx as u64),
                            is_sel,
                            &theme,
                        )
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |view, _, _, cx| {
                                view.open.remove(&id);
                                if let Some(cb) = on_change {
                                    view.event(cb, vec![Value::String(opt_val.clone())], cx);
                                }
                                cx.notify();
                            }),
                        )
                        .child(opt_label)
                    }),
                )
            });

            div()
                .flex()
                .flex_col()
                .child(trigger)
                .children(menu)
                .into_any_element()
        }
        "Menu" => {
            let trigger = slot(view, found, "trigger", window, cx);
            let is_open = view.open.contains(&id);
            let children: Vec<AnyElement> = found
                .children
                .iter()
                .map(|c| node(view, *c, window, cx))
                .collect();
            div()
                .flex()
                .flex_col()
                .children(trigger.map(|tr| {
                    div()
                        .id(("plugin-menu-trigger", id))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |view, _, _, cx| {
                                if !view.open.remove(&id) {
                                    view.open.insert(id);
                                }
                                cx.notify();
                            }),
                        )
                        .child(tr)
                }))
                .children(is_open.then(|| {
                    components::menu_surface(&theme)
                        .mt(px(4.))
                        .children(children)
                }))
                .into_any_element()
        }
        "MenuItem" => {
            let label = clean_text(found.text("label").unwrap_or_default());
            let disabled = found.flag("disabled");
            let on_click = found.callback("onClick");
            let mut item = components::menu_item(("plugin-mitem", id), "dot", label, &theme);
            if disabled {
                item = item.opacity(0.45);
            } else if let Some(cb) = on_click {
                item = item.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, _, cx| {
                        view.open.clear();
                        view.event(cb, Vec::new(), cx);
                        cx.notify();
                    }),
                );
            }
            item.into_any_element()
        }
        _ => return None,
    };
    Some(el)
}

#[allow(clippy::too_many_arguments)]
fn ensure_input(
    view: &mut PluginView,
    id: u64,
    placeholder: String,
    prop_val: String,
    prop_ver: u64,
    secret: bool,
    on_change: Option<u64>,
    on_submit: Option<u64>,
    cx: &mut Context<PluginView>,
) -> gpui::Entity<TextInput> {
    if let Some(state) = view.inputs.get_mut(&id) {
        if prop_ver > state.version {
            state.version = prop_ver;
            state.entity.update(cx, |input, cx| {
                if input.text() != prop_val {
                    input.set_text(prop_val, cx);
                }
            });
        }
        return state.entity.clone();
    }

    let entity = cx.new(|cx| {
        let mut input = if secret {
            TextInput::secret(placeholder, cx)
        } else {
            TextInput::new(placeholder, cx)
        };
        if !prop_val.is_empty() {
            input.set_text(prop_val, cx);
        }
        input
    });
    let sub = cx.subscribe(
        &entity,
        move |view, input, event: &TextInputEvent, cx| match event {
            TextInputEvent::Changed => {
                let text = input.read(cx).text().to_string();
                let next_ver = if let Some(st) = view.inputs.get_mut(&id) {
                    st.version = st.version.saturating_add(1);
                    st.version
                } else {
                    1
                };
                if let Some(cb) = view
                    .tree
                    .get(id)
                    .and_then(|n| n.callback("onChange"))
                    .or(on_change)
                {
                    view.event(cb, vec![Value::String(text), Value::from(next_ver)], cx);
                }
            }
            TextInputEvent::Confirmed => {
                let text = input.read(cx).text().to_string();
                if let Some(cb) = view
                    .tree
                    .get(id)
                    .and_then(|n| n.callback("onSubmit"))
                    .or(on_submit)
                {
                    view.event(cb, vec![Value::String(text)], cx);
                }
            }
            TextInputEvent::Cancelled => {}
        },
    );
    view.inputs.insert(
        id,
        InputState {
            entity: entity.clone(),
            version: prop_ver,
            _subscription: sub,
        },
    );
    entity
}
