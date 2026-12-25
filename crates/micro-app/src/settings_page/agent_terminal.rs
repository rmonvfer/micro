use super::*;

impl SettingsPage {
    pub(super) fn render_agent(
        &self,
        section: Section,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let micro = match &self.micro {
            Load::Loading => return vec![loading_card("Reading micro's settings…", theme)],
            Load::Failed(error) => {
                return vec![
                    notice_card(
                        "micro's config file could not be read",
                        error.clone(),
                        theme,
                    )
                    .into_any_element(),
                    card(theme)
                        .child(self.render_micro_file_row(None, theme))
                        .into_any_element(),
                ];
            }
            Load::Ready(micro) => micro.clone(),
        };
        let sandboxed = micro.sandbox.mode == SandboxMode::WorkspaceWrite;

        let mut elements = Vec::new();
        elements.extend(match section {
            Section::Tools => vec![SettingsSection::render("Agent tools", vec![
                    self.setting_row(
                        "Skills",
                        "Tell the model which skills it can reach for.",
                        theme,
                    )
                    .child(self.toggle(
                        "skill-commands",
                        micro.skill_commands,
                        true,
                        theme,
                        cx,
                        |on, page, cx| page.change_micro(MicroChange::SkillCommands(on), cx),
                    ))
                    .into_any_element(),
],theme).into_any_element()],
            Section::Threads => vec![SettingsSection::render("Conversation", vec![
                    self.setting_row(
                        "Auto-compaction",
                        "Summarize the conversation on its own once the context window fills up.",
                        theme,
                    )
                    .child(self.toggle(
                        "auto-compact",
                        micro.auto_compact,
                        true,
                        theme,
                        cx,
                        |on, page, cx| page.change_micro(MicroChange::AutoCompact(on), cx),
                    ))
                    .into_any_element(),
                    self.setting_row(
                        "Prompt cache warming",
                        "Keep the provider's prompt cache from expiring during long tool calls, or between turns too.",
                        theme,
                    )
                    .child(self.segmented(
                        "cache-warming",
                        &[
                            (CacheWarming::Off, "Off"),
                            (CacheWarming::Streaming, "While running"),
                            (CacheWarming::Idle, "Always"),
                        ],
                        micro.cache_warming,
                        theme,
                        cx,
                        |warming, page, cx| page.change_micro(MicroChange::CacheWarming(warming), cx),
                    ))
                    .into_any_element(),
                ],theme).into_any_element(),SettingsSection::render("Usage limits",vec![
                    self.setting_row(
                        "Session budget",
                        "Stop a session once it has spent this much, in US dollars.",
                        theme,
                    )
                    .child(self.stepper(
                        "budget",
                        micro.budget as f32,
                        BUDGET_RANGE,
                        5.,
                        budget_label(micro.budget),
                        theme,
                        cx,
                        |dollars, page, cx| page.change_micro(MicroChange::Budget(dollars as f64), cx),
                    ))
                    .into_any_element(),
],theme).into_any_element()],
            Section::Projects => vec![SettingsSection::render("Project defaults", vec![
                    self.setting_row(
                        "Project trust",
                        "Whether micro loads a project's own .micro settings and MCP servers without asking.",
                        theme,
                    )
                    .child(self.segmented(
                        "project-trust",
                        &[
                            (ProjectTrust::Ask, "Ask"),
                            (ProjectTrust::Always, "Always"),
                            (ProjectTrust::Never, "Never"),
                        ],
                        micro.default_project_trust,
                        theme,
                        cx,
                        |trust, page, cx| page.change_micro(MicroChange::ProjectTrust(trust), cx),
                    ))
                    .into_any_element(),
],theme).into_any_element()],
            Section::Access => vec![SettingsSection::render("Permissions", vec![
                    self.setting_row(
                        "Network access",
                        if sandboxed {
                            "Let sandboxed commands reach the network."
                        } else {
                            "Only applies to the Workspace sandbox."
                        },
                        theme,
                    )
                    .child(self.toggle(
                        "allow-network",
                        sandboxed && micro.sandbox.allow_network,
                        sandboxed,
                        theme,
                        cx,
                        |on, page, cx| page.change_micro(MicroChange::AllowNetwork(on), cx),
                    ))
                    .into_any_element(),
],theme).into_any_element()],
            _ => Vec::new(),
        });
        elements
    }

