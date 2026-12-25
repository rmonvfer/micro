//! Resolved settings, defaults, and layering helpers.

use crate::types::CacheWarming;
use crate::types::Capability;
use crate::types::CodemodeMode;
use crate::types::CompactionSettings;
use crate::types::DoubleEscape;
use crate::types::ExitOutput;
use crate::types::FollowUpMode;
use crate::types::ImageLimitSettings;
use crate::types::ImageProtocolSetting;
use crate::types::Mermaid;
use crate::types::QuietStartup;
use crate::types::Scrollbar;
use crate::types::SteeringMode;
use crate::types::Thinking;
use crate::types::TreeFilter;
use crate::types::TuiMode;
use crate::types::DEFAULT_CODEMODE_INLINE_BUDGET;
use crate::ConfigError;
use crate::ProjectTrust;
use crate::Result;
use crate::DEFAULT_THEME;
use serde_json::Value;
use std::collections::BTreeMap;
use std::str::FromStr;

/// Values supplied on the command line, each overriding everything below it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overrides {
    pub model: Option<String>,
    pub provider: Option<String>,
    pub thinking: Option<Thinking>,
    pub theme: Option<String>,
    pub live_models: Option<bool>,
}

/// The settings actually in force, with every default applied.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub model: Option<String>,
    pub provider: Option<String>,
    pub thinking: Thinking,
    pub theme: String,
    pub tui_mode: TuiMode,
    pub live_models: bool,

    pub auto_compact: bool,
    pub auto_update: bool,
    pub update_check_interval_hours: u64,
    pub hide_thinking: bool,
    pub show_images: bool,
    pub image_width_cells: u16,
    pub auto_resize_images: bool,
    pub block_images: bool,
    pub skill_commands: bool,
    pub content_padding: u16,
    pub interface_padding: u16,
    pub output_pad: u16,
    pub steering_mode: SteeringMode,
    pub tree_filter_mode: TreeFilter,
    pub fullscreen_exit_output: ExitOutput,
    pub fullscreen_scrollbar: Scrollbar,
    pub clear_on_shrink: bool,
    pub mermaid: Mermaid,
    pub autocomplete_max_items: usize,
    pub show_hardware_cursor: bool,
    pub terminal_progress: bool,
    pub quiet_startup: QuietStartup,
    pub collapse_changelog: bool,
    pub warnings: bool,
    pub cache_miss_notices: bool,
    pub double_escape: DoubleEscape,
    pub follow_up_mode: FollowUpMode,
    pub default_project_trust: ProjectTrust,
    pub http_idle_timeout: u64,
    pub scoped_models: Vec<String>,
    pub tool_search_threshold: usize,
    /// The `default_tools` entries, as written; [`resolve_default_tools`] reads them.
    pub default_tools: Option<Vec<String>>,
    pub compaction: CompactionSettings,
    pub image_limits: ImageLimitSettings,
    pub cache_warming: CacheWarming,
    pub prompt_cache_lifetimes: BTreeMap<String, u64>,
    pub anthropic_extra_usage: bool,
    pub transport: String,
    /// The sandbox policy the user settled on, if they settled on one.
    pub sandbox: Option<Value>,
    /// What one session may spend before it stops, in US dollars.
    pub budget: f64,
    pub extensions: Vec<String>,
    /// How `codemode` presents the other tools while it is offered.
    pub codemode_mode: CodemodeMode,
    /// Estimated tokens the tool declarations in the `codemode` description may use.
    pub codemode_inline_budget: usize,
    pub external_editor: Option<String>,
    pub copy_on_select: bool,
    pub half_page_scroll: bool,
    pub terminal_hyperlinks: Capability,
    pub terminal_images: ImageProtocolSetting,
    pub terminal_true_color: Capability,
}

/// The widest an image is drawn when nothing says otherwise.
pub const DEFAULT_IMAGE_WIDTH_CELLS: u16 = 60;
/// How far in from the terminal's edges the interface sits when nothing says otherwise.
pub const DEFAULT_PADDING: u16 = 0;
/// How many completions the command menu offers at once.
pub const DEFAULT_AUTOCOMPLETE_MAX_ITEMS: usize = 5;
/// How long a request may go without producing anything before it is given up on.
pub const DEFAULT_HTTP_IDLE_TIMEOUT: u64 = 120;
/// How the Codex backend answers when nothing says otherwise.
pub const DEFAULT_TRANSPORT: &str = "sse";

