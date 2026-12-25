use super::{
    field_frame, icon, icon_button, keycap, navigation_width, theme, tooltip, Focusable,
    SettingsPage, Theme, Window, COMPACT_NAV_WIDTH, NAV_WIDTH, SHORTCUT_GROUPS,
};
use gpui::{div, prelude::*, px, ClickEvent, Context, Div, MouseButton, Stateful};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    General,
    Appearance,
    Chat,
    Diffs,
    Keyboard,
    Voice,
    SnapShots,
    Providers,
    Tools,
    Threads,
    Browser,
    Devices,
    Automations,
    Projects,
    SourceControl,
    Worktrees,
    Terminal,
    Plugins,
    Environments,
    Access,
    Maintenance,
    Diagnostics,
    Labs,
    Usage,
    About,
    Licenses,
    Archive,
}

pub(super) const SECTION_GROUPS: &[(Option<&str>, &[Section])] = &[
    (
        None,
        &[
            Section::General,
            Section::Appearance,
            Section::Chat,
            Section::Diffs,
            Section::Keyboard,
            Section::Voice,
            Section::SnapShots,
        ],
    ),
    (
        Some("Agents"),
        &[
            Section::Providers,
            Section::Threads,
            Section::Browser,
            Section::Devices,
            Section::Automations,
        ],
    ),
    (
        Some("Code"),
        &[
            Section::Projects,
            Section::SourceControl,
            Section::Worktrees,
        ],
    ),
    (
        Some("Connections"),
        &[Section::Plugins, Section::Environments, Section::Access],
    ),
    (
        None,
        &[
            Section::Maintenance,
            Section::Labs,
            Section::About,
            Section::Archive,
        ],
    ),
];