    pub(super) fn render_micro_file_row(
        &self,
        path: Option<&Path>,
        theme: &Theme,
    ) -> impl IntoElement {
        let path = path
            .map(Path::to_path_buf)
            .or_else(|| micro_settings::config_path().ok());
        file_row("micro config file", "micro-config-file", path, theme)
    }

    pub(super) fn render_terminal(
        &self,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            SettingsSection::render(
                "Text",
                vec![
                    self.setting_row("Font size", "Size of terminal text.", theme)
                        .child(self.stepper(
                            "terminal-font-size",
                            settings.font_size,
                            FONT_SIZE_RANGE,
                            0.5,
                            format!("{} pt", settings.font_size),
                            theme,
                            cx,
                            |size, _, cx| SettingsStore::update(cx, |settings| settings.font_size = size),
                        ))
                        .into_any_element(),
                    self.setting_row(
                        "Line height",
                        "Spacing between rows, as a multiple of the font size.",
                        theme,
                    )
                    .child(self.stepper(
                        "terminal-line-height",
                        settings.line_height,
                        LINE_HEIGHT_RANGE,
                        0.05,
                        format!("{:.2}×", settings.line_height),
                        theme,
                        cx,
                        |height, _, cx| SettingsStore::update(cx, |settings| settings.line_height = height),
                    ))
                    .into_any_element(),
                    self.setting_row(
                        "Padding",
                        "Space between the terminal text and the edges of the panel.",
                        theme,
                    )
                    .child(self.stepper(
                        "terminal-padding",
                        settings.terminal_padding,
                        TERMINAL_PADDING_RANGE,
                        2.,
                        format!("{} px", settings.terminal_padding),
                        theme,
                        cx,
                        |padding, _, cx| {
                            SettingsStore::update(cx, |settings| settings.terminal_padding = padding)
                        },
                    ))
                    .into_any_element(),
                ],
                theme,
            )
            .into_any_element(),
            SettingsSection::render(
                "Shell",
                vec![
                    self.setting_row(
                        "Shell integration",
                        "Prompt marks for navigation and command status in zsh and bash. Applies to new terminals.",
                        theme,
                    )
                    .child(self.toggle(
                        "shell-integration",
                        settings.shell_integration,
                        true,
                        theme,
                        cx,
                        |on, _, cx| SettingsStore::update(cx, |settings| settings.shell_integration = on),
                    ))
                    .into_any_element(),
                ],
                theme,
            )
            .into_any_element(),
        ]
    }

    pub(super) fn configuration_controls(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let settings_path = SettingsStore::path(cx);
        let armed = self.reset_armed;
        let micro_file = match &self.micro {
            Load::Ready(config) => Some(config.path.as_path()),
            _ => None,
        };
        SettingsSection::render(
                "Advanced",
                vec![
                    self.render_micro_file_row(micro_file, theme).into_any_element(),
                    self.setting_row(
                        "Settings file",
                        shorten_home(&settings_path),
                        theme,
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(8.))
                            .child({
                                let path = settings_path.clone();
                                button("reveal-settings", Some("folder"), "Reveal", theme)
                                    .on_click(move |_: &ClickEvent, _, cx| cx.reveal_path(&path))
                            })
                            .child({
                                let path = settings_path.clone();
                                button("open-settings", Some("file-pen-line"), "Open in Editor", theme)
                                    .on_click(move |_: &ClickEvent, _, cx| {
                                        cx.open_with_system(&path)
                                    })
                            }),
                    )
                    .into_any_element(),
                    self.setting_row(
                        "Reset settings",
                        "Put every harness setting back to its default. micro's settings are not touched.",
                        theme,
                    )
                    .child(
                        button(
                            "reset-settings",
                            Some(if armed { "circle-alert" } else { "refresh-cw" }),
                            if armed { "Click to Confirm" } else { "Reset…" },
                            theme,
                        )
                        .when(armed, |button| button.text_color(theme.error_foreground()))
                        .on_click(cx.listener(|page, _: &ClickEvent, _, cx| {
                            if page.reset_armed {
                                page.reset_armed = false;
                                SettingsStore::update(cx, |settings| *settings = Settings::default());
                            } else {
                                page.reset_armed = true;
                            }
                            cx.notify();
                        })),
                    )
                    .into_any_element(),
                ],
                theme,
            )
            .into_any_element()
    }
}
