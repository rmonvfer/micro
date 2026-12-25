//! Configuration value types and enums.

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// How much of the terminal the interface takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TuiMode {
    /// A region at the cursor, as tall as the interface needs, leaving the conversation in the
    /// terminal's own scrollback.
    Regular,
    /// The whole screen, which scrolls internally and leaves the scrollback untouched.
    #[default]
    Fullscreen,
}

pub use micro_types::CompactionBudget;
pub use micro_types::CompactionBudgets;
pub use micro_types::ThinkingLevel as Thinking;

/// Parse a thinking level from a CLI argument or environment variable (case-insensitive,
/// accepting `"none"` for `Off` and legacy `"x_high"` for `XHigh`).
pub fn parse_thinking(value: &str) -> std::result::Result<Thinking, String> {
    match value.to_ascii_lowercase().as_str() {
        "off" | "none" => Ok(Thinking::Off),
        "minimal" => Ok(Thinking::Minimal),
        "low" => Ok(Thinking::Low),
        "medium" => Ok(Thinking::Medium),
        "high" => Ok(Thinking::High),
        "xhigh" | "x_high" => Ok(Thinking::XHigh),
        "max" => Ok(Thinking::Max),
        "ultra" => Ok(Thinking::Ultra),
        other => Err(format!(
            "unknown thinking level `{other}` - expected off, minimal, low, medium, high, xhigh, max, or ultra"
        )),
    }
}

/// What a second escape does when the prompt is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DoubleEscape {
    /// Show the conversation's branches, to go back to one.
    #[default]
    Tree,
    /// Branch from an earlier message.
    Fork,
    /// Nothing at all.
    None,
}

/// What happens to a prompt written while an answer is arriving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowUpMode {
    /// Hold it until the turn finishes, then send it.
    #[default]
    Queue,
    /// Send it as soon as it is written, interrupting what is running.
    Interrupt,
}

/// How many queued messages go at once when a turn ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SteeringMode {
    /// The oldest one, leaving the rest for the turns after it.
    #[default]
    OneAtATime,
    /// Every one of them, as a single message.
    All,
}

/// What the conversation tree shows before anything is asked of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TreeFilter {
    #[default]
    Default,
    /// The same, without what the tools did.
    NoTools,
    /// Only what the user wrote.
    UserOnly,
    /// Only what has been given a name.
    LabeledOnly,
    /// Everything there is.
    All,
}

/// What is left on the terminal after a full-screen session ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExitOutput {
    #[default]
    Transcript,

    ResumeHint,
}

/// When the conversation shows how far through it you are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scrollbar {
    /// Only when there is more than fits.
    #[default]
    Auto,
    /// Whether or not there is.
    Always,
    /// Never.
    Hidden,
}

/// Whether a diagram written in a code block is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mermaid {
    /// Left as the code it was written as.
    Off,
    /// Drawn once the answer holding it is complete.
    Final,
    /// Drawn as it arrives.
    #[default]
    Streaming,
}

/// How the `codemode` tool presents the other tools while it is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodemodeMode {
    /// Declared tools stay declared, and their descriptions say how scripts call them.
    #[default]
    On,
    /// Declared tools are left out of requests and listed in the `codemode` description instead.
    Only,
}

/// The `codemode` settings, as written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodemodeConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<CodemodeMode>,
    /// Estimated tokens the tool declarations in the `codemode` description may use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_budget: Option<usize>,
}

/// The token budget for tool declarations in the `codemode` description when nothing says.
pub const DEFAULT_CODEMODE_INLINE_BUDGET: usize = 3000;

/// How much of the introduction a session opens with, written `false`, `true`, or `"header"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "Value", into = "Value")]
pub enum QuietStartup {
    /// The header with the version and key hints, and everything that was loaded.
    #[default]
    Off,
    /// The header alone, without the listing of what was loaded.
    Header,
    /// Nothing at all.
    On,
}

impl QuietStartup {
    /// Whether the header with the version and key hints is shown.
    pub fn shows_header(self) -> bool {
        !matches!(self, QuietStartup::On)
    }

    /// Whether what was loaded, and what went wrong loading it, is reported on startup.
    pub fn lists_resources(self) -> bool {
        matches!(self, QuietStartup::Off)
    }
}

impl fmt::Display for QuietStartup {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            QuietStartup::Off => "off",
            QuietStartup::Header => "header",
            QuietStartup::On => "on",
        })
    }
}

