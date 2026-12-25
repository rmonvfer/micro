use super::*;
use crate::settings::{
    BrowserLinkTarget, BrowserProfile, BrowserSearchEngine, BrowserViewport, ColorScheme,
};

pub(super) fn render(
    page: &SettingsPage,
    settings: &Settings,
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
) -> Vec<AnyElement> {
    let access = page.setting_row(
        "Agent browser access",
        "Allow agents to read and interact with the visible browser tab in the current thread. Turning access off applies immediately.",
        theme,
    )
    .child(page.toggle(
        "browser-agent-access",
        settings.browser_agent_access,
        true,
        theme,
        cx,
        |on, _, cx| SettingsStore::update(cx, |settings| settings.browser_agent_access = on),
    ))
    .into_any_element();

    let mut access_rows = vec![access];
    if let Some(project) = page.workspace_project.clone() {
        let choices = [
            (None, "Use default"),
            (Some(true), "Allow"),
            (Some(false), "Deny"),
        ];
        let value = settings.project_browser_agent_access.get(&project).copied();
        let selection = choices
            .iter()
            .find(|(choice, _)| *choice == value)
            .map_or("Use default", |(_, label)| *label);
        let options = choices
            .iter()
            .map(|(choice, label)| DropdownItem {
                label: (*label).into(),
                selected: *choice == value,
                group: None,
            })
            .collect();
        access_rows.push(
            page.setting_row(
                "Agent browser access for this project",
                store::project_name(&project),
                theme,
            )
            .child(page.preference_dropdown(
                "browser-agent-project-access",
                selection.into(),
                options,
                theme,
                cx,
                move |index, _, cx| {
                    let Some((choice, _)) = choices.get(index) else {
                        return;
                    };
                    SettingsStore::update(cx, |settings| {
                        if let Some(choice) = choice {
                            settings
                                .project_browser_agent_access
                                .insert(project.clone(), *choice);
                        } else {
                            settings.project_browser_agent_access.remove(&project);
                        }
                    });
                },
            ))
            .into_any_element(),
        );
    }
    let links = page
        .setting_row(
            "Open links in",
            "Choose where web links in conversations open.",
            theme,
        )
        .child(choices(
            page,
            "browser-link-target",
            settings.browser_link_target,
            [
                (BrowserLinkTarget::SystemBrowser, "Default browser"),
                (BrowserLinkTarget::Preview, "Preview"),
            ],
            theme,
            cx,
            |settings, value| settings.browser_link_target = value,
        ))
        .into_any_element();
    let profile = page
        .setting_row(
            "Browser profile",
            "Choose whether new tabs keep cookies and site data between sessions.",
            theme,
        )
        .child(choices(
            page,
            "browser-profile",
            settings.browser_default_profile,
            [
                (BrowserProfile::Temporary, "Temporary"),
                (BrowserProfile::Persistent, "Persistent"),
            ],
            theme,
            cx,
            |settings, value| settings.browser_default_profile = value,
        ))
        .into_any_element();
    let search = page
        .setting_row(
            "Search engine",
            "What the address bar searches when you type something that isn't a URL.",
            theme,
        )
        .child(choices(
            page,
            "browser-search-engine",
            settings.browser_search_engine,
            BrowserSearchEngine::OPTIONS,
            theme,
            cx,
            |settings, value| settings.browser_search_engine = value,
        ))
        .into_any_element();
    let viewport = page
        .setting_row(
            "Default browser viewport",
            "Size for new tabs. Presets fit inside the available panel.",
            theme,
        )
        .child(choices(
            page,
            "browser-default-viewport",
            settings.browser_default_viewport,
            BrowserViewport::OPTIONS,
            theme,
            cx,
            |settings, value| settings.browser_default_viewport = value,
        ))
        .into_any_element();
    let zoom = page
        .setting_row(
            "Default browser zoom",
            "Page zoom applied to new browser tabs.",
            theme,
        )
        .child(choices(
            page,
            "browser-default-zoom",
            settings.browser_default_zoom,
            [
                (50, "50%"),
                (75, "75%"),
                (90, "90%"),
                (100, "100%"),
                (110, "110%"),
                (125, "125%"),
                (150, "150%"),
                (200, "200%"),
            ],
            theme,
            cx,
            |settings, value| settings.browser_default_zoom = value,
        ))
        .into_any_element();
    let appearance = page
        .setting_row(
            "Default browser appearance",
            "The color scheme pages are told to prefer. System follows your OS setting.",
            theme,
        )
        .child(choices(
            page,
            "browser-default-appearance",
            settings.browser_default_appearance,
            [
                (ColorScheme::System, "System"),
                (ColorScheme::Light, "Light"),
                (ColorScheme::Dark, "Dark"),
            ],
            theme,
            cx,
            |settings, value| settings.browser_default_appearance = value,
        ))
        .into_any_element();
    vec![
        SettingsSection::render("Agent access", access_rows, theme).into_any_element(),
        SettingsSection::render(
            "Browsing",
            vec![profile, links, search, viewport, zoom, appearance],
            theme,
        )
        .into_any_element(),
    ]
}

fn choices<T: Copy + PartialEq + 'static, const COUNT: usize>(
    page: &SettingsPage,
    id: &'static str,
    selection: T,
    options: [(T, &'static str); COUNT],
    theme: &Theme,
    cx: &mut Context<SettingsPage>,
    change: fn(&mut Settings, T),
) -> impl IntoElement {
    let chosen = options
        .iter()
        .find(|(value, _)| *value == selection)
        .map_or("Custom", |(_, label)| *label);
    let menu = options
        .iter()
        .map(|(value, label)| DropdownItem {
            label: (*label).into(),
            group: None,
            selected: *value == selection,
        })
        .collect();
    page.preference_dropdown(id, chosen.into(), menu, theme, cx, move |index, _, cx| {
        if let Some((value, _)) = options.get(index) {
            SettingsStore::update(cx, |settings| change(settings, *value));
        }
    })
}
