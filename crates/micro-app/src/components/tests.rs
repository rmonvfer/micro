use std::{cell::RefCell, rc::Rc};

use gpui::{div, prelude::*, px, Context, Focusable, TestAppContext, Window};

use super::{ContextMenu, IconButton, ListItem, ListItemSpacing, MenuEntry, MenuItem, Tab};
use crate::theme::{self, ActiveThemeExt};

struct ListAndTabs;

impl Render for ListAndTabs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(16.));
        let theme = cx.theme();
        let mut active = Tab::new("active", 1, 1).render(theme);
        let mut inactive = Tab::new("inactive", 0, 1).render(theme);

        for count in 1..=5 {
            for selected in 0..count {
                let mut previous_right = false;
                for index in 0..count {
                    let mut tab = Tab::new("tab", index, selected).render(theme);
                    let borders = &tab.style().border_widths;
                    assert_eq!(previous_right || borders.left.is_some(), index != 0);
                    assert!(!(previous_right && borders.left.is_some()));
                    assert_eq!(borders.bottom.is_some(), index != selected);
                    previous_right = borders.right.is_some();
                }
                assert!(previous_right);
            }
        }

        let active_borders = &active.style().border_widths;
        assert_eq!(active_borders.left, Some(px(1.).into()));
        assert_eq!(active_borders.right, Some(px(1.).into()));
        assert_eq!(active_borders.bottom, None);

        let inactive_borders = &inactive.style().border_widths;
        assert_eq!(inactive_borders.left, None);
        assert_eq!(inactive_borders.right, None);
        assert_eq!(inactive_borders.bottom, Some(px(1.).into()));

        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .child(
                        IconButton::new("square", "zap")
                            .render(theme)
                            .debug_selector(|| "square".into()),
                    )
                    .child(
                        IconButton::new("wide", "zap")
                            .wide()
                            .render(theme)
                            .debug_selector(|| "wide".into()),
                    ),
            )
            .children(
                [
                    ("dense", ListItemSpacing::Dense),
                    ("extra-dense", ListItemSpacing::ExtraDense),
                    ("sparse", ListItemSpacing::Sparse),
                ]
                .into_iter()
                .map(|(id, spacing)| {
                    ListItem::new(id)
                        .spacing(spacing)
                        .render(theme)
                        .debug_selector(move || id.into())
                        .child("Row")
                }),
            )
            .child(
                div()
                    .flex()
                    .child(
                        active
                            .debug_selector(|| "active-tab".into())
                            .child("Active"),
                    )
                    .child(
                        inactive
                            .debug_selector(|| "inactive-tab".into())
                            .child("Inactive"),
                    ),
            )
    }
}

#[test]
fn list_rows_and_tabs_follow_size_tokens() {
    let mut app = TestAppContext::single();
    app.update(theme::install_test_theme);
    let (_, cx) = app.add_window_view(|_, _| ListAndTabs);
    cx.run_until_parked();

    let square = cx.debug_bounds("square").unwrap().size;
    let wide = cx.debug_bounds("wide").unwrap().size;
    assert_eq!(square.width, square.height);
    assert_eq!(wide.height, square.height);
    assert!(wide.width > square.width);

    for (selector, height) in [
        ("dense", 24.),
        ("extra-dense", 22.),
        ("sparse", 32.),
        ("active-tab", 32.),
        ("inactive-tab", 32.),
    ] {
        assert_eq!(
            cx.debug_bounds(selector).expect(selector).size.height,
            px(height),
            "{selector}",
        );
    }
}

#[test]
fn context_menu_keyboard_skips_inert_rows_and_dismisses() {
    let mut app = TestAppContext::single();
    app.update(theme::install_test_theme);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (menu, cx) = app.add_window_view({
        let events = events.clone();
        move |_, cx| {
            let item = |label| {
                let events = events.clone();
                MenuEntry::new(label).on_click(move |_, _| events.borrow_mut().push(label))
            };
            let mut disabled = item("Disabled");
            disabled.disabled = true;
            let entries = vec![
                MenuItem::Header("Header".into()),
                MenuItem::Entry(item("First")),
                MenuItem::Entry(disabled),
                MenuItem::Separator,
                MenuItem::Entry(item("Last")),
            ];
            let mut menu =
                ContextMenu::new(cx).on_dismiss(move |_, _| events.borrow_mut().push("Dismiss"));
            menu.set_items(entries);
            menu
        }
    });
    cx.update(|window, cx| window.focus(&menu.focus_handle(cx), cx));
    cx.run_until_parked();

    cx.simulate_keystrokes("down enter");
    assert_eq!(&*events.borrow(), &["Last", "Dismiss"]);
    cx.simulate_keystrokes("home enter end up enter escape");
    assert_eq!(
        &*events.borrow(),
        &["Last", "Dismiss", "First", "Dismiss", "First", "Dismiss", "Dismiss"],
    );
}
