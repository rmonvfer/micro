//! Persisted settings: what micro does when nothing is said on the command line.

use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

pub const FILE_NAME: &str = "config.json";

pub mod assignments;
mod atomic;
mod capabilities;
mod project;
mod settings;
mod trust;
mod types;

pub use capabilities::CapabilityDecision;
pub use capabilities::CapabilityStore;
pub use capabilities::CAPABILITIES_FILE_NAME;

pub use project::ProjectConfig;
pub use project::PROJECT_SETTINGS_FILE;

pub use settings::apply_http_proxy;
pub use settings::layered;
pub use settings::merge_default_tools;
pub use settings::proxy_variables;
pub use settings::resolve_default_tools;
pub use settings::Overrides;
pub use settings::Settings;
pub use settings::DEFAULT_AUTOCOMPLETE_MAX_ITEMS;
pub use settings::DEFAULT_HTTP_IDLE_TIMEOUT;
pub use settings::DEFAULT_IMAGE_WIDTH_CELLS;
pub use settings::DEFAULT_PADDING;
pub use settings::DEFAULT_TRANSPORT;

pub use trust::requires_decision;
pub use trust::ProjectTrust;
pub use trust::TrustDecision;
pub use trust::TrustStore;
pub use trust::PROJECT_DIR;
pub use trust::TRUST_FILE_NAME;

pub use types::parse_thinking;
pub use types::BoolSetting;
pub use types::CacheWarming;
pub use types::Capability;
pub use types::CodemodeConfig;
pub use types::CodemodeMode;
pub use types::CompactionBudget;
pub use types::CompactionBudgetSettings;
pub use types::CompactionBudgets;
pub use types::CompactionSettings;
pub use types::DoubleEscape;
pub use types::ExitOutput;
pub use types::FollowUpMode;
pub use types::ImageLimitSettings;
pub use types::ImageLimitValues;
pub use types::ImageProtocolSetting;
pub use types::Mermaid;
pub use types::QuietStartup;
pub use types::Scrollbar;
pub use types::SteeringMode;
pub use types::Thinking;
pub use types::TreeFilter;
pub use types::TuiMode;
pub use types::DEFAULT_CODEMODE_INLINE_BUDGET;

pub const MODEL_ENV: &str = "MICRO_MODEL";
pub const PROVIDER_ENV: &str = "MICRO_PROVIDER";
pub const THINKING_ENV: &str = "MICRO_THINKING";
pub const THEME_ENV: &str = "MICRO_THEME";
pub const LIVE_MODELS_ENV: &str = "MICRO_LIVE_MODELS";
/// The variable that turns on whatever is being tried out.
pub const EXPERIMENTAL_ENV: &str = "MICRO_EXPERIMENTAL";

/// Whether this run has experimental behavior turned on.
pub fn experimental_enabled() -> bool {
    std::env::var(EXPERIMENTAL_ENV).is_ok_and(|value| value == "1")
}

/// The palette to use when the config names none: the one built from the terminal's own colors.
pub const DEFAULT_THEME: &str = "system";

pub type Result<T, E = ConfigError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{path} is not valid JSON: {message}")]
    Malformed { path: String, message: String },

    #[error("{path}: the file must hold a JSON object")]
    NotAnObject { path: String },

    #[error("{path}: field `{field}` {message}")]
    Field {
        path: String,
        field: String,
        message: String,
    },

    #[error("{variable}: {message}")]
    Environment { variable: String, message: String },

    #[error("{path}: {message}")]
    Io { path: String, message: String },

    #[error("-c {assignment}: {message}")]
    Override { assignment: String, message: String },
}