impl Section {
    pub(super) fn all() -> impl Iterator<Item = Section> {
        SECTION_GROUPS
            .iter()
            .flat_map(|(_, sections)| sections.iter().copied())
            .chain([
                Section::Tools,
                Section::Terminal,
                Section::Usage,
                Section::Licenses,
                Section::Diagnostics,
            ])
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Voice => "Voice",
            Self::SnapShots => "SnapShots",
            Self::Browser => "Browser",
            Self::Devices => "Devices",
            Self::Plugins => "Plugins",
            Self::Environments => "Environments",
            Self::Labs => "Labs",
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Chat => "Chat",
            Self::Diffs => "Diffs & pull requests",
            Self::Keyboard => "Keybindings",
            Self::Providers => "Providers",
            Self::Tools => "Tools",
            Self::Threads => "Threads",
            Self::Automations => "Scheduled tasks",
            Self::Projects => "Projects",
            Self::SourceControl => "Source control & issues",
            Self::Worktrees => "Worktrees",
            Self::Terminal => "Terminal",
            Self::Access => "Sharing & access",
            Self::Maintenance => "Maintenance",
            Self::Diagnostics => "Diagnostics",
            Self::Usage => "Usage",
            Self::About => "About",
            Self::Licenses => "Open-source licenses",
            Self::Archive => "Archive",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Voice => "mic",
            Self::SnapShots => "snap-shot",
            Self::Browser => "globe",
            Self::Devices => "smartphone",
            Self::Plugins => "puzzle",
            Self::Environments => "server",
            Self::Labs => "flask-conical",
            Self::General => "settings-2",
            Self::Appearance => "palette",
            Self::Chat => "message-square-text",
            Self::Threads => "messages-square",
            Self::Diffs => "file-diff",
            Self::Keyboard => "keyboard",
            Self::Providers => "bot",
            Self::Tools => "plug",
            Self::Automations => "calendar-clock",
            Self::Projects => "panels-top-left",
            Self::SourceControl => "git-branch",
            Self::Worktrees => "folder-tree",
            Self::Terminal => "terminal",
            Self::Access => "shield-check",
            Self::Maintenance | Self::Diagnostics => "wrench",
            Self::Usage => "receipt",
            Self::About | Self::Licenses => "info",
            Self::Archive => "archive",
        }
    }

    fn entries(self) -> &'static [&'static str] {
        match self {
            Self::Voice => &["Dictation"],
            Self::SnapShots => &["Capture a screenshot", "Paste an image"],
            Self::Browser => &[
                "Agent browser access",
                "Agent browser access for this project",
                "Browser profile",
                "Open links in",
                "Search engine",
                "Default browser viewport",
                "Default browser zoom",
                "Default browser appearance",
            ],
            Self::Devices => &[
                "Use devices",
                "Agents can use devices",
                "Local simulators",
                "Device sources",
            ],
            Self::Plugins => &[
                "Install plugin",
                "Marketplace",
                "Installed plugins",
                "Plugin authentication",
            ],
            Self::Environments => &["Local environment", "Session directory"],
            Self::Labs => &["Boring sidebar (group by project)", "Two-line folder rows"],
            Self::General => &[
                "Thread notifications",
                "Navigation entries",
                "Project order",
                "Confirm before quitting",
                "Restore last session",
                "Settings file",
                "micro config file",
                "Reset settings",
            ],
            Self::Appearance => &[
                "Color scheme",
                "Themes",
                "Contrast",
                "Glass opacity",
                "Chat width",
                "Thread details",
                "Panel animations",
                "Interface font size",
                "Code font",
                "Word wrap",
                "Density",
            ],
            Self::Chat => &[
                "Send shortcut",
                "Follow-up behavior",
                "Open subagents and side chats in",
                "Tool calls in chat",
                "Expand tool calls",
                "Expand thinking",
            ],
            Self::Diffs => &["Default diff file state", "Word wrap", "Open changes"],
            Self::Keyboard => &["Keyboard shortcuts", "Keybindings file"],
            Self::Providers => &[
                "Providers",
                "Status",
                "Display name",
                "Models",
                "Health check interval",
            ],
            Self::Tools => &["Skills", "MCP servers", "Installed extensions"],
            Self::Threads => &[
                "Default model",
                "Permissions",
                "New threads",
                "Auto-compaction",
                "Prompt cache warming",
                "Session budget",
            ],
            Self::Automations => &["Scheduled prompts", "Automations"],
            Self::Projects => &["Open project folder", "Project trust"],
            Self::SourceControl => &["Working tree changes"],
            Self::Worktrees => &[
                "Worktree branch prefix",
                "Worktree location",
                "Worktree folder",
            ],
            Self::Terminal => &["Font size", "Line height", "Padding", "Shell integration"],
            Self::Access => &["Network access"],
            Self::Maintenance => &[
                "Provider update checks",
                "Continue threads after restarts",
                "Background activity",
                "Keep awake while agents work",
                "Diagnostics",
            ],
            Self::Diagnostics => &["Live Processes", "Resource History"],
            Self::Usage => &["Tokens", "Cost", "Spend"],
            Self::About => &["Version", "Open-source licenses"],
            Self::Licenses => &["Third-party notices"],
            Self::Archive => &["Browse saved sessions"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SearchResult {
    pub(super) section: Section,
    pub(super) label: &'static str,
}

pub(super) fn search_settings(query: &str) -> Vec<SearchResult> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let sections = Section::all();
    let mut results = Vec::new();
    for section in sections {
        let label = section.label();
        if label.to_lowercase().contains(&query) {
            results.push(SearchResult { section, label });
        }
        let targets = section.entries().iter().copied().chain(
            SHORTCUT_GROUPS
                .iter()
                .flat_map(|(_, shortcuts)| shortcuts.iter().map(|shortcut| shortcut.action))
                .filter(|_| section == Section::Keyboard),
        );
        results.extend(
            targets
                .filter(|entry| {
                    entry.to_lowercase().contains(&query)
                        || match *entry {
                            "Diagnostics" => ["cpu", "memory", "processes", "resources", "pid"].contains(&query.as_str()),
                            "Background activity" => ["battery", "performance", "balanced", "power"].contains(&query.as_str()),
                            "Provider update checks" => ["catalog", "live models", "model updates"].contains(&query.as_str()),
                            "Open subagents and side chats in" => query.split_whitespace().all(|word| {
                                "open subagents side chats side threads panel main window".contains(word)
                            }),
                            "Device sources" => query.split_whitespace().all(|word| {
                                "device sources ssh host machine connection".contains(word)
                            }),
                            "Agents can use devices" => query.split_whitespace().all(|word| {
                                "agent device access allow simulator emulator ios android drive tools sessions".contains(word)
                            }),
                            "Default model" => query.split_whitespace().all(|word| {
                                "default model new threads project provider reasoning effort".contains(word)
                            }),
                            "Permissions" if section == Section::Threads => query.split_whitespace().all(|word| {
                                "new threads default runtime mode supervised approvals full access command sandbox permissions read only".contains(word)
                            }),
                            "New threads" => query.split_whitespace().all(|word| {
                                "new threads default workspace mode draft local worktree".contains(word)
                            }),
                            "Boring sidebar (group by project)" => query.split_whitespace().all(|word| {
                                "boring sidebar group by project folders experimental beta".contains(word)
                            }),
                            "Two-line folder rows" => query.split_whitespace().all(|word| {
                                "two-line folder rows folders projects sidebar multiline experimental beta".contains(word)
                            }),
                            _ => false,
                        }
                        || (*entry == "Thread details"
                            && crate::thread_details::DETAIL_ITEMS
                                .iter()
                                .any(|item| item.label.to_lowercase().contains(&query)))
                })
                .map(|label| SearchResult { section, label }),
        );
    }
    results.sort_by_key(|result| !result.label.eq_ignore_ascii_case(&query));
    results
}

pub(super) struct SettingsSidebarNav<'a> {
    pub(super) page: &'a SettingsPage,
    pub(super) theme: &'a Theme,
}

impl SettingsSidebarNav<'_> {
    pub(super) fn render(&self, window: &Window, cx: &mut Context<SettingsPage>) -> Div {
        let width = navigation_width(self.page.viewport.width);
        let compact = width == px(COMPACT_NAV_WIDTH) && !self.page.compact_search_open;
        let query = self.page.section_search.read(cx).text().trim();
        let search = SettingsSearchField {
            compact,
            active: !query.is_empty(),
            focused: self.page.section_search.focus_handle(cx).is_focused(window),
        };
        let items = div()
            .id("settings-navigation")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let items =
            if query.is_empty() {
                items
                    .track_scroll(&self.page.nav_scroll)
                    .gap(px(16.))
                    .children(SECTION_GROUPS.iter().enumerate().map(
                        |(index, (title, sections))| {
                            self.group(title.filter(|_| !compact), sections, index, compact, cx)
                        },
                    ))
            } else {
                let results = search_settings(query);
                items
                    .track_scroll(&self.page.search_scroll)
                    .gap(px(2.))
                    .when(results.is_empty(), |list| {
                        list.child(
                            div()
                                .px(px(8.))
                                .py(px(24.))
                                .text_center()
                                .text_size(px(12.))
                                .text_color(self.theme.text_muted)
                                .child("No results"),
                        )
                    })
                    .children(results.iter().copied().enumerate().map(|(index, result)| {
                        SettingsSearchResult {
                            result,
                            index,
                            active: index == self.page.search_index,
                        }
                        .render(self.theme, cx)
                    }))
            };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(if compact { width } else { px(NAV_WIDTH) })
            .h_full()
            .p(px(8.))
            .gap(px(8.))
            .border_r_1()
            .border_color(self.theme.hairline())
            .child(search.render(self.page, self.theme, cx))
            .child(items)
    }

    fn group(
        &self,
        heading: Option<&'static str>,
        sections: &[Section],
        index: usize,
        compact: bool,
        cx: &mut Context<SettingsPage>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .when(compact && index > 0, |section| {
                section
                    .border_t_1()
                    .border_color(self.theme.hairline())
                    .pt(px(16.))
            })
            .when_some(heading, |group, heading| {
                group.child(
                    div()
                        .px(px(8.))
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(self.theme.text_muted)
                        .child(heading),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(sections.iter().map(|section| {
                        SettingsNavItem {
                            section: *section,
                            compact,
                        }
                        .render(self.page, self.theme, cx)
                    })),
            )
    }
}

struct SettingsSearchField {
    compact: bool,
    active: bool,
    focused: bool,
}

impl SettingsSearchField {
    fn render(
        self,
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Stateful<Div> {
        let hover = theme.control_hover();
        let pressed = theme.control_active();
        let compact = self.compact;
        let base = if compact {
            div()
                .flex()
                .items_center()
                .justify_center()
                .h(px(32.))
                .px(px(8.))
                .rounded(theme::RADIUS_MD)
                .border_1()
                .border_color(theme.control_border())
                .bg(theme.control_fill())
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
        } else {
            field_frame(self.focused, theme).px(px(8.)).cursor_text()
        };
        base.id("settings-search-area")
            .when(compact, move |el| el.active(move |s| s.bg(pressed)))
            .flex_none()
            .gap(px(8.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|page, _: &gpui::MouseDownEvent, window, cx| {
                    page.focus_search(window, cx)
                }),
            )
            .when(self.compact, |slot| {
                slot.tooltip(tooltip("Search settings"))
            })
            .child(icon("search", px(16.), theme.text_muted))
            .when(!self.compact, |slot| {
                slot.child(div().flex_1().min_w_0().child(page.section_search.clone()))
                    .map(|slot| {
                        if self.active {
                            slot.child(
                                icon_button("clear-settings-search", "x", theme)
                                    .size(px(20.))
                                    .tooltip(tooltip("Clear search"))
                                    .on_click(cx.listener(|page, _: &ClickEvent, window, cx| {
                                        page.section_search
                                            .update(cx, |input, cx| input.set_text("", cx));
                                        page.focus_search(window, cx);
                                    })),
                            )
                        } else {
                            slot.child(keycap("/", theme))
                        }
                    })
            })
    }
}

struct SettingsSearchResult {
    result: SearchResult,
    index: usize,
    active: bool,
}

impl SettingsSearchResult {
    fn render(self, theme: &Theme, cx: &mut Context<SettingsPage>) -> Stateful<Div> {
        let Self {
            result,
            index,
            active,
        } = self;
        let hover = theme.control_hover();
        let active_fill = theme.control_active();
        div()
            .id(("settings-result", index))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(5.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(if active {
                theme.hairline()
            } else {
                gpui::transparent_black()
            })
            .cursor_pointer()
            .when(active, |item| item.bg(active_fill))
            .when(!active, |item| item.hover(move |item| item.bg(hover)))
            .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                page.open_search_result(result, window, cx)
            }))
            .child(icon(result.section.icon(), px(16.), theme.text_muted))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().text_size(px(13.)).child(result.label))
                    .when(result.label != result.section.label(), |detail| {
                        detail.child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme.text_muted)
                                .child(result.section.label()),
                        )
                    }),
            )
    }
}