impl FromStr for QuietStartup {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "header" => Ok(QuietStartup::Header),
            other => match other.parse::<BoolSetting>() {
                Ok(BoolSetting(true)) => Ok(QuietStartup::On),
                Ok(BoolSetting(false)) => Ok(QuietStartup::Off),
                Err(_) => Err(format!("`{value}` is not on, off, or header")),
            },
        }
    }
}

impl TryFrom<Value> for QuietStartup {
    type Error = String;

    fn try_from(value: Value) -> std::result::Result<Self, Self::Error> {
        match value {
            Value::Bool(true) => Ok(QuietStartup::On),
            Value::Bool(false) => Ok(QuietStartup::Off),
            Value::String(word) if word.eq_ignore_ascii_case("header") => Ok(QuietStartup::Header),
            other => Err(format!(
                "expected true, false, or \"header\", found {other}"
            )),
        }
    }
}

impl From<QuietStartup> for Value {
    fn from(quiet: QuietStartup) -> Self {
        match quiet {
            QuietStartup::Off => Value::Bool(false),
            QuietStartup::Header => Value::from("header"),
            QuietStartup::On => Value::Bool(true),
        }
    }
}

/// Whether a terminal capability is taken from detection or forced, written `true`, `false`, or
/// `"auto"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "Value", into = "Value")]
pub enum Capability {
    /// Whatever the terminal is detected to support.
    #[default]
    Auto,
    /// Supported, whatever detection says.
    On,
    /// Unsupported, whatever detection says.
    Off,
}

impl Capability {
    /// The capability in force, given what detection found.
    pub fn applied_to(self, detected: bool) -> bool {
        match self {
            Capability::Auto => detected,
            Capability::On => true,
            Capability::Off => false,
        }
    }
}

impl TryFrom<Value> for Capability {
    type Error = String;

    fn try_from(value: Value) -> std::result::Result<Self, Self::Error> {
        match value {
            Value::Bool(true) => Ok(Capability::On),
            Value::Bool(false) => Ok(Capability::Off),
            Value::String(word) if word.eq_ignore_ascii_case("auto") => Ok(Capability::Auto),
            other => Err(format!("expected true, false, or \"auto\", found {other}")),
        }
    }
}

impl From<Capability> for Value {
    fn from(capability: Capability) -> Self {
        match capability {
            Capability::Auto => Value::from("auto"),
            Capability::On => Value::Bool(true),
            Capability::Off => Value::Bool(false),
        }
    }
}

/// How the terminal draws images, written `"kitty"`, `"iterm2"`, `false`, or `"auto"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(try_from = "Value", into = "Value")]
pub enum ImageProtocolSetting {
    /// Whatever the terminal is detected to speak.
    #[default]
    Auto,
    /// Kitty's graphics protocol.
    Kitty,
    /// iTerm2's inline image escape.
    ITerm2,
    /// No images at all.
    Off,
}

impl TryFrom<Value> for ImageProtocolSetting {
    type Error = String;

    fn try_from(value: Value) -> std::result::Result<Self, Self::Error> {
        let word = match &value {
            Value::Bool(false) => return Ok(ImageProtocolSetting::Off),
            Value::String(word) => word.to_ascii_lowercase(),
            _ => String::new(),
        };
        match word.as_str() {
            "auto" => Ok(ImageProtocolSetting::Auto),
            "kitty" => Ok(ImageProtocolSetting::Kitty),
            "iterm2" => Ok(ImageProtocolSetting::ITerm2),
            "none" | "off" => Ok(ImageProtocolSetting::Off),
            _ => Err(format!(
                "expected \"kitty\", \"iterm2\", false, or \"auto\", found {value}"
            )),
        }
    }
}

impl From<ImageProtocolSetting> for Value {
    fn from(setting: ImageProtocolSetting) -> Self {
        match setting {
            ImageProtocolSetting::Auto => Value::from("auto"),
            ImageProtocolSetting::Kitty => Value::from("kitty"),
            ImageProtocolSetting::ITerm2 => Value::from("iterm2"),
            ImageProtocolSetting::Off => Value::Bool(false),
        }
    }
}

/// When micro keeps a provider's prompt cache from expiring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CacheWarming {
    /// Never.
    Off,
    /// While a run is going, such as during a long tool call.
    #[default]
    Streaming,
    /// While a run is going and between runs.
    Idle,
}

