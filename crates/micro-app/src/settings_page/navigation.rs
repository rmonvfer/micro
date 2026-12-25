use super::{
    icon, icon_button, keycap, tooltip, ButtonSize, DynamicSpacing, Focusable, IconSize, LabelSize,
    ListHeader, ListItem, ListItemSpacing, SettingsPage, Theme, Window, SHORTCUT_GROUPS,
};
use crate::components::{FadeText, UI_LABEL_LINE_HEIGHT};
use crate::sidebar::navigation_selection;
use gpui::{div, prelude::*, ClickEvent, Context, Div, MouseButton, Stateful};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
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
    Environments,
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
    (Some("Connections"), &[Section::Environments]),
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

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Voice => "Voice",
            Self::SnapShots => "Screenshots",
            Self::Browser => "Browser",
            Self::Devices => "Devices",
            Self::Environments => "Environments",
            Self::Labs => "Labs",
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Chat => "Chat",
            Self::Diffs => "Diffs",
            Self::Keyboard => "Keybindings",
            Self::Providers => "Providers",
            Self::Tools => "Tools",
            Self::Threads => "Threads",
            Self::Automations => "Automations",
            Self::Projects => "Projects",
            Self::SourceControl => "Git",
            Self::Worktrees => "Worktrees",
            Self::Terminal => "Terminal",
            Self::Maintenance => "Maintenance",
            Self::Diagnostics => "Diagnostics",
            Self::Usage => "Usage",
            Self::About => "About",
            Self::Licenses => "Open-source licenses",
            Self::Archive => "Archive",
        }
    }

    fn search_alias(self) -> &'static str {
        match self {
            Self::SnapShots => "snapshots",
            Self::Diffs => "diffs & pull requests",
            Self::Automations => "scheduled tasks",
            Self::SourceControl => "source control & issues",
            _ => "",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Voice => "mic",
            Self::SnapShots => "snap-shot",
            Self::Browser => "globe",
            Self::Devices => "smartphone",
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
            Self::Tools => &["Skills", "MCP servers"],
            Self::Threads => &[
                "Default model",
                "New threads",
                "Auto-compaction",
                "Prompt cache warming",
                "Session budget",
            ],
            Self::Automations => &["Scheduled prompts"],
            Self::Projects => &["Open project folder", "Project trust"],
            Self::SourceControl => &["Working tree changes"],
            Self::Worktrees => &[
                "Worktree branch prefix",
                "Worktree location",
                "Worktree folder",
            ],
            Self::Terminal => &["Font size", "Line height", "Padding", "Shell integration"],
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
pub(crate) struct SearchResult {
    pub(crate) section: Section,
    pub(crate) label: &'static str,
}

pub(crate) fn search_settings(query: &str) -> Vec<SearchResult> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let sections = Section::all();
    let mut results = Vec::new();
    for section in sections {
        let label = section.label();
        if label.to_lowercase().contains(&query) || section.search_alias().contains(&query) {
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
        let width = self
            .page
            .navigation_width(self.page.viewport.width, window.rem_size());
        let compact = self.page.compact_navigation(self.page.viewport.width);
        let gutter = self.theme.spacing(DynamicSpacing::Base06);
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
            .p(gutter)
            .overflow_y_scroll();
        let items =
            if query.is_empty() {
                items
                    .track_scroll(&self.page.nav_scroll)
                    .gap(self.theme.spacing(DynamicSpacing::Base12))
                    .children(SECTION_GROUPS.iter().enumerate().map(
                        |(index, (title, sections))| {
                            self.group(title.filter(|_| !compact), sections, index, compact, cx)
                        },
                    ))
            } else {
                let results = search_settings(query);
                items
                    .track_scroll(&self.page.search_scroll)
                    .gap(self.theme.spacing(DynamicSpacing::Base02))
                    .when(results.is_empty(), |list| {
                        list.child(
                            div()
                                .px(self.theme.spacing(DynamicSpacing::Base08))
                                .py(self.theme.spacing(DynamicSpacing::Base24))
                                .text_center()
                                .text_size(LabelSize::Small.rems())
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
            .w(width)
            .h_full()
            .border_r_1()
            .border_color(self.theme.border)
            .bg(self.theme.panel_background)
            .child(
                div()
                    .debug_selector(|| "settings-nav-header".into())
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(self.theme.panel_toolbar_height())
                    .pl(if compact { gutter } else { gutter * 2. })
                    .pr(gutter)
                    .border_b_1()
                    .border_color(if search.focused {
                        self.theme.sidebar_search().ring
                    } else {
                        self.theme.border_variant
                    })
                    .child(search.render(self.page, self.theme, cx)),
            )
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
            .when(compact && index > 0, |section| {
                section
                    .border_t_1()
                    .border_color(self.theme.border_variant)
                    .pt(self.theme.spacing(DynamicSpacing::Base12))
            })
            .when_some(heading, |group, heading| {
                group.child(
                    ListHeader::new(("settings-nav-group", index))
                        .render(self.theme)
                        .h(ButtonSize::Default.rems())
                        .px(self.theme.spacing(DynamicSpacing::Base06))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(heading),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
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
        let colors = theme.sidebar_search();
        let gutter = theme.spacing(DynamicSpacing::Base06);
        div()
            .id("settings-search-area")
            .debug_selector(|| "settings-search-area".into())
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(ButtonSize::Medium.rems())
            .text_size(LabelSize::Default.rems())
            .line_height(UI_LABEL_LINE_HEIGHT)
            .gap(gutter)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|page, _: &gpui::MouseDownEvent, window, cx| {
                    page.focus_search(window, cx)
                }),
            )
            .when(self.compact, |slot| {
                slot.justify_center()
                    .cursor_pointer()
                    .tooltip(tooltip("Search settings"))
            })
            .when(!self.compact, |slot| slot.cursor_text())
            .child(icon(
                "search",
                IconSize::Small.rems(),
                if self.focused {
                    colors.text
                } else {
                    colors.placeholder
                },
            ))
            .when(!self.compact, |slot| {
                slot.child(div().flex_1().min_w_0().child(page.section_search.clone()))
                    .map(|slot| {
                        if self.active {
                            slot.child(
                                icon_button("clear-settings-search", "x", theme)
                                    .size(ButtonSize::Compact.rems())
                                    .tooltip(tooltip("Clear search"))
                                    .on_click(cx.listener(|page, _: &ClickEvent, window, cx| {
                                        page.section_search
                                            .update(cx, |input, cx| input.set_text("", cx));
                                        page.focus_search(window, cx);
                                    })),
                            )
                        } else if !self.focused {
                            slot.child(keycap("/", theme))
                        } else {
                            slot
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

const NAVIGATION_ITEM_GROUP: &str = "settings-item";

fn navigation_label(label: &'static str, selected: bool, theme: &Theme) -> Div {
    let panel = theme.panel_background;
    let background = if selected {
        navigation_selection(theme)
    } else {
        panel
    };
    FadeText::new(label, background)
        .group(
            NAVIGATION_ITEM_GROUP,
            panel.blend(theme.ghost_hover),
            panel.blend(theme.ghost_element_active),
        )
        .render()
}

impl SettingsSearchResult {
    fn render(self, theme: &Theme, cx: &mut Context<SettingsPage>) -> Stateful<Div> {
        let Self {
            result,
            index,
            active,
        } = self;
        ListItem::new(("settings-result", index))
            .spacing(ListItemSpacing::Sparse)
            .selected(active)
            .start_slot(icon(
                result.section.icon(),
                IconSize::Medium.rems(),
                theme.text_muted,
            ))
            .content(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        navigation_label(result.label, active, theme)
                            .text_size(LabelSize::Default.rems()),
                    )
                    .when(result.label != result.section.label(), |detail| {
                        detail.child(
                            navigation_label(result.section.label(), active, theme)
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text_muted),
                        )
                    }),
            )
            .render(theme)
            .group(NAVIGATION_ITEM_GROUP)
            .px(theme.spacing(DynamicSpacing::Base06))
            .gap(theme.spacing(DynamicSpacing::Base06))
            .when(active, |row| row.bg(navigation_selection(theme)))
            .cursor_pointer()
            .on_click(cx.listener(move |page, _: &ClickEvent, window, cx| {
                page.open_search_result(result, window, cx)
            }))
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
        let gutter = theme.spacing(DynamicSpacing::Base06);
        let selection = navigation_selection(theme);
        let focus = theme.border_focused;
        let item = ListItem::new(("settings-nav", section as usize))
            .selected(selected)
            .start_slot(icon(
                section.icon(),
                IconSize::Medium.rems(),
                theme.text_muted,
            ))
            .render(theme)
            .group(NAVIGATION_ITEM_GROUP)
            .debug_selector(move || format!("settings-nav-{}", section.label()))
            .aria_label(section.label())
            .aria_selected(selected)
            .min_h(theme.spacing(DynamicSpacing::Base32))
            .px(gutter)
            .gap(gutter)
            .cursor_pointer()
            .focus_visible(move |style| style.border_color(focus))
            .when(selected, |item| {
                item.bg(selection).font_weight(gpui::FontWeight::SEMIBOLD)
            })
            .when(compact, |item| {
                item.justify_center().tooltip(tooltip(section.label()))
            })
            .when(!compact, |item| {
                item.child(navigation_label(section.label(), selected, theme).flex_1())
            });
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