struct SettingsNavItem {
    section: Section,
    compact: bool,
}

impl SettingsNavItem {
    fn render(
        self,
        page: &SettingsPage,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Stateful<Div> {
        let Self { section, compact } = self;
        let selected = section == page.section
            || section == Section::About && page.section == Section::Licenses
            || section == Section::Maintenance && page.section == Section::Diagnostics;
        let hover = theme.control_hover();
        let active_fill = theme.control_active();
        let item = div()
            .id(("settings-nav", section as usize))
            .flex()
            .items_center()
            .flex_none()
            .gap(px(8.))
            .h(px(32.))
            .px(px(8.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(if selected {
                theme.hairline()
            } else {
                gpui::transparent_black()
            })
            .cursor_pointer()
            .text_size(px(14.))
            .when(selected, |item| {
                item.bg(active_fill).font_weight(gpui::FontWeight::MEDIUM)
            })
            .when(!selected, |item| item.hover(move |style| style.bg(hover)))
            .when(compact, |item| {
                item.justify_center().tooltip(tooltip(section.label()))
            })
            .child(icon(section.icon(), px(16.), theme.text_muted))
            .when(!compact, |item| item.child(section.label()));
        let Some(index) = page.nav_focus.iter().position(|(id, _, _)| *id == section) else {
            return item;
        };
        let (_, handle, anchor) = &page.nav_focus[index];
        item.track_focus(handle)
            .anchor_scroll(Some(anchor.clone()))
            .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                page.select_section(section, cx);
                window.focus(&page.nav_focus[index].1, cx);
            }))
            .on_key_down(
                cx.listener(move |page, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers != gpui::Modifiers::default() {
                        return;
                    }
                    let last = page.nav_focus.len() - 1;
                    let next = match event.keystroke.key.as_str() {
                        "up" => index.saturating_sub(1),
                        "down" => (index + 1).min(last),
                        "home" => 0,
                        "end" => last,
                        "enter" | "space" => {
                            page.select_section(section, cx);
                            cx.stop_propagation();
                            return;
                        }
                        _ => return,
                    };
                    let (_, focus, anchor) = &page.nav_focus[next];
                    window.focus(focus, cx);
                    anchor.scroll_to(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }
}