/// The config file, as it is written on disk.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Config {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Thinking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,

    pub tui_mode: Option<TuiMode>,
    /// Merge live provider listings into the model catalog on startup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_models: Option<bool>,

    /// Summarize the conversation on its own once the context fills up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_compact: Option<bool>,
    /// Check packaged installations for a newer signed release before an interactive session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    /// Hours between automatic update checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_check_interval_hours: Option<u64>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_thinking: Option<bool>,
    /// Draw images in the terminal, where the terminal can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_images: Option<bool>,
    /// The widest an image may be drawn, in cells.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_width_cells: Option<u16>,
    /// Shrink an image that would be wider than the room it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_resize_images: Option<bool>,
    /// Refuse to attach images at all, for a model or a workflow that cannot take them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_images: Option<bool>,
    /// Announce skills to the model, so it can reach for one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_commands: Option<bool>,
    /// Columns of breathing room on each side of the input and lower interface components.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_padding: Option<u16>,
    /// Columns and rows kept clear between the terminal's edges and the interface.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface_padding: Option<u16>,
    /// Columns of ground either side of the transcript's text, zero or one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_pad: Option<u16>,
    pub steering_mode: Option<SteeringMode>,
    pub tree_filter_mode: Option<TreeFilter>,
    pub fullscreen_exit_output: Option<ExitOutput>,
    pub fullscreen_scrollbar: Option<Scrollbar>,
    pub clear_on_shrink: Option<bool>,
    pub mermaid: Option<Mermaid>,
    /// How many completions the command menu offers at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autocomplete_max_items: Option<usize>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_hardware_cursor: Option<bool>,
    /// Report progress to the terminal while a turn runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_progress: Option<bool>,
    /// Open without the introduction, or with only its header.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_startup: Option<QuietStartup>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub collapse_changelog: Option<bool>,
    /// Show warnings at all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnings: Option<bool>,
    /// Say when a request paid to write a cache it could have read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_miss_notices: Option<bool>,
    /// What a second escape does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub double_escape: Option<DoubleEscape>,
    /// What happens to a prompt written while an answer is arriving.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow_up_mode: Option<FollowUpMode>,
    /// What to do about a project nobody has decided about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_project_trust: Option<ProjectTrust>,
    /// How long a request may go without producing anything, in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_idle_timeout: Option<u64>,
    /// The proxy every HTTP client micro builds goes through, as `HTTP_PROXY` and `HTTPS_PROXY`
    /// would name it. Only the user's own settings file can set it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_proxy: Option<String>,
    /// Models this workspace may use, when it should not have the whole catalog.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scoped_models: Option<Vec<String>>,
    /// How many tools beyond the built-in ones are described to the model up front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_search_threshold: Option<usize>,
    /// Which built-in tools a session starts with: plain names replace the defaults, `+name` and
    /// `-name` add to or take from them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_tools: Option<Vec<String>>,
    /// Compaction budgets in tokens, with per-model overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<CompactionSettings>,
    /// How large an image a model is sent, with per-model overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_limits: Option<ImageLimitSettings>,
    /// When to keep a provider's prompt cache from expiring.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_warming: Option<CacheWarming>,
    /// How many seconds a provider keeps a prompt cache, keyed by `provider/model` or provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_lifetimes: Option<BTreeMap<String, u64>>,
    /// Warn that Anthropic subscription auth bills per token in a third-party harness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anthropic_extra_usage: Option<bool>,
    /// How the ChatGPT Codex backend should answer: `sse`, or `auto` to let it decide.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<Value>,
    /// What one session may spend before it stops, in US dollars.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget: Option<f64>,
    /// How the `codemode` tool behaves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codemode: Option<CodemodeConfig>,
    /// Extensions to load beyond the ones found in the project and the home directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Vec<String>>,
    /// This installation's stable UUID, created the first time a sign-in needs one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    /// The command ctrl+g opens the prompt in, ahead of `$VISUAL` and `$EDITOR`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_editor: Option<String>,
    /// Put text on the clipboard as soon as the mouse selects it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_on_select: Option<bool>,
    /// Move the conversation half a page at a time with the page keys.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub half_page_scroll: Option<bool>,
    /// Whether text can be made clickable, in place of what the terminal is detected to support.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_hyperlinks: Option<Capability>,
    /// How images are drawn, in place of what the terminal is detected to speak.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_images: Option<ImageProtocolSetting>,
    /// Whether colors are written as 24-bit, in place of what the terminal is detected to support.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_true_color: Option<Capability>,

    /// Keys written by a version that knew more than this one.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Config {
    /// Read the config from its default path.
    pub fn load() -> Result<Config> {
        Config::load_from(default_path()?)
    }

    /// Read the config from its default path, then apply `key=value` assignments.
    pub fn load_with(overrides: &[String]) -> Result<Config> {
        Config::load_from_with(default_path()?, overrides)
    }

    pub fn load_from(path: impl AsRef<Path>) -> Result<Config> {
        Config::load_from_with(path, &[])
    }

    /// Read the config, then apply the settings named on the command line.
    pub fn load_from_with(path: impl AsRef<Path>, overrides: &[String]) -> Result<Config> {
        let path = path.as_ref();
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(io_error(path, error)),
        };

        let mut value: Value = if contents.trim().is_empty() {
            Value::Object(Map::new())
        } else {
            serde_json::from_str(&contents).map_err(|error| ConfigError::Malformed {
                path: path.display().to_string(),
                message: error.to_string(),
            })?
        };

        let written = assignments::apply_all(&mut value, overrides)?;

        Config::from_value(value, path).map_err(|error| match &error {
            ConfigError::Field { field, message, .. } => written
                .iter()
                .find(|written| &written.key == field)
                .map(|written| ConfigError::Override {
                    assignment: written.assignment.clone(),
                    message: message.clone(),
                })
                .unwrap_or(error),
            _ => error,
        })
    }

    /// Write the config to its default path, creating the directory if needed.
    pub fn save(&self) -> Result<()> {
        self.save_to(default_path()?)
    }

    /// Write the config through a temporary file.
    pub fn save_to(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let mut contents = serde_json::to_string_pretty(self).map_err(|error| ConfigError::Io {
            path: path.display().to_string(),
            message: format!("could not be encoded: {error}"),
        })?;
        contents.push('\n');

        atomic::write_atomic_sync(path, contents.as_bytes()).map_err(|error| io_error(path, error))
    }

    /// This installation's stable id, written to the config at `path` the first time it is asked
    /// for, with `generate` making it.
    pub fn device_id_at(
        path: impl AsRef<Path>,
        generate: impl FnOnce() -> String,
    ) -> Result<String> {
        let path = path.as_ref();
        let mut config = Config::load_from(path)?;
        if let Some(id) = config.device_id.as_ref().filter(|id| !id.trim().is_empty()) {
            return Ok(id.clone());
        }
        let id = generate();
        config.device_id = Some(id.clone());
        config.save_to(path)?;
        Ok(id)
    }

    /// This installation's stable id, kept in the global config.
    pub fn device_id(generate: impl FnOnce() -> String) -> Result<String> {
        Config::device_id_at(default_path()?, generate)
    }

    /// The settings in force, reading overrides from the process environment.
    pub fn resolve_from_env(&self, arguments: &Overrides) -> Result<Settings> {
        self.resolve(arguments, |variable| std::env::var(variable).ok())
    }

    /// The settings in force.
    pub fn resolve(
        &self,
        arguments: &Overrides,
        environment: impl Fn(&str) -> Option<String>,
    ) -> Result<Settings> {
        let defaults = Settings::default();
        let read = |variable: &str| {
            environment(variable)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };

        Ok(Settings {
            tui_mode: self.tui_mode.unwrap_or_default(),
            steering_mode: self.steering_mode.unwrap_or(defaults.steering_mode),
            tree_filter_mode: self.tree_filter_mode.unwrap_or(defaults.tree_filter_mode),
            fullscreen_exit_output: self
                .fullscreen_exit_output
                .unwrap_or(defaults.fullscreen_exit_output),
            fullscreen_scrollbar: self
                .fullscreen_scrollbar
                .unwrap_or(defaults.fullscreen_scrollbar),
            clear_on_shrink: self.clear_on_shrink.unwrap_or(defaults.clear_on_shrink),
            mermaid: self.mermaid.unwrap_or(defaults.mermaid),
            model: layered(arguments.model.clone(), read(MODEL_ENV), self.model.clone()),
            provider: layered(
                arguments.provider.clone(),
                read(PROVIDER_ENV),
                self.provider.clone(),
            ),
            thinking: layered(
                arguments.thinking,
                read(THINKING_ENV)
                    .map(|value| {
                        parse_thinking(&value).map_err(|message| ConfigError::Environment {
                            variable: THINKING_ENV.to_string(),
                            message,
                        })
                    })
                    .transpose()?,
                self.thinking,
            )
            .unwrap_or_default(),
            theme: layered(arguments.theme.clone(), read(THEME_ENV), self.theme.clone())
                .unwrap_or_else(|| DEFAULT_THEME.to_string()),
            live_models: layered(
                arguments.live_models,
                settings::from_env::<BoolSetting>(LIVE_MODELS_ENV, read(LIVE_MODELS_ENV))?
                    .map(bool::from),
                self.live_models,
            )
            .unwrap_or(false),

            auto_compact: self.auto_compact.unwrap_or(defaults.auto_compact),
            auto_update: self.auto_update.unwrap_or(defaults.auto_update),
            update_check_interval_hours: self
                .update_check_interval_hours
                .unwrap_or(defaults.update_check_interval_hours)
                .max(1),
            hide_thinking: self.hide_thinking.unwrap_or(defaults.hide_thinking),
            show_images: self.show_images.unwrap_or(defaults.show_images),
            image_width_cells: self
                .image_width_cells
                .unwrap_or(defaults.image_width_cells)
                .max(1),
            auto_resize_images: self
                .auto_resize_images
                .unwrap_or(defaults.auto_resize_images),
            block_images: self.block_images.unwrap_or(defaults.block_images),
            skill_commands: self.skill_commands.unwrap_or(defaults.skill_commands),
            content_padding: self.content_padding.unwrap_or(defaults.content_padding),
            interface_padding: self.interface_padding.unwrap_or(defaults.interface_padding),
            output_pad: self.output_pad.unwrap_or(defaults.output_pad).min(1),
            autocomplete_max_items: self
                .autocomplete_max_items
                .unwrap_or(defaults.autocomplete_max_items)
                .max(1),
            show_hardware_cursor: self
                .show_hardware_cursor
                .unwrap_or(defaults.show_hardware_cursor),
            terminal_progress: self.terminal_progress.unwrap_or(defaults.terminal_progress),
            quiet_startup: self.quiet_startup.unwrap_or(defaults.quiet_startup),
            collapse_changelog: self
                .collapse_changelog
                .unwrap_or(defaults.collapse_changelog),
            warnings: self.warnings.unwrap_or(defaults.warnings),
            cache_miss_notices: self
                .cache_miss_notices
                .unwrap_or(defaults.cache_miss_notices),
            double_escape: self.double_escape.unwrap_or(defaults.double_escape),
            follow_up_mode: self.follow_up_mode.unwrap_or(defaults.follow_up_mode),
            default_project_trust: self
                .default_project_trust
                .unwrap_or(defaults.default_project_trust),
            http_idle_timeout: self
                .http_idle_timeout
                .unwrap_or(defaults.http_idle_timeout)
                .max(1),
            scoped_models: self.scoped_models.clone().unwrap_or(defaults.scoped_models),
            tool_search_threshold: self
                .tool_search_threshold
                .unwrap_or(defaults.tool_search_threshold),
            default_tools: self.default_tools.clone(),
            compaction: self.compaction.clone().unwrap_or_default(),
            image_limits: self.image_limits.clone().unwrap_or_default(),
            cache_warming: self.cache_warming.unwrap_or_default(),
            prompt_cache_lifetimes: self.prompt_cache_lifetimes.clone().unwrap_or_default(),
            anthropic_extra_usage: self
                .anthropic_extra_usage
                .unwrap_or(defaults.anthropic_extra_usage),
            transport: self.transport.clone().unwrap_or(defaults.transport),

            sandbox: self.sandbox.clone().or(defaults.sandbox),

            budget: self.budget.unwrap_or(defaults.budget).max(0.0),
            extensions: self.extensions.clone().unwrap_or(defaults.extensions),
            codemode_mode: self
                .codemode
                .as_ref()
                .and_then(|codemode| codemode.mode)
                .unwrap_or(defaults.codemode_mode),
            codemode_inline_budget: self
                .codemode
                .as_ref()
                .and_then(|codemode| codemode.inline_budget)
                .unwrap_or(defaults.codemode_inline_budget),
            external_editor: self
                .external_editor
                .clone()
                .filter(|command| !command.trim().is_empty()),
            copy_on_select: self.copy_on_select.unwrap_or(defaults.copy_on_select),
            half_page_scroll: self.half_page_scroll.unwrap_or(defaults.half_page_scroll),
            terminal_hyperlinks: self
                .terminal_hyperlinks
                .unwrap_or(defaults.terminal_hyperlinks),
            terminal_images: self.terminal_images.unwrap_or(defaults.terminal_images),
            terminal_true_color: self
                .terminal_true_color
                .unwrap_or(defaults.terminal_true_color),
        })
    }

    fn from_value(value: Value, path: &Path) -> Result<Config> {
        let Value::Object(mut fields) = value else {
            return Err(ConfigError::NotAnObject {
                path: path.display().to_string(),
            });
        };

        let config = Config {
            tui_mode: take(&mut fields, "tui_mode", path)?,
            steering_mode: take(&mut fields, "steering_mode", path)?,
            tree_filter_mode: take(&mut fields, "tree_filter_mode", path)?,
            fullscreen_exit_output: take(&mut fields, "fullscreen_exit_output", path)?,
            fullscreen_scrollbar: take(&mut fields, "fullscreen_scrollbar", path)?,
            clear_on_shrink: take(&mut fields, "clear_on_shrink", path)?,
            mermaid: take(&mut fields, "mermaid", path)?,
            model: take(&mut fields, "model", path)?,
            provider: take(&mut fields, "provider", path)?,
            thinking: take(&mut fields, "thinking", path)?,
            theme: take(&mut fields, "theme", path)?,
            live_models: take(&mut fields, "live_models", path)?,
            auto_compact: take(&mut fields, "auto_compact", path)?,
            auto_update: take(&mut fields, "auto_update", path)?,
            update_check_interval_hours: take(&mut fields, "update_check_interval_hours", path)?,
            hide_thinking: take(&mut fields, "hide_thinking", path)?,
            show_images: take(&mut fields, "show_images", path)?,
            image_width_cells: take(&mut fields, "image_width_cells", path)?,
            auto_resize_images: take(&mut fields, "auto_resize_images", path)?,
            block_images: take(&mut fields, "block_images", path)?,
            skill_commands: take(&mut fields, "skill_commands", path)?,
            content_padding: take(&mut fields, "content_padding", path)?,
            interface_padding: take(&mut fields, "interface_padding", path)?,
            output_pad: take(&mut fields, "output_pad", path)?,
            autocomplete_max_items: take(&mut fields, "autocomplete_max_items", path)?,
            show_hardware_cursor: take(&mut fields, "show_hardware_cursor", path)?,
            terminal_progress: take(&mut fields, "terminal_progress", path)?,
            quiet_startup: take(&mut fields, "quiet_startup", path)?,
            collapse_changelog: take(&mut fields, "collapse_changelog", path)?,
            warnings: take(&mut fields, "warnings", path)?,
            cache_miss_notices: take(&mut fields, "cache_miss_notices", path)?,
            double_escape: take(&mut fields, "double_escape", path)?,
            follow_up_mode: take(&mut fields, "follow_up_mode", path)?,
            default_project_trust: take(&mut fields, "default_project_trust", path)?,
            http_idle_timeout: take(&mut fields, "http_idle_timeout", path)?,
            http_proxy: take(&mut fields, "http_proxy", path)?,
            scoped_models: take(&mut fields, "scoped_models", path)?,
            tool_search_threshold: take(&mut fields, "tool_search_threshold", path)?,
            default_tools: take(&mut fields, "default_tools", path)?,
            compaction: take(&mut fields, "compaction", path)?,
            image_limits: take(&mut fields, "image_limits", path)?,
            cache_warming: take(&mut fields, "cache_warming", path)?,
            prompt_cache_lifetimes: take(&mut fields, "prompt_cache_lifetimes", path)?,
            anthropic_extra_usage: take(&mut fields, "anthropic_extra_usage", path)?,
            transport: take(&mut fields, "transport", path)?,
            sandbox: take(&mut fields, "sandbox", path)?,
            budget: take(&mut fields, "budget", path)?,
            codemode: take(&mut fields, "codemode", path)?,
            extensions: take(&mut fields, "extensions", path)?,
            device_id: take(&mut fields, "device_id", path)?,
            external_editor: take(&mut fields, "external_editor", path)?,
            copy_on_select: take(&mut fields, "copy_on_select", path)?,
            half_page_scroll: take(&mut fields, "half_page_scroll", path)?,
            terminal_hyperlinks: take(&mut fields, "terminal_hyperlinks", path)?,
            terminal_images: take(&mut fields, "terminal_images", path)?,
            terminal_true_color: take(&mut fields, "terminal_true_color", path)?,
            extra: fields,
        };
        Ok(config)
    }
}

/// The directory micro keeps everything the user has settled in.
pub fn config_dir() -> Result<PathBuf> {
    micro_dirs::config_dir().ok_or_else(|| ConfigError::Io {
        path: "micro's configuration directory".into(),
        message: format!("no home directory; set {}", micro_dirs::MICRO_DIR_ENV),
    })
}

/// The settings file, under whichever directory holds the configuration.
pub fn default_path() -> Result<PathBuf> {
    Ok(config_dir()?.join(FILE_NAME))
}

/// Read one field, naming it if it does not fit.
fn take<T: serde::de::DeserializeOwned>(
    fields: &mut Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<Option<T>> {
    let Some(value) = fields.remove(key) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|error| ConfigError::Field {
            path: path.display().to_string(),
            field: key.to_string(),
            message: error.to_string(),
        })
}

fn io_error(path: &Path, error: std::io::Error) -> ConfigError {
    ConfigError::Io {
        path: path.display().to_string(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests;
