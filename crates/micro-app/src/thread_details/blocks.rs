use super::sorting::{BlockId, CardUnit};
use super::{
    controls::{caption, DetailRow, DetailsSection, UsageRow},
    data, visible, Action, Density, Menu, ThreadDetails,
};
use crate::components::TruncateText;
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use crate::{
    automations::Automations,
    components::{button, icon, tooltip, FadeText},
    text_input::TextInput,
    theme::{self, Theme},
    thread_view::context_indicator::ContextIndicator,
    transcript::Entry,
};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, Entity};
use micro_runtime::tasks::TaskStatus;

fn activity_title(entries: &[Entry], fallback: &str) -> String {
    let start = entries
        .iter()
        .rposition(|entry| matches!(entry, Entry::User { .. }))
        .unwrap_or(0);
    if let Some(update) = crate::task_list::latest(&entries[start..])
        && let Some(list) = update.list()
        && let Some((step, _)) = list
            .steps
            .iter()
            .find(|(_, status)| *status == TaskStatus::Running)
    {
        return step.trim().to_owned();
    }
    if let Some(Entry::User { text, .. }) = entries.get(start)
        && let Some(line) = text.lines().map(str::trim).find(|line| !line.is_empty())
    {
        return line.chars().take(180).collect();
    }
    fallback.to_owned()
}

