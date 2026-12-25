use crate::components::TruncateText;
use std::rc::Rc;

use gpui::{
    div, prelude::*, AnyElement, App, Context, Div, ElementId, FocusHandle, Focusable,
    KeyDownEvent, Rems, Role, ScrollHandle, SharedString, Stateful, Toggled, Window,
};

use super::{icon, Checkbox, KeyBinding, ListItem, ListSeparator, ListSubHeader};
use crate::theme::{
    elevated, sizes::MENU_MIN_WIDTH, ActiveThemeExt, DynamicSpacing, Elevation, IconSize, Theme,
    UI_FONT_FAMILY,
};

type MenuHandler = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct MenuEntry {
    label: SharedString,
    pub icon: Option<&'static str>,
    pub keybinding: Option<KeyBinding>,
    toggled: Option<bool>,
    pub disabled: bool,
    keep_open: bool,
    selector: Option<SharedString>,
    on_click: Option<MenuHandler>,
}

impl MenuEntry {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            keybinding: None,
            toggled: None,
            disabled: false,
            keep_open: false,
            selector: None,
            on_click: None,
        }
    }

    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    pub(crate) fn keep_open(mut self) -> Self {
        self.keep_open = true;
        self
    }

    pub(crate) fn debug_selector(mut self, selector: impl Into<SharedString>) -> Self {
        self.selector = Some(selector.into());
        self
    }
}

pub(crate) enum MenuItem {
    Entry(MenuEntry),
    Separator,
    Header(SharedString),
}

/// A focused menu with mouse and keyboard selection.
pub struct ContextMenu {
    focus: FocusHandle,
    scroll: ScrollHandle,
    items: Vec<MenuItem>,
    selected: Option<usize>,
    on_dismiss: Option<MenuHandler>,
    size: Option<(Rems, Rems)>,
}

