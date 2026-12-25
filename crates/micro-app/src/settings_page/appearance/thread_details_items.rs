use super::*;
use crate::thread_details::{customized_items, reset_items, DETAIL_ITEMS};

pub(super) struct ThreadDetailsItemsRow;

impl ThreadDetailsItemsRow {
    pub(super) fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> AnyElement {
        const ID: &str = "thread-details-items";
        let enabled = DETAIL_ITEMS
            .iter()
            .filter(|item| item.enabled(settings))
            .count();
        let customized = customized_items(settings);
        let mut options = DETAIL_ITEMS
            .iter()
            .map(|item| DropdownItem {
                label: item.label.into(),
                group: Some("Show in thread details".into()),
                selected: item.enabled(settings),
            })
            .collect::<Vec<_>>();
        if customized {
            options.push(DropdownItem {
                label: "Reset to default".into(),
                group: None,
                selected: false,
            });
        }
        let selector = page.checklist(
            ID,
            format!("{enabled} of {} on", DETAIL_ITEMS.len()).into(),
            options,
            theme,
            cx,
            |index, page, cx| {
                if let Some(item) = DETAIL_ITEMS.get(index) {
                    SettingsStore::update(cx, |settings| item.toggle(settings));
                    page.open_dropdown = Some(ID);
                } else {
                    SettingsStore::update(cx, reset_items);
                }
            },
        );
        let actions = div()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .when(customized, |actions| {
                actions.child(
                    icon_button("reset-thread-details", "refresh-cw", theme)
                        .aria_label("Reset thread details to default")
                        .tooltip(tooltip("Reset thread details to default"))
                        .on_click(|_, _, cx| SettingsStore::update(cx, reset_items)),
                )
            })
            .child(selector);
        page.setting_row(
            "Thread details",
            "Choose what the thread details card shows. Right-click the card to change these items.",
            theme,
        ).child(actions).into_any_element()
    }
}
