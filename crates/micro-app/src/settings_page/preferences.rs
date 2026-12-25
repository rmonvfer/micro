use super::*;

pub(super) struct GeneralSettingsPanel;
impl GeneralSettingsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        vec![
            SettingsSection::render(
                "Notifications",
                vec![
                    page.setting_row(
                        "Thread notifications",
                        "System alerts when a thread finishes or needs input while the window is in the background.",
                        theme,
                    )
                    .child(page.select_preference(
                        "notifications", &[(false,"Off"),(true,"System notifications")],
                        settings.notifications,theme,cx,|enabled,settings|settings.notifications=enabled,
                    ))
                    .into_any_element(),
                ],
                theme,
            )
            .into_any_element(),
            SettingsSection::render(
                "Sidebar",
                vec![
                    page.setting_row("Navigation entries", "Choose which links appear in the sidebar. Settings always stays visible.", theme)
                        .child(page.select_preference(
                            "sidebar-navigation-entries",
                            &[(true, "Settings and Usage"), (false, "Settings only")],
                            settings.sidebar_usage, theme, cx, |visible, settings| settings.sidebar_usage = visible,
                        ))
                        .into_any_element(),
                    page.setting_row("Project order", "Order of projects in the sidebar and project picker.", theme)
                        .child(page.select_preference(
                            "project-order", &[(ProjectOrder::Recent, "Recently used"), (ProjectOrder::Alphabetical, "Name")],
                            settings.project_order, theme, cx, |order, settings| settings.project_order = order,
                        ))
                        .into_any_element(),
                ],
                theme,
            )
            .into_any_element(),
            SettingsSection::render(
                "Confirmations",
                vec![
                    page.setting_row(
                        "Confirm before quitting",
                        "Ask before quitting or closing while agents are still running.",
                        theme,
                    )
                    .child(page.toggle(
                        "confirm-close",
                        settings.confirm_close,
                        true,
                        theme,
                        cx,
                        |on, _, cx| SettingsStore::update(cx, |settings| settings.confirm_close = on),
                    ))
                    .into_any_element(),
                ],
                theme,
            )
            .into_any_element(),
            SettingsSection::render(
                "Startup",
                vec![
                    page.setting_row(
                        "Restore last session",
                        "Reopen your projects and threads when harness launches.",
                        theme,
                    )
                    .child(page.toggle(
                        "restore-session",
                        settings.restore_session,
                        true,
                        theme,
                        cx,
                        |on, _, cx| SettingsStore::update(cx, |settings| settings.restore_session = on),
                    ))
                    .into_any_element(),
                ],
                theme,
            )
            .into_any_element(),

        ]
    }
}

pub(super) struct WorktreesSettings;
impl WorktreesSettings {
    pub(super) fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let custom_location = settings.worktree_location.clone();
        let branch = page
            .setting_row(
                "Worktree branch prefix",
                "Each worktree thread works on a branch named with this prefix.",
                theme,
            )
            .child(text_field(&page.worktree_prefix, window, theme, cx))
            .into_any_element();
        let mut creation = vec![page
            .setting_row(
                "Worktree location",
                "Where worktree checkouts are created.",
                theme,
            )
            .child(page.segmented(
                "worktree-location",
                &[(false, "Next to repository"), (true, "Custom folder")],
                custom_location.is_some(),
                theme,
                cx,
                |custom, page, cx| {
                    if custom {
                        page.choose_worktree_folder(cx);
                    } else {
                        SettingsStore::update(cx, |settings| settings.worktree_location = None);
                    }
                },
            ))
            .into_any_element()];
        if let Some(location) = custom_location {
            creation.push(
                page.setting_row("Worktree folder", shorten_home(Path::new(&location)), theme)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .child(
                                button("reveal-worktree-folder", Some("folder"), "Reveal", theme)
                                    .on_click(move |_: &ClickEvent, _, cx| {
                                        cx.reveal_path(Path::new(&location));
                                    }),
                            )
                            .child(
                                button("change-worktree-folder", None, "Change…", theme).on_click(
                                    cx.listener(|page, _: &ClickEvent, _, cx| {
                                        page.choose_worktree_folder(cx);
                                    }),
                                ),
                            ),
                    )
                    .into_any_element(),
            );
        }

        vec![
            SettingsSection::render("Creation", creation, theme).into_any_element(),
            SettingsSection::render("Branches", vec![branch], theme).into_any_element(),
        ]
    }
}

pub(super) struct ThreadsSettingsPanel;
impl ThreadsSettingsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let mut elements = vec![page.new_thread_defaults(settings, theme, cx)];
        elements.extend(page.render_agent(Section::Threads, theme, cx));
        elements
    }
}