/// Compaction budgets in tokens. Each one a model override leaves out falls back to the ordinary
/// value, and an ordinary value left out falls back to the share of the context window micro uses
/// by default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactionSettings {
    /// Tokens kept free below the context window; compaction fires past the window less this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reserve_tokens: Option<u64>,
    /// Tokens of recent conversation kept verbatim.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_recent_tokens: Option<u64>,
    /// Budgets for particular models, keyed by exact `provider/model`.
    #[serde(alias = "models", skip_serializing_if = "BTreeMap::is_empty")]
    pub model_overrides: BTreeMap<String, CompactionBudgetSettings>,
}

impl CompactionSettings {
    /// Convert configured token budgets into the shared [`CompactionBudgets`] representation.
    pub fn to_budgets(&self) -> CompactionBudgets {
        CompactionBudgets::from(self)
    }
}

/// One model's compaction budgets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactionBudgetSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reserve_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_recent_tokens: Option<u64>,
}

impl From<CompactionBudgetSettings> for CompactionBudget {
    fn from(settings: CompactionBudgetSettings) -> Self {
        CompactionBudget {
            reserve_tokens: settings
                .reserve_tokens
                .map(|value| usize::try_from(value).unwrap_or(usize::MAX)),
            keep_recent_tokens: settings
                .keep_recent_tokens
                .map(|value| usize::try_from(value).unwrap_or(usize::MAX)),
        }
    }
}

impl From<CompactionBudget> for CompactionBudgetSettings {
    fn from(budget: CompactionBudget) -> Self {
        CompactionBudgetSettings {
            reserve_tokens: budget.reserve_tokens.map(|value| value as u64),
            keep_recent_tokens: budget.keep_recent_tokens.map(|value| value as u64),
        }
    }
}

impl From<&CompactionSettings> for CompactionBudgets {
    fn from(settings: &CompactionSettings) -> Self {
        let ordinary = CompactionBudget::from(CompactionBudgetSettings {
            reserve_tokens: settings.reserve_tokens,
            keep_recent_tokens: settings.keep_recent_tokens,
        });
        CompactionBudgets {
            ordinary,
            models: settings
                .model_overrides
                .iter()
                .map(|(model, own)| (model.clone(), CompactionBudget::from(*own).or(ordinary)))
                .collect(),
        }
    }
}

impl From<CompactionBudgets> for CompactionSettings {
    fn from(budgets: CompactionBudgets) -> Self {
        CompactionSettings {
            reserve_tokens: budgets.ordinary.reserve_tokens.map(|value| value as u64),
            keep_recent_tokens: budgets
                .ordinary
                .keep_recent_tokens
                .map(|value| value as u64),
            model_overrides: budgets
                .models
                .into_iter()
                .map(|(model, budget)| (model, CompactionBudgetSettings::from(budget)))
                .collect(),
        }
    }
}

/// How large an image a model is sent. Each limit a model override leaves out falls back to the
/// ordinary value, and an ordinary value left out to micro's default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageLimitSettings {
    #[serde(flatten)]
    pub limits: ImageLimitValues,
    /// Limits for particular models, keyed by exact `provider/model`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub model_overrides: BTreeMap<String, ImageLimitValues>,
}

/// One set of image limits, each absent unless written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageLimitValues {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,
    /// The longest an image's base64 encoding may be.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jpeg_quality: Option<u8>,
}

impl ImageLimitValues {
    /// Each limit this sets, and `fallback`'s where it sets none.
    pub fn or(self, fallback: ImageLimitValues) -> ImageLimitValues {
        ImageLimitValues {
            max_width: self.max_width.or(fallback.max_width),
            max_height: self.max_height.or(fallback.max_height),
            max_bytes: self.max_bytes.or(fallback.max_bytes),
            jpeg_quality: self.jpeg_quality.or(fallback.jpeg_quality),
        }
    }
}

/// A boolean as a person writes one in a shell.
impl FromStr for BoolSetting {
    type Err = String;

    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(BoolSetting(true)),
            "0" | "false" | "no" | "off" => Ok(BoolSetting(false)),
            other => Err(format!("`{other}` is not a yes or no value")),
        }
    }
}

/// Wrapper that gives `bool` the spellings a shell variable uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoolSetting(pub bool);

impl From<BoolSetting> for bool {
    fn from(value: BoolSetting) -> Self {
        value.0
    }
}
