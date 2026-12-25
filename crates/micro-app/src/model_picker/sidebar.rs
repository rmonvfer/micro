use std::collections::BTreeMap;

use gpui::{
    div, prelude::*, px, AnyElement, ClickEvent, Context, DismissEvent, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, ScrollHandle, Window,
};

use super::{ModelPickerDelegate, ModelTab, MENU_RADIUS};
use crate::{
    components::{icon, tooltip, ProviderInstanceIcon},
    engine::ModelChoice,
    picker::Picker,
    theme::{self, ActiveThemeExt},
};

pub(super) struct ModelPickerSidebar {
    pub providers: Vec<(String, String)>,
    focus: FocusHandle,
    cursor: usize,
    scroll: ScrollHandle,
}

impl ModelPickerSidebar {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            providers: Vec::new(),
            focus,
            cursor: 0,
            scroll: ScrollHandle::new(),
        }
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub fn has_focus(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn set_providers(&mut self, models: &[ModelChoice]) {
        self.providers = models
            .iter()
            .map(|model| (model.provider.clone(), model.provider_name.clone()))
            .collect::<BTreeMap<_, _>>()
            .into_iter()
            .collect();
    }

    pub fn focus_selected(
        &mut self,
        selected: &ModelTab,
        window: &mut Window,
        cx: &mut Context<Picker<ModelPickerDelegate>>,
    ) {
        self.cursor = self.index_of(selected);
        self.scroll_to_cursor();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn index_of(&self, tab: &ModelTab) -> usize {
        match tab {
            ModelTab::Favorites => 0,
            ModelTab::Provider(id) => self
                .providers
                .iter()
                .position(|(provider, _)| provider == id)
                .map_or(0, |index| index + 1),
        }
    }

    fn scroll_to_cursor(&self) {
        if self.cursor <= self.providers.len() {
            // The separator follows Favorites in the scrolling list.
            self.scroll
                .scroll_to_item(if self.cursor == 0 { 0 } else { self.cursor + 1 });
        }
    }

    pub fn adjacent(
        picker: &mut Picker<ModelPickerDelegate>,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Picker<ModelPickerDelegate>>,
    ) {
        let sidebar = &picker.delegate.sidebar;
        if sidebar.providers.is_empty() {
            return;
        }
        let current = sidebar.index_of(&picker.delegate.tab);
        let count = sidebar.providers.len() + 1;
        let next = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
        picker.clear_query(cx);
        picker.delegate.sidebar.cursor = next;
        picker.delegate.sidebar.scroll_to_cursor();
        Self::activate(next, picker, window, cx);
    }

    fn activate(
        index: usize,
        picker: &mut Picker<ModelPickerDelegate>,
        window: &mut Window,
        cx: &mut Context<Picker<ModelPickerDelegate>>,
    ) {
        let sidebar = &picker.delegate.sidebar;
        let tab = if index == 0 {
            ModelTab::Favorites
        } else if let Some((id, _)) = sidebar.providers.get(index - 1) {
            ModelTab::Provider(id.clone())
        } else {
            picker.delegate.open_providers(cx);
            return;
        };
        picker.delegate.tab = tab;
        picker.refresh(window, cx);
        window.focus(&picker.focus_handle(cx), cx);
    }

    fn key_down(
        picker: &mut Picker<ModelPickerDelegate>,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Picker<ModelPickerDelegate>>,
    ) {
        let key = &event.keystroke;
        if key.modifiers.modified() {
            return;
        }
        let sidebar = &mut picker.delegate.sidebar;
        let count = sidebar.providers.len() + 2;
        match key.key.as_str() {
            "up" => sidebar.cursor = (sidebar.cursor + count - 1) % count,
            "down" => sidebar.cursor = (sidebar.cursor + 1) % count,
            "home" => sidebar.cursor = 0,
            "end" => sidebar.cursor = count - 1,
            "right" | "tab" => window.focus(&picker.focus_handle(cx), cx),
            "enter" | "space" => Self::activate(sidebar.cursor, picker, window, cx),
            "escape" => cx.emit(DismissEvent),
            _ => return,
        };
        picker.delegate.sidebar.scroll_to_cursor();
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    pub fn render(
        &self,
        selected: &ModelTab,
        window: &Window,
        cx: &mut Context<Picker<ModelPickerDelegate>>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let focused = self.focus.is_focused(window);
        let button = |index: usize,
                      active: bool,
                      label: String,
                      mark: AnyElement,
                      cx: &mut Context<Picker<ModelPickerDelegate>>| {
            let cursor_focused = focused && self.cursor == index;
            let selected_row = active || cursor_focused;
            let hover_fill = theme.control_hover();
            let active_fill = theme.control_active();
            let hairline = theme.hairline();
            div()
                .id(if index > self.providers.len() {
                    gpui::ElementId::from("model-picker-settings")
                } else {
                    gpui::ElementId::from(("model-provider", index))
                })
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .when(index <= self.providers.len(), |row| {
                    row.aria_toggled(active.into())
                })
                .relative()
                .flex()
                .flex_none()
                .size(px(36.))
                .rounded(theme::RADIUS_MD)
                .border_1()
                .border_color(if cursor_focused {
                    theme.text_accent
                } else if active {
                    hairline
                } else {
                    gpui::transparent_black()
                })
                .justify_center()
                .items_center()
                .cursor_pointer()
                .when(selected_row, |row| row.bg(active_fill))
                .when(!selected_row, |row| row.hover(move |s| s.bg(hover_fill)))
                .active(move |s| s.bg(active_fill))
                .tooltip(tooltip(label))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |picker, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    Self::activate(index, picker, window, cx);
                }))
                .child(mark)
                .when(active, |row| {
                    row.child(
                        div()
                            .absolute()
                            .right_0()
                            .w(px(2.))
                            .h(px(16.))
                            .rounded(theme::RADIUS_SM)
                            .bg(theme.controls.primary),
                    )
                })
        };
        let providers = self
            .providers
            .iter()
            .enumerate()
            .map(|(index, (id, name))| {
                let active =
                    matches!(selected, ModelTab::Provider(selected_id) if selected_id == id);
                button(
                    index + 1,
                    active,
                    name.clone(),
                    ProviderInstanceIcon::provider(id, name).render(px(20.), &theme),
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let favorites = button(
            0,
            *selected == ModelTab::Favorites,
            "Favorites".into(),
            icon("star-filled", px(20.), theme.controls.ink).into_any_element(),
            cx,
        );
        let add_provider = button(
            self.providers.len() + 1,
            false,
            "Add provider".into(),
            icon("plus", px(20.), theme.controls.ink).into_any_element(),
            cx,
        );
        div()
            .id("model-picker-sidebar")
            .role(gpui::Role::Toolbar)
            .aria_label("Providers")
            .aria_orientation(gpui::Orientation::Vertical)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .flex()
            .flex_col()
            .flex_none()
            .w(px(45.))
            .border_r_1()
            .border_color(theme.hairline())
            .rounded_l(px(MENU_RADIUS - 1.))
            .bg(theme
                .menu_surface()
                .blend(theme.muted_surface().opacity(0.3)))
            .child(
                div()
                    .id("model-providers")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(px(4.))
                    .gap(px(4.))
                    .child(favorites)
                    .child(div().h(px(1.)).bg(theme.hairline()).flex_none())
                    .children(providers),
            )
            .child(div().px(px(4.)).pb(px(4.)).child(add_provider))
            .into_any_element()
    }
}
