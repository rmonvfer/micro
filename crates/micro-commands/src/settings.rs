//! Declarative settings registry for `/settings` and `/set`.
//!
//! Each setting is defined once in [`SETTINGS`], providing its display label, current-value
//! formatter, interactive picker choices, `/set <name>` description, and `/set <name> <value>`
//! parser/validator so the four views can never drift apart.

use crate::PickerItem;

/// Specification of a single user-configurable setting.
pub struct SettingSpec {
    pub key: &'static str,
    pub label: &'static str,
    pub format_value: fn(&micro_config::Settings) -> String,
    pub choices: fn(&micro_config::Settings) -> Option<Vec<PickerItem>>,
    pub describe: fn(&micro_config::Settings) -> String,
    pub assign: fn(&mut micro_config::Config, &str) -> Result<(), String>,
}

fn on_off(value: bool) -> &'static str {
    match value {
        true => "on",
        false => "off",
    }
}

fn parse_flag(value: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        other => Err(format!("`{other}` is not on or off")),
    }
}

fn parse_bounded(value: &str, limit: u64) -> Result<u64, String> {
    let parsed: u64 = value
        .parse()
        .map_err(|_| format!("`{value}` is not a number"))?;
    match (1..=limit).contains(&parsed) {
        true => Ok(parsed),
        false => Err(format!("{value} is outside 1 to {limit}")),
    }
}

fn kebab(name: &str) -> String {
    let mut out = String::new();
    for (index, character) in name.chars().enumerate() {
        if character.is_uppercase() && index > 0 {
            out.push('-');
        }
        out.extend(character.to_lowercase());
    }
    out
}

fn picker_items(key: &str, entries: &[(&str, &str, bool)]) -> Option<Vec<PickerItem>> {
    Some(
        entries
            .iter()
            .map(|&(value, detail, current)| {
                PickerItem::new(value, detail, format!("/set {key} {value}")).current(current)
            })
            .collect(),
    )
}

fn bool_choices(key: &str, current: bool) -> Option<Vec<PickerItem>> {
    picker_items(key, &[("on", "", current), ("off", "", !current)])
}

fn numeric_choices(
    key: &str,
    values: impl IntoIterator<Item = u64>,
    unit: &str,
    current: u64,
) -> Option<Vec<PickerItem>> {
    Some(
        values
            .into_iter()
            .map(|value| {
                PickerItem::new(value.to_string(), unit, format!("/set {key} {value}"))
                    .current(value == current)
            })
            .collect(),
    )
}

/// The sandbox policy in force, as a name to show.
pub(crate) fn policy_name(settings: &micro_config::Settings) -> &str {
    let Some(written) = &settings.sandbox else {
        return "workspace-write";
    };
    written
        .as_str()
        .or_else(|| written.get("mode").and_then(serde_json::Value::as_str))
        .unwrap_or("workspace-write")
}

/// What a session may spend, as an amount to show.
pub(crate) fn spending_limit(budget: f64) -> String {
    match budget > 0.0 {
        true => format!("${budget:.2}"),
        false => "no ceiling".to_string(),
    }
}

macro_rules! bool_setting {
    ($key:literal, $label:literal, $field:ident) => {
        SettingSpec {
            key: $key,
            label: $label,
            format_value: |now| on_off(now.$field).to_string(),
            choices: |now| bool_choices($key, now.$field),
            describe: |now| format!("{} is {} (on or off)", $key, now.$field),
            assign: |config, value| {
                config.$field = Some(parse_flag(value)?);
                Ok(())
            },
        }
    };
}