impl ThreadDetails {
    fn workspace_rows(
        &self,
        density: Density,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Vec<(BlockId, AnyElement)> {
        let thread = self.thread.read(cx);
        let cwd = thread.cwd();
        let path = cwd.to_string_lossy().to_string();
        let mut rows = Vec::new();
        if density == Density::Full && visible("environment", cx) {
            let name = if thread.state.worktree.is_some() {
                "Worktree"
            } else {
                "Local"
            };
            let trigger = DetailRow::new(
                "thread-workspace",
                if thread.state.worktree.is_some() {
                    "git-branch"
                } else {
                    "folder"
                },
                name,
                Action::Menu(Menu::Workspace),
            )
            .hint(path.clone())
            .dropdown(Menu::Workspace)
            .render(theme, cx);
            let mut options = Vec::new();
            if self.menu == Some(Menu::Workspace) {
                options.push(caption(&path, theme));
                options.push(
                    DetailRow::new(
                        "thread-reveal",
                        "folder",
                        "Reveal folder",
                        Action::Reveal(cwd.clone()),
                    )
                    .render(theme, cx),
                );
                options.push(
                    DetailRow::new(
                        "thread-copy-cwd",
                        "copy",
                        "Copy path",
                        Action::Copy(path.clone()),
                    )
                    .render(theme, cx),
                );
                options.push(
                    DetailRow::new(
                        "thread-terminal",
                        "terminal",
                        "Open terminal",
                        Action::Terminal,
                    )
                    .render(theme, cx),
                );
            }
            rows.push((
                BlockId::Environment,
                self.row_with_menu(trigger, options, theme, cx),
            ));
        }
        if density != Density::Essential && visible("openIn", cx) {
            let editor = self.editor(cx);
            let name = editor.as_deref().unwrap_or(if cfg!(target_os = "macos") {
                "Finder"
            } else {
                "file manager"
            });
            let trigger = DetailRow::new(
                "thread-open-editor",
                if editor.is_some() { "code" } else { "folder" },
                format!("Open in {name}"),
                Action::OpenEditor,
            )
            .dropdown(Menu::Editors)
            .hint(path)
            .render(theme, cx);
            let mut options = Vec::new();
            if self.menu == Some(Menu::Editors) {
                for name in &self.snapshot.editors {
                    options.push(
                        DetailRow::new(
                            format!("thread-editor-{name}"),
                            "code",
                            name.clone(),
                            Action::Editor(name.clone()),
                        )
                        .render(theme, cx),
                    );
                }
                options.push(
                    DetailRow::new(
                        "thread-editor-finder",
                        "folder",
                        "Reveal folder",
                        Action::Reveal(cwd),
                    )
                    .render(theme, cx),
                );
                options.push(
                    DetailRow::new(
                        "thread-editor-terminal",
                        "terminal",
                        "Terminal",
                        Action::Terminal,
                    )
                    .render(theme, cx),
                );
            }
            rows.push((
                BlockId::OpenIn,
                self.row_with_menu(trigger, options, theme, cx),
            ));
        }
        if !thread.state.chat && visible("scripts", cx) {
            let script_control =
                if self.snapshot.scripts.is_empty() && self.snapshot.script_error.is_none() {
                    DetailRow::new(
                        "thread-project-scripts",
                        "plus",
                        "Add project script",
                        Action::Menu(Menu::AddScript),
                    )
                } else {
                    DetailRow::new(
                        "thread-project-scripts",
                        "terminal",
                        "Actions",
                        Action::Menu(Menu::Scripts),
                    )
                    .dropdown(Menu::Scripts)
                    .hint("Project actions")
                };
            let trigger = script_control.render(theme, cx);
            let mut options = Vec::new();
            if self.menu == Some(Menu::Scripts) {
                if let Some(error) = &self.snapshot.script_error {
                    options.push(caption(error, theme));
                }
                for (i, script) in self.snapshot.scripts.iter().enumerate() {
                    options.push(
                        DetailRow::new(
                            format!("thread-script-{i}"),
                            "terminal",
                            script.name.clone(),
                            Action::Script(script.command.clone()),
                        )
                        .hint(script.command.clone())
                        .render(theme, cx),
                    );
                }
                options.push(
                    DetailRow::new(
                        "thread-add-script",
                        "plus",
                        "Add project script",
                        Action::Menu(Menu::AddScript),
                    )
                    .render(theme, cx),
                );
            }
            if self.menu == Some(Menu::AddScript) {
                options.push(self.script_form(theme, cx));
            }
            rows.push((
                BlockId::Scripts,
                self.row_with_menu(trigger, options, theme, cx),
            ));
        }
        rows
    }

    fn script_form(&self, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let field = |view: Entity<TextInput>| {
            div()
                .min_w_0()
                .px(theme.spacing(DynamicSpacing::Base08))
                .py(theme.spacing(DynamicSpacing::Base06))
                .rounded(theme::sizes::RADIUS_MD)
                .border_1()
                .border_color(theme.control_border())
                .bg(theme.control_fill())
                .child(view)
        };
        div()
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base06))
            .px(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base04))
            .child(field(self.script_name.clone()))
            .child(field(self.script_command.clone()))
            .child(
                div()
                    .flex()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .justify_end()
                    .child(
                        button("thread-cancel-script", None, "Cancel", theme).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.action(Action::Menu(Menu::Scripts), window, cx)
                            }),
                        ),
                    )
                    .child(
                        button(
                            "thread-save-script",
                            None,
                            if self.saving_script {
                                "Saving…"
                            } else {
                                "Save"
                            },
                            theme,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.action(Action::SaveScript, window, cx)
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn git_rows(
        &self,
        density: Density,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Vec<(BlockId, AnyElement)> {
        let mut rows = Vec::new();
        let Some(checkout) = &self.snapshot.checkout else {
            return rows;
        };
        let worktree = self.thread.read(cx).state.worktree.as_ref();
        if visible("branch", cx) {
            let branch = checkout
                .branch
                .as_deref()
                .or_else(|| worktree.map(|w| w.branch.as_str()))
                .unwrap_or("HEAD");
            let trigger = DetailRow::new(
                "thread-branch",
                "git-branch",
                branch,
                Action::Menu(Menu::Branch),
            )
            .dropdown(Menu::Branch)
            .render(theme, cx);
            let mut options = Vec::new();
            if self.menu == Some(Menu::Branch) {
                if let Some(commit) = &checkout.commit {
                    options.push(
                        DetailRow::new(
                            "thread-copy-commit",
                            "copy",
                            format!("Commit {}", &commit[..7]),
                            Action::Copy(commit.clone()),
                        )
                        .hint("Copy commit SHA")
                        .render(theme, cx),
                    );
                }
                options.push(
                    DetailRow::new(
                        "thread-copy-branch",
                        "copy",
                        "Copy branch name",
                        Action::Copy(branch.to_owned()),
                    )
                    .render(theme, cx),
                );
                if let Some(w) = worktree {
                    options.push(caption(format!("Based on {}", w.base), theme));
                }
            }
            rows.push((
                BlockId::Branch,
                self.row_with_menu(trigger, options, theme, cx),
            ));
        }
        let has_changes = checkout.changed > 0;
        if density == Density::Full
            && visible("gitActions", cx)
            && (has_changes || worktree.is_some())
        {
            let trigger = DetailRow::new(
                "thread-git",
                "git-fork",
                if has_changes { "Commit" } else { "Git actions" },
                if has_changes {
                    Action::Changes
                } else {
                    Action::Menu(Menu::Git)
                },
            )
            .dropdown(Menu::Git)
            .render(theme, cx);
            let mut options = Vec::new();
            if self.menu == Some(Menu::Git) {
                options.push(
                    DetailRow::new(
                        "thread-inspect",
                        "file-pen-line",
                        "Review changes",
                        Action::Changes,
                    )
                    .render(theme, cx),
                );
                if worktree.is_some() {
                    options.push(
                        DetailRow::new(
                            "thread-merge",
                            "git-merge",
                            "Merge worktree",
                            Action::Merge,
                        )
                        .render(theme, cx),
                    );
                    options.push(
                        DetailRow::new(
                            "thread-pull-request",
                            "git-pull-request",
                            "Create pull request",
                            Action::PullRequest,
                        )
                        .render(theme, cx),
                    );
                    options.push(
                        DetailRow::new(
                            "thread-discard-worktree",
                            "trash-2",
                            "Discard worktree",
                            Action::DiscardWorktree,
                        )
                        .render(theme, cx),
                    );
                }
                options.push(
                    DetailRow::new(
                        "thread-git-terminal",
                        "terminal",
                        "Open terminal",
                        Action::Terminal,
                    )
                    .render(theme, cx),
                );
            }
            rows.push((
                BlockId::Git,
                self.row_with_menu(trigger, options, theme, cx),
            ));
        }
        if visible("changes", cx) && has_changes {
            let noun = if checkout.changed == 1 {
                "file"
            } else {
                "files"
            };
            rows.push((
                BlockId::Git,
                DetailRow::new(
                    "thread-changes",
                    "file-diff",
                    format!("Review {} {noun}", checkout.changed),
                    Action::Changes,
                )
                .changes(checkout.additions, checkout.deletions)
                .hint(format!("Review changes in {} {noun}", checkout.changed))
                .render(theme, cx),
            ));
        }
        if density != Density::Essential
            && visible("repositories", cx)
            && !checkout.submodules.is_empty()
        {
            rows.push((
                BlockId::Repositories,
                DetailRow::new(
                    "thread-root-repo",
                    "folder",
                    checkout
                        .root
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                    Action::Reveal(checkout.root.clone()),
                )
                .render(theme, cx),
            ));
            for (name, path) in &checkout.submodules {
                rows.push((
                    BlockId::Repositories,
                    DetailRow::new(
                        format!("thread-repo-{name}"),
                        "git-branch",
                        name.clone(),
                        Action::Reveal(path.clone()),
                    )
                    .render(theme, cx),
                ));
            }
        }
        rows
    }

    pub(super) fn fitting_sections(
        &self,
        theme: &Theme,
        window: &gpui::Window,
        cx: &Context<Self>,
    ) -> (Density, Vec<CardUnit>) {
        for density in [Density::Full, Density::Compact] {
            let sections = self.data_sections(density, theme, window, cx);
            let visible: Vec<_> = sections
                .iter()
                .map(|section| section.fitting_height(theme, cx))
                .filter(|height| *height > px(0.))
                .collect();
            let height = visible.iter().fold(px(0.), |sum, height| sum + *height)
                + px(2. + visible.len().saturating_sub(1) as f32);
            if height <= self.available_height {
                return (density, sections);
            }
        }
        (
            Density::Essential,
            self.data_sections(Density::Essential, theme, window, cx),
        )
    }

    fn data_sections(
        &self,
        density: Density,
        theme: &Theme,
        window: &gpui::Window,
        cx: &Context<Self>,
    ) -> Vec<CardUnit> {
        let thread = self.thread.read(cx);
        let mut sections: Vec<_> = self
            .workspace_rows(density, theme, cx)
            .into_iter()
            .chain(self.git_rows(density, theme, cx))
            .map(|(id, row)| (id, DetailsSection::new(None, vec![row])))
            .collect();
        if thread.is_running() || thread.needs_answer() {
            let (stage, tool) = thread.activity();
            let (glyph, action, tint) = if let Some(tool) = tool {
                let label = crate::tool_label::describe(tool, true);
                let mut action = label.verb;
                if let Some(target) = label.target {
                    action.push(' ');
                    action.push_str(target.lines().next().unwrap_or_default());
                }
                (label.icon, action, theme.text_accent)
            } else if thread.needs_answer() {
                ("circle-alert", stage.to_owned(), theme.warning())
            } else {
                ("loader-circle", stage.to_owned(), theme.text_accent)
            };
            let title = activity_title(&thread.transcript.entries, &thread.state.title);
            let description = format!("{title}\n{action}");
            let line = ButtonSize::Compact.rems();
            let glyph = div().flex().flex_none().items_center().h(line).child(icon(
                glyph,
                IconSize::XSmall.rems(),
                tint,
            ));
            let row = div()
                .id("details-active-agent")
                .debug_selector(|| "details-active-agent".into())
                .role(gpui::Role::Status)
                .aria_label(description.clone())
                .tooltip(tooltip(description))
                .flex()
                .min_w_0()
                .gap(theme.spacing(DynamicSpacing::Base06))
                .pr(theme.spacing(DynamicSpacing::Base04))
                .pb(theme.spacing(DynamicSpacing::Base08))
                .line_height(line)
                .child(glyph)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .debug_selector(|| "activity-title".into())
                                .h(line)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_size(LabelSize::Default.rems())
                                .text_color(theme.text)
                                .child(FadeText::new(title, theme.elevated_surface).render()),
                        )
                        .child(
                            div()
                                .debug_selector(|| "activity-status".into())
                                .h(line)
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text_muted)
                                .child(FadeText::new(action, theme.elevated_surface).render()),
                        ),
                );
            sections.push((
                BlockId::Agent,
                DetailsSection::activity(row.into_any_element(), theme),
            ));
        }
        if !self.terminals.is_empty() {
            let rows = self.terminals.iter().map(|(dock, title, running)| {
                let name = match dock {
                    crate::store::TerminalDock::Bottom => "Drawer",
                    crate::store::TerminalDock::Right => "Panel",
                };
                DetailRow::new(
                    format!("thread-terminal-{name}"),
                    "terminal",
                    title.clone(),
                    Action::FocusTerminal(*dock),
                )
                .trailing(if *running { "Running" } else { name })
                .hint(format!("Focus terminal in {}", name.to_lowercase()))
                .render(theme, cx)
            });
            sections.push((
                BlockId::Terminals,
                DetailsSection::new(Some("Terminals"), rows.collect()).fitting_rows(0),
            ));
        }
        if visible("servers", cx) {
            sections.push((
                BlockId::Servers,
                DetailsSection::new(
                    Some("Servers"),
                    self.snapshot
                        .servers
                        .iter()
                        .map(|server| {
                            DetailRow::new(
                                format!("thread-server-{}", server.port),
                                "server",
                                format!("localhost:{}", server.port),
                                Action::OpenServer(server.port),
                            )
                            .hint(server.process.clone())
                            .render(theme, cx)
                        })
                        .collect(),
                )
                .fitting_rows(0),
            ));
        }
        if density == Density::Full && visible("automations", cx) {
            sections.push((
                BlockId::Automations,
                DetailsSection::new(
                    Some("Automations"),
                    Automations::get(cx)
                        .iter()
                        .filter(|a| a.last_thread_key.as_ref() == Some(&thread.state.key))
                        .map(|a| {
                            DetailRow::new(
                                format!("thread-automation-{}", a.id),
                                "history",
                                a.name.clone(),
                                Action::Run(a.clone()),
                            )
                            .trailing("Run now")
                            .hint(a.schedule.summary())
                            .render(theme, cx)
                        })
                        .collect(),
                )
                .fitting_rows(0),
            ));
        }
        if visible("lineage", cx)
            && let Some(section) = self.lineage_section(theme, cx)
        {
            sections.push((BlockId::Relationships, section.fitting_rows(0)));
        }
        if visible("sideChats", cx) && !self.side_chats.is_empty() {
            let running = self.side_chats.iter().filter(|chat| chat.running).count();
            let title = if running > 0 {
                format!("Side chats · {running} running")
            } else {
                "Side chats".to_owned()
            };
            let rows = self
                .side_chats
                .iter()
                .map(|chat| {
                    let key = &chat.thread.read(cx).state.key;
                    DetailRow::new(
                        format!("details-side-chat-{key}"),
                        "message-square-text",
                        chat.title.clone(),
                        Action::SideChat(chat.thread.clone(), false),
                    )
                    .hint("Open side chat")
                    .render(theme, cx)
                })
                .collect();
            sections.push((
                BlockId::Relationships,
                DetailsSection::new(Some(&title), rows).fitting_rows(0),
            ));
        }
        if visible("tasks", cx) {
            let plan = crate::task_list::latest(&thread.transcript.entries);
            if let Some(list) = plan.as_ref().and_then(|update| update.list())
                && !list.steps.is_empty()
            {
                let done = list.completed();
                let current = list.current_index();
                let steps = list.steps;
                if density != Density::Full {
                    let current = current.map_or("All done", |index| steps[index].0);
                    sections.push((
                        BlockId::Tasks,
                        DetailsSection::meters(vec![div()
                            .flex()
                            .min_w_0()
                            .items_center()
                            .h(ButtonSize::Default.rems())
                            .gap(theme.spacing(DynamicSpacing::Base08))
                            .px(theme.spacing(DynamicSpacing::Base08))
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child("Tasks")
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate_text()
                                    .text_color(theme.text)
                                    .child(current.to_owned()),
                            )
                            .child(format!("{done}/{}", steps.len()))
                            .into_any_element()]),
                    ));
                } else {
                    let mut rows = vec![DetailRow::new(
                        "details-tasks",
                        if self.tasks_expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        "Tasks",
                        Action::ToggleTasks,
                    )
                    .trailing(format!("{done}/{}", steps.len()))
                    .render(theme, cx)];
                    if !self.tasks_expanded && current.is_none() {
                        rows.push(caption("All done", theme));
                    }
                    rows.extend(
                        steps
                            .iter()
                            .enumerate()
                            .filter(|(index, _)| self.tasks_expanded || current == Some(*index))
                            .map(|(_, (label, status))| {
                                let (glyph, color) = match status {
                                    TaskStatus::Pending => ("circle-dot", theme.text_placeholder),
                                    TaskStatus::Running => ("circle-dot", theme.text_accent),
                                    TaskStatus::Completed => ("check", theme.status.success),
                                };
                                div()
                                    .flex()
                                    .min_w_0()
                                    .items_start()
                                    .gap(theme.spacing(DynamicSpacing::Base08))
                                    .px(theme.spacing(DynamicSpacing::Base08))
                                    .py(theme.spacing(DynamicSpacing::Base04))
                                    .child(icon(glyph, IconSize::Small.px(theme), color))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(LabelSize::Small.rems())
                                            .child((*label).to_owned()),
                                    )
                                    .into_any_element()
                            }),
                    );
                    sections.push((
                        BlockId::Tasks,
                        DetailsSection::new(None, rows).fitting_rows(1),
                    ));
                }
            }
        }
        if self.shows_codex_usage(cx)
            && let Some(cache) = super::quota::cache(cx)
        {
            let rows = cache.read(cx).rows();
            if !rows.is_empty() {
                let hovered = if self.has_open_menu() {
                    None
                } else {
                    self.hovered_allowance
                };
                sections.push((
                    BlockId::Usage,
                    UsageRow::section(rows, hovered, theme, window, cx),
                ));
            }
        }
        if visible("context", cx)
            && let Some(meter) = ContextIndicator::for_thread(thread)
        {
            sections.push((
                BlockId::Context,
                DetailsSection::meters(vec![self.context_meter(meter, theme, cx)]),
            ));
        }
        if visible("machineLoad", cx) {
            let load = self.snapshot.load;
            let mut rows = Vec::new();
            if let Some(percent) = load.cpu {
                rows.push(
                    UsageRow::new("CPU", Some(percent / 100.), format!("{percent:.0}%")).hint(
                        format!(
                            "{} logical CPUs",
                            std::thread::available_parallelism().map_or(1, |cpus| cpus.get())
                        ),
                    ),
                );
            }
            for (name, capacity) in [("Memory", load.memory), ("Disk", load.disk)] {
                if let Some(capacity) = capacity {
                    rows.push(
                        UsageRow::new(name, Some(capacity.fraction()), capacity.label()).hint(
                            format!(
                                "{} available",
                                data::format_bytes(capacity.total - capacity.used)
                            ),
                        ),
                    );
                }
            }
            sections.push((
                BlockId::MachineLoad,
                UsageRow::section(rows, None, theme, window, cx),
            ));
        }
        CardUnit::ordered(
            sections,
            &crate::settings::SettingsStore::get(cx).thread_details_order,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{ToolCall, ToolStatus};
    use serde_json::json;

    #[test]
    fn activity_names_the_running_step_and_stays_within_the_current_prompt() {
        let mut entries = vec![Entry::Tool(ToolCall {
            id: "plan".into(),
            name: "update_plan".into(),
            arguments: json!({"plan":[{"step":"Review", "status":"completed"},{"step":"Verify tests", "status":"in_progress"}]}),
            status: ToolStatus::Done,
            output: String::new(),
            nested: Vec::new(),
            child: None,
        })];
        assert_eq!(activity_title(&entries, "Release"), "Verify tests");
        entries.push(Entry::User {
            timestamp: 0,
            text: "\n Check the build\nInclude logs".into(),
            files: Vec::new(),
            images: Vec::new(),
        });
        assert_eq!(activity_title(&entries, "Release"), "Check the build");
        assert_eq!(activity_title(&[], "Release"), "Release");
    }
}