impl Default for Settings {
    fn default() -> Self {
        Settings {
            model: None,
            provider: None,
            tui_mode: TuiMode::default(),
            thinking: Thinking::default(),
            theme: DEFAULT_THEME.to_string(),
            live_models: false,

            auto_compact: true,
            auto_update: true,
            update_check_interval_hours: 24,
            hide_thinking: true,
            show_images: true,
            image_width_cells: DEFAULT_IMAGE_WIDTH_CELLS,
            auto_resize_images: true,
            block_images: false,
            skill_commands: true,
            content_padding: 1,
            interface_padding: 0,
            output_pad: 1,
            steering_mode: SteeringMode::default(),
            tree_filter_mode: TreeFilter::default(),
            fullscreen_exit_output: ExitOutput::default(),
            fullscreen_scrollbar: Scrollbar::default(),
            clear_on_shrink: false,
            mermaid: Mermaid::default(),
            autocomplete_max_items: DEFAULT_AUTOCOMPLETE_MAX_ITEMS,
            show_hardware_cursor: false,
            terminal_progress: true,
            quiet_startup: QuietStartup::Off,
            collapse_changelog: false,
            warnings: true,
            cache_miss_notices: false,
            double_escape: DoubleEscape::default(),
            follow_up_mode: FollowUpMode::default(),
            default_project_trust: ProjectTrust::default(),
            http_idle_timeout: DEFAULT_HTTP_IDLE_TIMEOUT,
            scoped_models: Vec::new(),
            tool_search_threshold: 15,
            default_tools: None,
            compaction: CompactionSettings::default(),
            image_limits: ImageLimitSettings::default(),
            cache_warming: CacheWarming::default(),
            prompt_cache_lifetimes: BTreeMap::new(),
            anthropic_extra_usage: true,
            transport: DEFAULT_TRANSPORT.to_string(),
            sandbox: None,
            budget: 0.0,
            extensions: Vec::new(),
            codemode_mode: CodemodeMode::default(),
            codemode_inline_budget: DEFAULT_CODEMODE_INLINE_BUDGET,
            external_editor: None,
            copy_on_select: true,
            half_page_scroll: false,
            terminal_hyperlinks: Capability::Auto,
            terminal_images: ImageProtocolSetting::Auto,
            terminal_true_color: Capability::Auto,
        }
    }
}

/// Whether a `default_tools` entry changes the inherited selection rather than naming a tool.
fn is_tool_modifier(entry: &str) -> bool {
    entry.starts_with('+') || entry.starts_with('-')
}

/// Lay one settings layer's `default_tools` over another's: a list naming any tool outright
/// replaces what it inherits, while a list of only `+name` and `-name` entries is applied after it.
pub fn merge_default_tools(
    base: Option<Vec<String>>,
    over: Option<Vec<String>>,
) -> Option<Vec<String>> {
    match (base, over) {
        (base, None) => base,
        (Some(mut base), Some(over)) if over.iter().all(|entry| is_tool_modifier(entry)) => {
            base.extend(over);
            Some(base)
        }
        (_, over) => over,
    }
}

/// The built-in tools a `default_tools` list selects. Plain names replace `defaults`; then each
/// `+name` adds a tool and each `-name` removes one, in list order. An empty list selects none.
pub fn resolve_default_tools(entries: &[String], defaults: &[String]) -> Vec<String> {
    let plain: Vec<String> = entries
        .iter()
        .filter(|entry| !is_tool_modifier(entry))
        .map(|entry| entry.trim().to_string())
        .filter(|entry| !entry.is_empty())
        .collect();
    let mut tools = match plain.is_empty() && !entries.is_empty() {
        true => defaults.to_vec(),
        false => plain,
    };
    for entry in entries.iter().filter(|entry| is_tool_modifier(entry)) {
        let name = entry[1..].trim();
        if name.is_empty() {
            continue;
        }
        let position = tools.iter().position(|tool| tool == name);
        match (entry.starts_with('+'), position) {
            (true, None) => tools.push(name.to_string()),
            (false, Some(position)) => {
                tools.remove(position);
            }
            _ => {}
        }
    }
    tools
}

/// The proxy variables a configured `http_proxy` supplies: `HTTP_PROXY` and `HTTPS_PROXY`, each
/// only where the environment does not already name a proxy for that scheme in either case.
pub fn proxy_variables(
    configured: Option<&str>,
    environment: impl Fn(&str) -> Option<String>,
) -> Vec<(&'static str, String)> {
    let Some(proxy) = configured.map(str::trim).filter(|proxy| !proxy.is_empty()) else {
        return Vec::new();
    };
    let named = |variable: &str| {
        [variable.to_string(), variable.to_lowercase()]
            .iter()
            .any(|name| environment(name).is_some_and(|value| !value.trim().is_empty()))
    };
    ["HTTP_PROXY", "HTTPS_PROXY"]
        .into_iter()
        .filter(|variable| !named(variable))
        .map(|variable| (variable, proxy.to_string()))
        .collect()
}

/// Route every HTTP client built after this through the configured `http_proxy`, leaving a proxy
/// the environment already names alone.
///
/// Call it at startup, before any other thread reads the environment.
pub fn apply_http_proxy(configured: Option<&str>) {
    for (variable, proxy) in proxy_variables(configured, |name| std::env::var(name).ok()) {
        std::env::set_var(variable, proxy);
    }
}

/// The value in force for one setting: an explicit argument beats the environment, which beats the
/// config file.
pub fn layered<T>(argument: Option<T>, environment: Option<T>, configured: Option<T>) -> Option<T> {
    argument.or(environment).or(configured)
}

/// Read a setting out of one environment variable, naming the variable if its value cannot be read.
pub(crate) fn from_env<T: FromStr<Err = String>>(
    variable: &str,
    value: Option<String>,
) -> Result<Option<T>> {
    value
        .map(|value| {
            value.parse().map_err(|message| ConfigError::Environment {
                variable: variable.to_string(),
                message,
            })
        })
        .transpose()
}