/// Single authoritative list of all `/set`-configurable settings.
pub const SETTINGS: &[SettingSpec] = &[
    SettingSpec {
        key: "default_project_trust",
        label: "Default project trust",
        format_value: |now| format!("{:?}", now.default_project_trust).to_lowercase(),
        choices: |now| {
            let cur = format!("{:?}", now.default_project_trust).to_lowercase();
            picker_items(
                "default_project_trust",
                &[
                    ("ask", "ask about each project", cur == "ask"),
                    ("always", "trust every project", cur == "always"),
                    ("never", "trust no project", cur == "never"),
                ],
            )
        },
        describe: |now| {
            format!(
                "default_project_trust is {} (ask, always or never)",
                format!("{:?}", now.default_project_trust).to_lowercase()
            )
        },
        assign: |config, value| {
            config.default_project_trust = Some(match value.to_ascii_lowercase().as_str() {
                "ask" => micro_config::ProjectTrust::Ask,
                "always" => micro_config::ProjectTrust::Always,
                "never" => micro_config::ProjectTrust::Never,
                other => return Err(format!("`{other}` is not ask, always or never")),
            });
            Ok(())
        },
    },
    bool_setting!("auto_compact", "Auto-compact", auto_compact),
    bool_setting!("hide_thinking", "Hide thinking", hide_thinking),
    bool_setting!("show_images", "Show images", show_images),
    SettingSpec {
        key: "image_width_cells",
        label: "Image width",
        format_value: |now| format!("{} cells", now.image_width_cells),
        choices: |now| {
            numeric_choices(
                "image_width_cells",
                (10..=100).step_by(10),
                "cells",
                now.image_width_cells as u64,
            )
        },
        describe: |now| format!("image_width_cells is {} (cells)", now.image_width_cells),
        assign: |config, value| {
            config.image_width_cells = Some(parse_bounded(value, 500)? as u16);
            Ok(())
        },
    },
    bool_setting!(
        "auto_resize_images",
        "Auto-resize images",
        auto_resize_images
    ),
    bool_setting!("block_images", "Block images", block_images),
    bool_setting!("skill_commands", "Skill commands", skill_commands),
    SettingSpec {
        key: "content_padding",
        label: "Content padding",
        format_value: |now| now.content_padding.to_string(),
        choices: |now| {
            numeric_choices(
                "content_padding",
                0..=3,
                "columns",
                now.content_padding as u64,
            )
        },
        describe: |now| format!("content_padding is {} (columns)", now.content_padding),
        assign: |config, value| {
            config.content_padding = Some(
                value
                    .parse::<u16>()
                    .map_err(|_| format!("`{value}` is not a number"))?
                    .min(20),
            );
            Ok(())
        },
    },
    SettingSpec {
        key: "output_pad",
        label: "Transcript padding",
        format_value: |now| now.output_pad.to_string(),
        choices: |now| numeric_choices("output_pad", 0..=1, "columns", now.output_pad as u64),
        describe: |now| {
            format!(
                "output_pad is {} (columns beside the transcript, 0 or 1)",
                now.output_pad
            )
        },
        assign: |config, value| {
            config.output_pad = Some(match value {
                "0" => 0,
                "1" => 1,
                other => return Err(format!("`{other}` is not 0 or 1")),
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "interface_padding",
        label: "Interface padding",
        format_value: |now| now.interface_padding.to_string(),
        choices: |now| {
            numeric_choices(
                "interface_padding",
                0..=3,
                "columns and rows",
                now.interface_padding as u64,
            )
        },
        describe: |now| {
            format!(
                "interface_padding is {} (columns and rows around the interface)",
                now.interface_padding
            )
        },
        assign: |config, value| {
            config.interface_padding = Some(
                value
                    .parse::<u16>()
                    .map_err(|_| format!("`{value}` is not a number"))?
                    .min(20),
            );
            Ok(())
        },
    },
    SettingSpec {
        key: "autocomplete_max_items",
        label: "Autocomplete max items",
        format_value: |now| now.autocomplete_max_items.to_string(),
        choices: |now| {
            numeric_choices(
                "autocomplete_max_items",
                3..=20,
                "rows",
                now.autocomplete_max_items as u64,
            )
        },
        describe: |now| {
            format!(
                "autocomplete_max_items is {} (rows)",
                now.autocomplete_max_items
            )
        },
        assign: |config, value| {
            config.autocomplete_max_items = Some(parse_bounded(value, 50)? as usize);
            Ok(())
        },
    },
    bool_setting!(
        "show_hardware_cursor",
        "Show hardware cursor",
        show_hardware_cursor
    ),
    bool_setting!("terminal_progress", "Terminal progress", terminal_progress),
    bool_setting!("copy_on_select", "Copy on select", copy_on_select),
    bool_setting!("half_page_scroll", "Half-page scrolling", half_page_scroll),
    SettingSpec {
        key: "quiet_startup",
        label: "Quiet startup",
        format_value: |now| now.quiet_startup.to_string(),
        choices: |now| {
            picker_items(
                "quiet_startup",
                &[
                    (
                        "off",
                        "the header and what was loaded",
                        now.quiet_startup == micro_config::QuietStartup::Off,
                    ),
                    (
                        "header",
                        "the header alone",
                        now.quiet_startup == micro_config::QuietStartup::Header,
                    ),
                    (
                        "on",
                        "nothing",
                        now.quiet_startup == micro_config::QuietStartup::On,
                    ),
                ],
            )
        },
        describe: |now| {
            format!(
                "quiet_startup is {} (on, off, or header)",
                now.quiet_startup
            )
        },
        assign: |config, value| {
            config.quiet_startup = Some(value.parse()?);
            Ok(())
        },
    },
    bool_setting!(
        "collapse_changelog",
        "Collapse changelog",
        collapse_changelog
    ),
    bool_setting!("warnings", "Warnings", warnings),
    bool_setting!(
        "cache_miss_notices",
        "Cache miss notices",
        cache_miss_notices
    ),
    SettingSpec {
        key: "double_escape",
        label: "Double-escape action",
        format_value: |now| format!("{:?}", now.double_escape).to_lowercase(),
        choices: |now| {
            let cur = format!("{:?}", now.double_escape).to_lowercase();
            picker_items(
                "double_escape",
                &[
                    ("tree", "show the conversation's branches", cur == "tree"),
                    ("fork", "branch from a message", cur == "fork"),
                    ("none", "do nothing", cur == "none"),
                ],
            )
        },
        describe: |now| {
            format!(
                "double_escape is {} (tree, fork or none)",
                format!("{:?}", now.double_escape).to_lowercase()
            )
        },
        assign: |config, value| {
            config.double_escape = Some(match value.to_ascii_lowercase().as_str() {
                "tree" => micro_config::DoubleEscape::Tree,
                "fork" => micro_config::DoubleEscape::Fork,
                "none" => micro_config::DoubleEscape::None,
                other => return Err(format!("`{other}` is not tree, fork or none")),
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "follow_up_mode",
        label: "Follow-up mode",
        format_value: |now| format!("{:?}", now.follow_up_mode).to_lowercase(),
        choices: |now| {
            let cur = format!("{:?}", now.follow_up_mode).to_lowercase();
            picker_items(
                "follow_up_mode",
                &[
                    ("queue", "wait for the turn to finish", cur == "queue"),
                    ("interrupt", "stop the turn and send", cur == "interrupt"),
                ],
            )
        },
        describe: |now| {
            format!(
                "follow_up_mode is {} (queue or interrupt)",
                format!("{:?}", now.follow_up_mode).to_lowercase()
            )
        },
        assign: |config, value| {
            config.follow_up_mode = Some(match value.to_ascii_lowercase().as_str() {
                "queue" => micro_config::FollowUpMode::Queue,
                "interrupt" => micro_config::FollowUpMode::Interrupt,
                other => return Err(format!("`{other}` is not queue or interrupt")),
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "http_idle_timeout",
        label: "HTTP idle timeout",
        format_value: |now| format!("{} seconds", now.http_idle_timeout),
        choices: |now| {
            numeric_choices(
                "http_idle_timeout",
                [30, 60, 120, 300, 600, 1200, 3600],
                "seconds",
                now.http_idle_timeout,
            )
        },
        describe: |now| format!("http_idle_timeout is {} (seconds)", now.http_idle_timeout),
        assign: |config, value| {
            config.http_idle_timeout = Some(parse_bounded(value, 3600)?);
            Ok(())
        },
    },
    SettingSpec {
        key: "scoped_models",
        label: "Scoped models",
        format_value: |now| match now.scoped_models.is_empty() {
            true => "the whole catalog".to_string(),
            false => now.scoped_models.join(", "),
        },
        choices: |_| None,
        describe: |now| {
            format!(
                "scoped_models is {} (a comma-separated list, or `all`)",
                match now.scoped_models.is_empty() {
                    true => "all".to_string(),
                    false => now.scoped_models.join(","),
                }
            )
        },
        assign: |config, value| {
            config.scoped_models = Some(match value.eq_ignore_ascii_case("all") {
                true => Vec::new(),
                false => value
                    .split(',')
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect(),
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "transport",
        label: "Transport",
        format_value: |now| format!("{} (ChatGPT Codex)", now.transport),
        choices: |_| {
            picker_items(
                "transport",
                &[("sse", "how the Codex backend answers", true)],
            )
        },
        describe: |now| {
            format!(
                "transport is {} (sse or auto; the ChatGPT Codex backend)",
                now.transport
            )
        },
        assign: |config, value| {
            let chosen = micro_provider::Transport::named(value).ok_or_else(|| {
                format!("micro speaks sse, not `{value}`; the Codex backend is reached over SSE")
            })?;
            config.transport = Some(chosen.name().to_string());
            Ok(())
        },
    },
    bool_setting!(
        "anthropic_extra_usage",
        "Anthropic extra usage",
        anthropic_extra_usage
    ),
    SettingSpec {
        key: "tui_mode",
        label: "TUI mode",
        format_value: |now| format!("{:?}", now.tui_mode).to_lowercase(),
        choices: |now| {
            let cur = format!("{:?}", now.tui_mode).to_lowercase();
            picker_items(
                "tui_mode",
                &[
                    (
                        "regular",
                        "draw inline, leaving the scrollback",
                        cur == "regular",
                    ),
                    ("fullscreen", "take the whole terminal", cur == "fullscreen"),
                ],
            )
        },
        describe: |now| {
            format!(
                "tui_mode is {} (regular or fullscreen)",
                format!("{:?}", now.tui_mode).to_lowercase()
            )
        },
        assign: |config, value| {
            config.tui_mode = Some(match value.to_ascii_lowercase().as_str() {
                "regular" => micro_config::TuiMode::Regular,
                "fullscreen" => micro_config::TuiMode::Fullscreen,
                other => return Err(format!("`{other}` is not regular or fullscreen")),
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "steering_mode",
        label: "Steering mode",
        format_value: |now| kebab(&format!("{:?}", now.steering_mode)),
        choices: |now| {
            let cur = kebab(&format!("{:?}", now.steering_mode));
            picker_items(
                "steering_mode",
                &[
                    (
                        "one-at-a-time",
                        "the oldest, and the rest after it",
                        cur == "one-at-a-time",
                    ),
                    ("all", "every one of them, as one message", cur == "all"),
                ],
            )
        },
        describe: |now| {
            format!(
                "steering_mode is {} (one-at-a-time or all)",
                kebab(&format!("{:?}", now.steering_mode))
            )
        },
        assign: |config, value| {
            config.steering_mode = Some(match value.to_ascii_lowercase().as_str() {
                "one-at-a-time" => micro_config::SteeringMode::OneAtATime,
                "all" => micro_config::SteeringMode::All,
                other => return Err(format!("`{other}` is not one-at-a-time or all")),
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "tree_filter_mode",
        label: "Tree filter mode",
        format_value: |now| kebab(&format!("{:?}", now.tree_filter_mode)),
        choices: |now| {
            let cur = kebab(&format!("{:?}", now.tree_filter_mode));
            picker_items(
                "tree_filter_mode",
                &[
                    ("default", "prompts and answers", cur == "default"),
                    ("no-tools", "without what the tools did", cur == "no-tools"),
                    ("user-only", "only what was written", cur == "user-only"),
                    (
                        "labeled-only",
                        "only what has a name",
                        cur == "labeled-only",
                    ),
                    ("all", "everything there is", cur == "all"),
                ],
            )
        },
        describe: |now| {
            format!(
                "tree_filter_mode is {} (default, no-tools, user-only, labeled-only or all)",
                kebab(&format!("{:?}", now.tree_filter_mode))
            )
        },
        assign: |config, value| {
            config.tree_filter_mode = Some(match value.to_ascii_lowercase().as_str() {
                "default" => micro_config::TreeFilter::Default,
                "no-tools" => micro_config::TreeFilter::NoTools,
                "user-only" => micro_config::TreeFilter::UserOnly,
                "labeled-only" => micro_config::TreeFilter::LabeledOnly,
                "all" => micro_config::TreeFilter::All,
                other => {
                    return Err(format!(
                        "`{other}` is not default, no-tools, user-only, labeled-only or all"
                    ));
                }
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "mermaid",
        label: "Mermaid diagrams",
        format_value: |now| kebab(&format!("{:?}", now.mermaid)),
        choices: |now| {
            let cur = kebab(&format!("{:?}", now.mermaid));
            picker_items(
                "mermaid",
                &[
                    (
                        "off",
                        "leave it as the code it was written as",
                        cur == "off",
                    ),
                    (
                        "final",
                        "draw it once the answer is complete",
                        cur == "final",
                    ),
                    ("streaming", "draw it as it arrives", cur == "streaming"),
                ],
            )
        },
        describe: |now| {
            format!(
                "mermaid is {} (off, final or streaming)",
                kebab(&format!("{:?}", now.mermaid))
            )
        },
        assign: |config, value| {
            config.mermaid = Some(match value.to_ascii_lowercase().as_str() {
                "off" => micro_config::Mermaid::Off,
                "final" => micro_config::Mermaid::Final,
                "streaming" => micro_config::Mermaid::Streaming,
                other => return Err(format!("`{other}` is not off, final or streaming")),
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "fullscreen_exit_output",
        label: "Fullscreen exit output",
        format_value: |now| kebab(&format!("{:?}", now.fullscreen_exit_output)),
        choices: |now| {
            let cur = kebab(&format!("{:?}", now.fullscreen_exit_output));
            picker_items(
                "fullscreen_exit_output",
                &[
                    (
                        "transcript",
                        "leave the conversation on screen",
                        cur == "transcript",
                    ),
                    (
                        "resume-hint",
                        "leave only the line that brings it back",
                        cur == "resume-hint",
                    ),
                ],
            )
        },
        describe: |now| {
            format!(
                "fullscreen_exit_output is {} (transcript or resume-hint)",
                kebab(&format!("{:?}", now.fullscreen_exit_output))
            )
        },
        assign: |config, value| {
            config.fullscreen_exit_output = Some(match value.to_ascii_lowercase().as_str() {
                "transcript" => micro_config::ExitOutput::Transcript,
                "resume-hint" => micro_config::ExitOutput::ResumeHint,
                other => return Err(format!("`{other}` is not transcript or resume-hint")),
            });
            Ok(())
        },
    },
    SettingSpec {
        key: "fullscreen_scrollbar",
        label: "Fullscreen scrollbar",
        format_value: |now| kebab(&format!("{:?}", now.fullscreen_scrollbar)),
        choices: |now| {
            let cur = kebab(&format!("{:?}", now.fullscreen_scrollbar));
            picker_items(
                "fullscreen_scrollbar",
                &[
                    ("auto", "when there is more than fits", cur == "auto"),
                    ("always", "whether or not there is", cur == "always"),
                    ("hidden", "never", cur == "hidden"),
                ],
            )
        },
        describe: |now| {
            format!(
                "fullscreen_scrollbar is {} (auto, always or hidden)",
                kebab(&format!("{:?}", now.fullscreen_scrollbar))
            )
        },
        assign: |config, value| {
            config.fullscreen_scrollbar = Some(match value.to_ascii_lowercase().as_str() {
                "auto" => micro_config::Scrollbar::Auto,
                "always" => micro_config::Scrollbar::Always,
                "hidden" => micro_config::Scrollbar::Hidden,
                other => return Err(format!("`{other}` is not auto, always or hidden")),
            });
            Ok(())
        },
    },
    bool_setting!("clear_on_shrink", "Clear on shrink", clear_on_shrink),
    SettingSpec {
        key: "sandbox",
        label: "Sandbox",
        format_value: |now| policy_name(now).to_string(),
        choices: |now| {
            let cur = policy_name(now);
            picker_items(
                "sandbox",
                &[
                    (
                        "read-only",
                        "read anything, write nothing",
                        cur == "read-only",
                    ),
                    (
                        "workspace-write",
                        "write inside this workspace only",
                        cur == "workspace-write",
                    ),
                    ("full", "no confinement at all", cur == "full"),
                ],
            )
        },
        describe: |now| {
            format!(
                "sandbox is {} (read-only, workspace-write or full)",
                policy_name(now)
            )
        },
        assign: |config, value| {
            let policy = value.to_ascii_lowercase();
            if !["read-only", "workspace-write", "full"].contains(&policy.as_str()) {
                return Err(format!(
                    "`{value}` is not read-only, workspace-write or full"
                ));
            }
            config.sandbox = Some(policy.into());
            Ok(())
        },
    },
    SettingSpec {
        key: "budget",
        label: "Budget",
        format_value: |now| spending_limit(now.budget),
        choices: |now| {
            picker_items(
                "budget",
                &[
                    ("0", "no ceiling", now.budget <= 0.0),
                    ("1", "dollars a session", now.budget == 1.0),
                    ("5", "dollars a session", now.budget == 5.0),
                    ("10", "dollars a session", now.budget == 10.0),
                    ("25", "dollars a session", now.budget == 25.0),
                    ("100", "dollars a session", now.budget == 100.0),
                ],
            )
        },
        describe: |now| {
            format!(
                "budget is {} (US dollars one session may spend; 0 is no ceiling)",
                spending_limit(now.budget)
            )
        },
        assign: |config, value| {
            let amount: f64 = value
                .trim_start_matches('$')
                .parse()
                .map_err(|_| format!("`{value}` is not an amount"))?;
            if !amount.is_finite() || amount < 0.0 {
                return Err(format!("`{value}` is not an amount a session could spend"));
            }
            config.budget = Some(amount);
            Ok(())
        },
    },
];

/// Look up a setting specification by its canonical key.
pub fn find(key: &str) -> Option<&'static SettingSpec> {
    SETTINGS.iter().find(|spec| spec.key == key)
}

pub(crate) fn menu_items(now: &micro_config::Settings) -> Vec<PickerItem> {
    SETTINGS
        .iter()
        .map(|spec| {
            PickerItem::new(
                spec.label,
                (spec.format_value)(now),
                format!("/set {}", spec.key),
            )
        })
        .collect()
}

pub(crate) fn settable(config: &micro_config::Config, name: &str) -> Option<Vec<PickerItem>> {
    let spec = find(name)?;
    let now = config
        .resolve(&micro_config::Overrides::default(), |_| None)
        .ok()?;
    (spec.choices)(&now)
}

pub(crate) fn describe(config: &micro_config::Config, name: &str) -> Option<String> {
    let spec = find(name)?;
    let now = config
        .resolve(&micro_config::Overrides::default(), |_| None)
        .ok()?;
    Some((spec.describe)(&now))
}

pub(crate) fn assign(
    config: &mut micro_config::Config,
    name: &str,
    value: &str,
) -> Result<(), String> {
    let Some(spec) = find(name) else {
        return Err(format!("There is no setting called `{name}`."));
    };
    (spec.assign)(config, value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_setting_has_unique_key_and_consistent_registry_hooks() {
        let mut seen = HashSet::new();
        let config = micro_config::Config::default();
        let now = config
            .resolve(&micro_config::Overrides::default(), |_| None)
            .unwrap();

        for spec in SETTINGS {
            assert!(
                seen.insert(spec.key),
                "duplicate setting key `{}`",
                spec.key
            );
            assert!(!spec.label.is_empty(), "empty label for `{}`", spec.key);
            assert!(
                describe(&config, spec.key).is_some(),
                "missing describe for `{}`",
                spec.key
            );
            let _ = (spec.format_value)(&now);
            if let Some(items) = settable(&config, spec.key) {
                for item in items {
                    let mut scratch = micro_config::Config::default();
                    assign(&mut scratch, spec.key, &item.label).unwrap_or_else(|error| {
                        panic!(
                            "choice `{}` for `{}` was rejected by assign: {error}",
                            item.label, spec.key
                        )
                    });
                }
            }
        }
    }
}