pub(super) struct ChatSettingsPanel;
impl ChatSettingsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let shortcuts = if cfg!(target_os = "macos") {
            &[
                (SendShortcut::Enter, "Enter"),
                (
                    SendShortcut::ModEnterMultiline,
                    "⌘ + Enter for multiline prompts",
                ),
                (SendShortcut::ModEnter, "⌘ + Enter always"),
            ]
        } else {
            &[
                (SendShortcut::Enter, "Enter"),
                (
                    SendShortcut::ModEnterMultiline,
                    "Ctrl + Enter for multiline prompts",
                ),
                (SendShortcut::ModEnter, "Ctrl + Enter always"),
            ]
        };
        vec![
            SettingsSection::render(
                "Composer",
                vec![page
                    .setting_row(
                        "Send shortcut",
                        "Choose when Enter sends a prompt or inserts a new line.",
                        theme,
                    )
                    .child(page.select_preference(
                        "send-shortcut",
                        shortcuts,
                        settings.send_shortcut,
                        theme,
                        cx,
                        |shortcut, s| s.send_shortcut = shortcut,
                    ))
                    .into_any_element()],
                theme,
            )
            .into_any_element(),
            SettingsSection::render(
                "Follow-ups",
                vec![page
                    .setting_row(
                        "Follow-up behavior",
                        "Queue follow-ups while the agent runs or steer the current run.",
                        theme,
                    )
                    .child(page.select_preference(
                        "follow-up-behavior",
                        &[(true, "Queue"), (false, "Steer")],
                        settings.queue_followups,
                        theme,
                        cx,
                        |queue, s| s.queue_followups = queue,
                    ))
                    .into_any_element()],
                theme,
            )
            .into_any_element(),
            SettingsSection::render(
                "Subagents and side chats",
                vec![page.setting_row(
                    "Open subagents and side chats in",
                    "Choose where a subagent or side chat opens. Modifier-click or middle-click to open it in the other view.",
                    theme,
                ).child(page.select_preference(
                    "side-thread-open-target",
                    &[(crate::settings::SideThreadOpenTarget::Panel, "Side panel"), (crate::settings::SideThreadOpenTarget::Main, "Main view")],
                    settings.side_thread_open_target, theme, cx, |target, s| s.side_thread_open_target = target,
                )).into_any_element()],
                theme,
            ).into_any_element(),
            SettingsSection::render(
                "Activity",
                vec![
                    page.setting_row(
                        "Transcript mode",
                        "Verbose expands every step. Auto folds completed work. Zen keeps final answers. Grouped keeps tool summaries in the transcript.",
                        theme,
                    )
                    .child(page.select_preference(
                        "tool-call-visibility",
                        &[
                            (crate::settings::ToolCallVisibility::Verbose, "Verbose"),
                            (crate::settings::ToolCallVisibility::Auto, "Auto"),
                            (crate::settings::ToolCallVisibility::ShowAll, "Grouped"),
                            (crate::settings::ToolCallVisibility::HideSuccessful, "Hide successful"),
                            (crate::settings::ToolCallVisibility::HideAll, "Hide all"),
                            (crate::settings::ToolCallVisibility::Zen, "Zen"),
                        ],
                        settings.tool_call_visibility,
                        theme,
                        cx,
                        |visibility, settings| settings.tool_call_visibility = visibility,
                    ))
                    .into_any_element(),
                    page.setting_row(
                        "Expand tool calls",
                        "Show each tool call's input and output without clicking it open.",
                        theme,
                    )
                    .child(page.toggle(
                        "expand-tools",
                        settings.expand_tools,
                        true,
                        theme,
                        cx,
                        |on, _, cx| {
                            SettingsStore::update(cx, |settings| settings.expand_tools = on)
                        },
                    ))
                    .into_any_element(),
                    page.setting_row(
                        "Expand thinking",
                        "Show the model's reasoning in full instead of a collapsed summary.",
                        theme,
                    )
                    .child(page.toggle(
                        "expand-thinking",
                        settings.expand_thinking,
                        true,
                        theme,
                        cx,
                        |on, _, cx| {
                            SettingsStore::update(cx, |settings| settings.expand_thinking = on)
                        },
                    ))
                    .into_any_element(),
                ],
                theme,
            )
            .into_any_element(),
        ]
    }
}

pub(super) struct DiffsSettingsPanel;
impl DiffsSettingsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        vec![SettingsSection::render(
            "Diffs",
            vec![
                page.setting_row(
                    "Default diff file state",
                    "Start with files expanded or collapsed when opening diffs.",
                    theme,
                )
                .child(page.select_preference(
                    "diff-file-state",
                    &[(false, "Expanded"), (true, "Collapsed")],
                    settings.diff_files_collapsed,
                    theme,
                    cx,
                    |collapsed, s| s.diff_files_collapsed = collapsed,
                ))
                .into_any_element(),
                page.word_wrap_row(settings, theme, cx),
                page.workspace_action_row(
                    "Open changes",
                    "Review the active thread’s Git changes.",
                    "Show diff",
                    || SettingsPageEvent::OpenChanges,
                    theme,
                    cx,
                ),
            ],
            theme,
        )
        .into_any_element()]
    }
}