impl ContextMenu {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            items: Vec::new(),
            selected: None,
            on_dismiss: None,
            size: None,
        }
    }

    pub fn entry(mut self, entry: MenuEntry) -> Self {
        self.items.push(MenuItem::Entry(entry));
        self
    }

    pub fn separator(mut self) -> Self {
        self.items.push(MenuItem::Separator);
        self
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub(crate) fn size(mut self, width: Rems, max_height: Rems) -> Self {
        self.size = Some((width, max_height));
        self
    }

    /// Refreshes the entries while preserving the focused menu and highlighted row.
    pub(crate) fn set_items(&mut self, items: Vec<MenuItem>) {
        self.items = items;
        if self.selected.is_none_or(|index| !self.selectable(index)) {
            let mut indices = 0..self.items.len();
            self.selected = indices
                .clone()
                .find(|&index| {
                    self.selectable(index)
                        && matches!(&self.items[index], MenuItem::Entry(entry) if entry.toggled == Some(true))
                })
                .or_else(|| indices.find(|&index| self.selectable(index)));
            if let Some(index) = self.selected {
                self.scroll.scroll_to_item(index);
            }
        }
    }

    fn selectable(&self, index: usize) -> bool {
        matches!(self.items.get(index), Some(MenuItem::Entry(entry)) if !entry.disabled && entry.on_click.is_some())
    }

    pub fn surface(theme: &Theme) -> Div {
        elevated(Elevation::ElevatedSurface, theme)
            .flex()
            .flex_col()
            .min_w(MENU_MIN_WIDTH)
            .py(DynamicSpacing::Base04.for_density(theme.ui_density))
            .font_family(UI_FONT_FAMILY)
    }

    pub fn row(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        theme: &Theme,
    ) -> Stateful<Div> {
        Self::list_row(id)
            .render(theme)
            .role(Role::MenuItem)
            .aria_label(label)
            .cursor_pointer()
    }

    pub fn list_row(id: impl Into<ElementId>) -> ListItem {
        ListItem::new(id).inset(true)
    }

    fn highlight(&mut self, index: usize, reveal: bool, cx: &mut Context<Self>) {
        if self.selected != Some(index) {
            self.selected = Some(index);
            if reveal {
                self.scroll.scroll_to_item(index);
            }
            cx.notify();
        }
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) {
        if let Some(handler) = &self.on_dismiss {
            handler(window, cx);
        }
    }

    fn activate(&self, index: usize, window: &mut Window, cx: &mut App) {
        if let Some(MenuItem::Entry(entry)) = self.items.get(index)
            && !entry.disabled
            && let Some(handle) = &entry.on_click
        {
            handle(window, cx);
            if !entry.keep_open {
                self.dismiss(window, cx);
            }
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "home" | "end" | "up" | "down" => {
                let selectable = |&index: &usize| self.selectable(index);
                let range = 0..self.items.len();
                let next = match key {
                    "home" => range.into_iter().find(selectable),
                    "end" => range.rev().find(selectable),
                    "down" => {
                        let after = self.selected.map_or(0, |index| index + 1);
                        (after..self.items.len()).chain(0..after).find(selectable)
                    }
                    _ => {
                        let before = self.selected.unwrap_or(self.items.len());
                        (0..before)
                            .rev()
                            .chain((before..self.items.len()).rev())
                            .find(selectable)
                    }
                };
                if let Some(index) = next {
                    self.highlight(index, true, cx);
                }
            }
            "enter" | "space" => {
                if let Some(index) = self.selected {
                    self.activate(index, window, cx);
                }
            }
            "escape" => self.dismiss(window, cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn render_entry(
        &self,
        index: usize,
        entry: &MenuEntry,
        reserve_check: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let disabled = entry.disabled || entry.on_click.is_none();
        let icon_tint = if disabled {
            theme.text_disabled()
        } else {
            theme.text_muted
        };
        let row = Self::list_row(("menu-entry", index))
            .selected(self.selected == Some(index))
            .disabled(disabled)
            .content(div().truncate_text().child(entry.label.clone()));
        let row = if reserve_check || entry.icon.is_some() {
            row.start_slot(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .when(reserve_check, |slot| {
                        if let Some(checked) = entry.toggled.filter(|_| entry.keep_open) {
                            slot.child(Checkbox::new("choice", checked).decorative().render(theme))
                        } else {
                            slot.child(
                                div()
                                    .when(entry.toggled != Some(true), |check| check.invisible())
                                    .child(icon("check", IconSize::Small.rems(), icon_tint)),
                            )
                        }
                    })
                    .children(
                        entry
                            .icon
                            .map(|name| icon(name, IconSize::Small.rems(), icon_tint)),
                    ),
            )
        } else {
            row
        };
        let row = if let Some(keybinding) = &entry.keybinding {
            row.end_slot(
                keybinding
                    .clone()
                    .render(theme)
                    .ml(DynamicSpacing::Base16.for_density(theme.ui_density)),
            )
        } else {
            row
        };
        row.render(theme)
            .when_some(entry.selector.clone(), |row, selector| {
                row.debug_selector(move || selector.to_string())
            })
            .role(if entry.toggled.is_some() {
                Role::MenuItemCheckBox
            } else {
                Role::MenuItem
            })
            .aria_label(entry.label.clone())
            .aria_selected(self.selected == Some(index))
            .when_some(entry.toggled, |row, on| row.aria_toggled(Toggled::from(on)))
            .when(!disabled, |row| {
                row.cursor_pointer()
                    .on_hover(cx.listener(move |menu, hovered: &bool, _, cx| {
                        if *hovered {
                            menu.highlight(index, false, cx);
                        }
                    }))
                    .on_click(cx.listener(move |menu, _, window, cx| {
                        cx.stop_propagation();
                        menu.activate(index, window, cx);
                    }))
            })
    }
}

impl Focusable for ContextMenu {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ContextMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let reserve_check = self
            .items
            .iter()
            .any(|item| matches!(item, MenuItem::Entry(entry) if entry.toggled.is_some()));
        let children: Vec<AnyElement> = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| match item {
                MenuItem::Entry(entry) => self
                    .render_entry(index, entry, reserve_check, theme, cx)
                    .into_any_element(),
                MenuItem::Separator => ListSeparator.render(theme).into_any_element(),
                MenuItem::Header(label) => ListSubHeader::new(label.clone())
                    .render(theme)
                    .into_any_element(),
            })
            .collect();

        let max_height = window.viewport_size().height * 0.75;
        let menu = Self::surface(theme)
            .id("context-menu")
            .role(Role::Menu)
            .track_focus(&self.focus)
            .track_scroll(&self.scroll)
            .max_h(max_height)
            .when_some(self.size, |menu, (width, height)| {
                menu.w(width)
                    .max_h(max_height.min(height.to_pixels(window.rem_size())))
            })
            .overflow_y_scroll()
            .occlude()
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(|menu, _, window, cx| menu.dismiss(window, cx)))
            .children(children);
        super::reveal("menu-appearance", menu, cx)
    }
}
