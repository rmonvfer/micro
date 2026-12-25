//! Slash commands: what a user can type, and what each one asks the caller to do.

mod auth;
mod bill;
mod bug;
pub mod host;
mod model;
mod outcome;
mod parse;
mod request;
mod session;
pub mod settings;
pub mod ui;
mod why_miss;

pub use settings::SettingSpec;
pub use settings::SETTINGS;

pub use bill::bill;
pub use bill::bill_with_activity;
pub use bill::Bill;
pub use bill::BillActivity;
pub use bill::BillLine;
pub use bill::CompactionBill;
pub use bill::DetailedBill;
pub use bill::ModelCallBill;
pub use bill::Side;
pub use bill::ToolCostBill;
pub use bill::TurnBill;
pub use bill::UnknownAttempt;
pub use bug::ISSUES_URL;
pub use host::Applied;
pub use host::BashRun;
pub use host::Commands;
pub use host::ConversationState;
pub use host::Listings;
pub use host::MenuItem;
pub use outcome::BugReportAction;
pub use outcome::CommandOutcome;
pub use outcome::ForkPoint;
pub use outcome::InspectionItem;
pub use outcome::MessageKind;
pub use outcome::Picker;
pub use outcome::PickerItem;
pub use outcome::PickerLayout;
pub use outcome::RemoteAction;
pub use outcome::SessionChoices;
pub use outcome::ThemeChoice;
pub use parse::parse;
pub use parse::suggest;
pub use parse::Input;
pub use ui::host_ask_channel;
pub use ui::terminal_input_channel;
pub use ui::ui_channel;
pub use ui::HostAsk;
pub use ui::HostAsker;
pub use ui::HostAsks;
pub use ui::QuestionOption;
pub use ui::QuestionSpec;
pub use ui::TerminalInputAsk;
pub use ui::TerminalInputAsker;
pub use ui::TerminalInputAsks;
pub use ui::UiAsker;
pub use ui::UiRequest;
pub use ui::UiRequests;
pub use why_miss::why_miss;

use micro_auth::AuthStore;
use micro_models::Catalog;
use micro_models::ModelDef;
use micro_session::SessionStore;
use micro_types::ThinkingLevel;
use std::path::Path;

/// One command: its name, whether it takes an argument, and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Command {
    /// Without the leading slash.
    pub name: &'static str,
    /// The argument as a user would see it written, or `None` when it takes none.
    pub argument: Option<&'static str>,
    pub description: &'static str,
}

impl Command {
    /// The form to show in help and completion: `/fork [index]`.
    pub fn usage(&self) -> String {
        match self.argument {
            Some(argument) => format!("/{} {argument}", self.name),
            None => format!("/{}", self.name),
        }
    }
}

static COMMANDS: &[Command] = &[
    Command {
        name: "help",
        argument: None,
        description: "list every command",
    },
    Command {
        name: "model",
        argument: Some("[query]"),
        description: "switch model, or choose one from the catalog",
    },
    Command {
        name: "provider",
        argument: Some("[name]"),
        description: "switch provider, or choose one",
    },
    Command {
        name: "login",
        argument: Some("[provider]"),
        description: "sign in to a provider",
    },
    Command {
        name: "logout",
        argument: Some("[provider]"),
        description: "forget a provider's stored credential",
    },
    Command {
        name: "auth",
        argument: None,
        description: "show which providers are signed in",
    },
    Command {
        name: "sessions",
        argument: None,
        description: "choose a recorded session to continue",
    },
    Command {
        name: "session",
        argument: None,
        description: "Show session info and stats",
    },
    Command {
        name: "clone",
        argument: None,
        description: "Duplicate the current session at the current position",
    },
    Command {
        name: "resume",
        argument: Some("[id]"),
        description: "reopen an earlier session",
    },
    Command {
        name: "fork",
        argument: Some("[entry]"),
        description: "branch into a new session from an earlier prompt",
    },
    Command {
        name: "thinking",
        argument: Some("[off|low|medium|high]"),
        description: "how hard the model reasons before answering",
    },
    Command {
        name: "theme",
        argument: Some("[dark|light]"),
        description: "switch the colour scheme",
    },
    Command {
        name: "tree",
        argument: Some("[id]"),
        description: "show the conversation's branches, or continue from one",
    },
    Command {
        name: "name",
        argument: Some("[title]"),
        description: "name this session",
    },
    Command {
        name: "skills",
        argument: None,
        description: "list the skills that were found",
    },
    Command {
        name: "import",
        argument: Some("<path>"),
        description: "Import and resume a session from a JSONL file",
    },
    Command {
        name: "share",
        argument: None,
        description: "Share session as a secret GitHub gist",
    },
    Command {
        name: "bug",
        argument: Some("[description]"),
        description: "write a bug report to attach to an issue",
    },
    Command {
        name: "remote",
        argument: Some("[pair]"),
        description: "Put this session on your phone",
    },
    Command {
        name: "changelog",
        argument: None,
        description: "Show changelog entries",
    },
    Command {
        name: "reload",
        argument: None,
        description: "Reload skills and context files",
    },
    Command {
        name: "trust",
        argument: Some("[on|off]"),
        description: "Save project trust decision for future sessions",
    },
    Command {
        name: "mcp",
        argument: Some("[server|login|logout|reconnect]"),
        description: "show MCP servers, sign in to them, or reconnect them",
    },
    Command {
        name: "sandbox",
        argument: Some("[session|user|project]"),
        description: "inspect and configure command access",
    },
    Command {
        name: "set",
        argument: Some("<setting> [value]"),
        description: "Change a setting, or show what it is",
    },
    Command {
        name: "settings",
        argument: None,
        description: "show where every setting is read from",
    },
    Command {
        name: "hotkeys",
        argument: None,
        description: "list every key and what it does",
    },
    Command {
        name: "copy",
        argument: None,
        description: "put the last answer on the clipboard",
    },
    Command {
        name: "export",
        argument: Some("[path]"),
        description: "write the conversation to a file",
    },
    Command {
        name: "new",
        argument: None,
        description: "start a fresh conversation",
    },
    Command {
        name: "debug",
        argument: None,
        description: "show what micro knows about this session",
    },
    Command {
        name: "bill",
        argument: Some("[turn]"),
        description: "itemize what this session has cost, turn by turn",
    },
    Command {
        name: "why-miss",
        argument: Some("[turn]"),
        description: "say why a turn did not reuse the cached prompt",
    },
    Command {
        name: "request",
        argument: Some("<turn> [--raw]"),
        description: "inspect the recorded provider request",
    },
    Command {
        name: "compact",
        argument: Some("[instructions]"),
        description: "summarize the conversation to reclaim context",
    },
    Command {
        name: "clear",
        argument: None,
        description: "start a fresh conversation",
    },
    Command {
        name: "cwd",
        argument: None,
        description: "show the workspace root",
    },
    Command {
        name: "quit",
        argument: None,
        description: "leave micro",
    },
];

/// Every command, in the order help and completion should show them.
pub fn commands() -> &'static [Command] {
    COMMANDS
}

pub fn find(name: &str) -> Option<&'static Command> {
    let name = name.trim().trim_start_matches('/');
    COMMANDS
        .iter()
        .find(|command| command.name.eq_ignore_ascii_case(name))
}

/// Commands whose name starts with `prefix`, for the menu shown while a user types.
pub fn complete(prefix: &str) -> Vec<&'static Command> {
    let prefix = prefix.trim_start().trim_start_matches('/');

    if prefix.contains(char::is_whitespace) {
        return Vec::new();
    }
    let prefix = prefix.to_ascii_lowercase();
    COMMANDS
        .iter()
        .filter(|command| command.name.starts_with(&prefix))
        .collect()
}

/// What a command needs to know about the state it runs in.
pub struct CommandContext<'a> {
    pub catalog: &'a Catalog,
    pub auth: &'a AuthStore,
    pub sessions: &'a SessionStore,
    /// The workspace root the agent is working in.
    pub workspace: &'a Path,
    /// The provider in use, as a canonical id.
    pub provider: &'a str,
    /// The model in use, when one has been chosen.
    pub model: Option<&'a ModelDef>,
    /// The session being written to, when the conversation is being recorded.
    pub session_id: Option<&'a str>,
    /// How many messages the conversation holds.
    pub message_count: usize,
    /// What the conversation has cost in tokens so far.
    pub usage: micro_types::Usage,

    pub collapse_changelog: bool,
    /// The models a workspace put on its shortlist, as the patterns it named them by.
    pub scoped_models: &'a [String],
    /// What the conversation tree shows before anything is asked of it.
    pub tree_filter: micro_config::TreeFilter,
    /// What the prompt-cache warmer is doing, when one is running.
    pub cache_warming: Option<CacheWarmingReport>,
}

/// What `/session` says about keeping the prompt cache warm.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheWarmingReport {
    /// `off`, `streaming`, or `idle`.
    pub mode: String,
    /// The warmer's state on one line.
    pub status: String,
    /// What losing the cache entry would cost, and what refreshing it costs, when known.
    pub costs: Option<(f64, f64)>,
}

/// Run a submitted line.
pub async fn dispatch(line: &str, context: &CommandContext<'_>) -> Option<CommandOutcome> {
    match parse(line) {
        Input::Prompt(_) => None,
        Input::Command { command, argument } => Some(run(command, argument, context).await),
        Input::Unknown { name, suggestion } => Some(CommandOutcome::error(match suggestion {
            Some(nearest) => format!("unknown command /{name} - did you mean /{nearest}?"),
            None => format!("unknown command /{name} - /help lists them all"),
        })),
    }
}

/// Run a command that has already been parsed.
pub async fn run(
    command: &Command,
    argument: Option<&str>,
    context: &CommandContext<'_>,
) -> CommandOutcome {
    if command.argument.is_none() && argument.is_some() {
        return CommandOutcome::error(format!("/{} takes no argument", command.name));
    }

    match command.name {
        "help" => CommandOutcome::info(help_text()),
        "model" => model::model(argument, context),
        "provider" => model::provider(argument, context),
        "login" => auth::login(argument, context).await,
        "logout" => auth::logout(argument, context),
        "auth" => auth::status(context),
        "sessions" => session::sessions(context).await,
        "session" => session::info(context).await,
        "clone" => session::clone(context).await,
        "resume" => session::resume(argument, context).await,
        "fork" => session::fork(argument, context).await,
        "tree" => session::tree(argument, context).await,
        "name" => session::name(argument, context).await,
        "skills" => skills(context).await,
        "settings" => settings_menu(context),
        "mcp" => CommandOutcome::Mcp {
            argument: argument.unwrap_or_default().trim().to_string(),
        },
        "sandbox" => CommandOutcome::Sandbox {
            argument: argument.map(str::to_string),
        },
        "set" => set(argument),
        "trust" => trust(argument),
        "reload" => CommandOutcome::Reload,
        "share" => CommandOutcome::Share,
        "bug" => bug::command(argument),

        "remote" => CommandOutcome::RemoteControl {
            action: match argument.map(str::trim).unwrap_or_default() {
                "pair" | "pair qr" | "qr" => RemoteAction::Pair,
                _ => RemoteAction::Publish,
            },
        },
        "changelog" => CommandOutcome::info(changelog(context.collapse_changelog)),
        "import" => match argument.map(str::trim).filter(|path| !path.is_empty()) {
            Some(path) => CommandOutcome::Import {
                path: path.to_string(),
            },
            None => CommandOutcome::error("Usage: /import <path.jsonl>"),
        },
        "hotkeys" => CommandOutcome::info(hotkeys_text()),
        "copy" => CommandOutcome::CopyLastAnswer,
        "export" => CommandOutcome::Export {
            path: argument.map(str::to_string),
        },

        "new" => CommandOutcome::Clear,
        "debug" => debug(context),
        "bill" => bill::command(argument, context).await,
        "why-miss" => why_miss::command(argument, context).await,
        "request" => request::command(argument, context).await,
        "thinking" => thinking(argument, context.model),
        "theme" => theme(argument),
        "compact" => compact(context, argument),
        "clear" => CommandOutcome::Clear,
        "cwd" => CommandOutcome::info(context.workspace.display().to_string()),
        "quit" => CommandOutcome::Quit,
        other => CommandOutcome::error(format!("/{other} is not wired up")),
    }
}

/// What has changed in micro, shipped with the binary so `/changelog` works offline.
const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");

/// The changelog, whole or folded to its newest entry.
fn changelog(collapse: bool) -> String {
    let text = CHANGELOG.trim();
    if !collapse {
        return text.to_string();
    }

    let mut out = String::new();
    let mut entries = 0;
    for line in text.lines() {
        if line.starts_with("## ") {
            entries += 1;
            if entries > 1 {
                break;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// `/trust` vouches for the project, so a later run may edit inside it without asking about every
/// file.
fn trust(argument: Option<&str>) -> CommandOutcome {
    match argument
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("") | Some("on") | Some("yes") => CommandOutcome::Trust { trusted: true },
        Some("off") | Some("no") => CommandOutcome::Trust { trusted: false },
        Some(other) => CommandOutcome::error(format!(
            "unknown trust setting `{other}`: expected on or off"
        )),
    }
}

/// The flag that makes a choice the default for later sessions as well as this one.
const DEFAULT_FLAG: &str = "--default";

/// Split `--default` off the front of an argument: whether it was there, and what is left.
pub(crate) fn as_default(argument: Option<&str>) -> (bool, Option<&str>) {
    let Some(argument) = argument.map(str::trim) else {
        return (false, None);
    };
    match argument.strip_prefix(DEFAULT_FLAG) {
        Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => {
            let rest = rest.trim();
            (true, (!rest.is_empty()).then_some(rest))
        }
        _ => (false, Some(argument)),
    }
}

/// `/thinking` with no argument offers the levels the model in use can be asked for; with one,
/// sets it for this session, and with `--default` before it, for later sessions too.
fn thinking(argument: Option<&str>, model: Option<&ModelDef>) -> CommandOutcome {
    let offered = model
        .map(ModelDef::thinking_levels)
        .unwrap_or_else(ThinkingLevel::without_model);
    let (save, argument) = as_default(argument);
    let Some(argument) = argument else {
        return CommandOutcome::Choose(Picker::new(
            "Reasoning effort",
            LEVELS
                .iter()
                .filter(|(name, _)| level_named(name).is_some_and(|level| offered.contains(&level)))
                .map(|(name, effort)| {
                    PickerItem::new(*name, *effort, format!("/thinking {name}"))
                        .saving(format!("/thinking {DEFAULT_FLAG} {name}"))
                })
                .collect(),
        ));
    };

    match level_named(argument).filter(|level| offered.contains(level)) {
        Some(level) => CommandOutcome::SetThinking { level, save },
        None => CommandOutcome::error(format!(
            "unknown thinking level `{argument}`: available levels are {}",
            offered
                .iter()
                .map(ThinkingLevel::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The levels a user can ask for, with what each one is worth saying about it.
const LEVELS: &[(&str, &str)] = &[
    ("off", "answer directly"),
    ("minimal", "the least reasoning available"),
    ("low", "a little reasoning first"),
    ("medium", "a moderate amount"),
    ("high", "a lot of reasoning"),
    ("xhigh", "extra reasoning"),
    ("max", "maximum reasoning"),
    ("ultra", "ultra reasoning"),
];

fn level_named(name: &str) -> Option<ThinkingLevel> {
    match name.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => Some(ThinkingLevel::Off),
        "minimal" => Some(ThinkingLevel::Minimal),
        "low" => Some(ThinkingLevel::Low),
        "medium" | "med" => Some(ThinkingLevel::Medium),
        "high" => Some(ThinkingLevel::High),
        "xhigh" => Some(ThinkingLevel::XHigh),
        "max" => Some(ThinkingLevel::Max),
        "ultra" => Some(ThinkingLevel::Ultra),
        _ => None,
    }
}

/// `/theme` with no argument offers the palettes; with one, switches to it.
fn theme(argument: Option<&str>) -> CommandOutcome {
    let Some(argument) = argument else {
        return CommandOutcome::Choose(
            Picker::new(
                "Theme",
                vec![
                    PickerItem::new("dark", "dark palette", "/theme dark"),
                    PickerItem::new("light", "light palette", "/theme light"),
                    PickerItem::new("system", "the terminal's own colors", "/theme system"),
                    PickerItem::new("auto", "light or dark, as the terminal is", "/theme auto"),
                ],
            )
            .columns(12, 32),
        );
    };

    match argument.trim().to_ascii_lowercase().as_str() {
        "dark" => CommandOutcome::SetTheme {
            theme: ThemeChoice::Dark,
        },
        "light" => CommandOutcome::SetTheme {
            theme: ThemeChoice::Light,
        },
        "auto" => CommandOutcome::SetTheme {
            theme: ThemeChoice::Auto,
        },
        "system" => CommandOutcome::SetTheme {
            theme: ThemeChoice::System,
        },
        _ => CommandOutcome::SetTheme {
            theme: ThemeChoice::Named(argument.trim().to_string()),
        },
    }
}

/// What skills were found, and anything that stopped one loading.
async fn skills(context: &CommandContext<'_>) -> CommandOutcome {
    let home = micro_dirs::config_dir().unwrap_or_default();

    let trusted = !micro_config::requires_decision(context.workspace)
        || micro_config::TrustStore::load()
            .await
            .unwrap_or_default()
            .is_trusted(context.workspace);
    let found = micro_skills::discover(
        context.workspace,
        &home,
        micro_skills::user_agents_dir(),
        trusted,
    )
    .await;

    if found.skills.is_empty() && found.diagnostics.is_empty() {
        return CommandOutcome::info(format!(
            "No skills. Put a SKILL.md in .micro/skills/, {}, or ~/.agents/skills/.",
            home.join("skills").display()
        ));
    }

    let mut out = String::new();
    for skill in &found.skills {
        out.push_str(&format!(
            "{:<24} {}  ({})\n",
            skill.name, skill.description, skill.source
        ));
    }
    for problem in &found.diagnostics {
        out.push_str(&format!(
            "\n{} was not loaded: {}",
            problem.path.display(),
            problem.message
        ));
    }
    CommandOutcome::info(out.trim_end().to_string())
}

/// Where every setting comes from, so a surprising one can be traced to its file.
fn settings_menu(context: &CommandContext<'_>) -> CommandOutcome {
    let file = micro_config::default_path().unwrap_or_default();
    let saved = micro_config::Config::load_from(&file).unwrap_or_default();
    let now = saved
        .resolve(&micro_config::Overrides::default(), |_| None)
        .unwrap_or_default();

    let mut items = vec![
        PickerItem::new("Thinking level", thinking_label(context), "/thinking"),
        PickerItem::new("Theme", now.theme.clone(), "/theme"),
        PickerItem::new(
            "Model",
            match context.model {
                Some(model) => model.qualified_id(),
                None => "none".to_string(),
            },
            "/model",
        ),
    ];
    items.extend(settings::menu_items(&now));
    items.push(PickerItem::new(
        "Where everything is kept",
        kept_in(),
        "/debug",
    ));
    CommandOutcome::Choose(Picker::new("Settings", items))
}

/// The directories micro reads and writes, named as one where they are one.
fn kept_in() -> String {
    let config = micro_dirs::config_dir().unwrap_or_default();
    let data = micro_dirs::data_dir().unwrap_or_default();
    match config == data {
        true => config.display().to_string(),
        false => format!("{} and {}", config.display(), data.display()),
    }
}

/// `/set <name> [value]` changes one setting and remembers it.
fn set(argument: Option<&str>) -> CommandOutcome {
    let Some(argument) = argument.map(str::trim).filter(|text| !text.is_empty()) else {
        return CommandOutcome::error("Usage: /set <setting> [value]");
    };
    let (name, value) = match argument.split_once(char::is_whitespace) {
        Some((name, value)) => (name.trim(), Some(value.trim())),
        None => (argument, None),
    };

    let path = match micro_config::default_path() {
        Ok(path) => path,
        Err(error) => return CommandOutcome::error(format!("Cannot find the settings: {error}")),
    };
    let mut config = match micro_config::Config::load_from(&path) {
        Ok(config) => config,
        Err(error) => return CommandOutcome::error(format!("Cannot read the settings: {error}")),
    };

    let Some(value) = value else {
        if let Some(choices) = settings::settable(&config, name) {
            return CommandOutcome::Choose(Picker::new(name.to_string(), choices).titled());
        }
        return match settings::describe(&config, name) {
            Some(text) => CommandOutcome::info(text),
            None => CommandOutcome::error(format!("There is no setting called `{name}`.")),
        };
    };

    if let Err(message) = settings::assign(&mut config, name, value) {
        return CommandOutcome::error(message);
    }
    match config.save_to(&path) {
        Ok(()) if name == "tui_mode" => CommandOutcome::SetTuiMode {
            mode: config.tui_mode.unwrap_or_default(),
        },
        Ok(()) => CommandOutcome::info(format!("{name} is now {value}.")),
        Err(error) => CommandOutcome::error(format!("Could not save the settings: {error}")),
    }
}

#[cfg(test)]
use settings::assign;
#[cfg(test)]
use settings::describe;

/// The reasoning effort in force, as a user reads it.
fn thinking_label(context: &CommandContext<'_>) -> String {
    let _ = context;
    micro_config::Config::load()
        .ok()
        .and_then(|config| config.thinking)
        .map(|level| format!("{level:?}").to_lowercase())
        .unwrap_or_else(|| "off".to_string())
}

/// What micro knows about the session it is in, for when something is behaving oddly.
fn debug(context: &CommandContext<'_>) -> CommandOutcome {
    let mut out = String::new();
    out.push_str(&format!("version        {}\n", env!("CARGO_PKG_VERSION")));
    out.push_str(&format!("workspace      {}\n", context.workspace.display()));
    out.push_str(&format!("provider       {}\n", context.provider));
    out.push_str(&format!(
        "model          {}\n",
        context.model.map(|m| m.qualified_id()).unwrap_or_default()
    ));
    out.push_str(&format!(
        "session        {}\n",
        context.session_id.unwrap_or("none")
    ));
    out.push_str(&format!("messages       {}", context.message_count));
    CommandOutcome::info(out)
}

/// `/hotkeys`, grouped as navigation, editing, and everything else.
fn hotkeys_text() -> String {
    let groups: &[(&str, &[(&str, &str)])] = &[
        (
            "Navigation",
            &[
                ("up/down/left/right", "Move cursor / browse history"),
                ("alt+left/ctrl+left/alt+b", "Move by word"),
                ("home/ctrl+a", "Start of line"),
                ("end/ctrl+e", "End of line"),
                ("ctrl+]", "Jump forward to character"),
                ("ctrl+alt+]", "Jump backward to character"),
                ("pageup/pagedown", "Scroll by page"),
            ],
        ),
        (
            "Editing",
            &[
                ("enter", "Send message"),
                ("shift+enter/ctrl+j", "New line"),
                ("ctrl+w/alt+backspace", "Delete word backwards"),
                ("alt+d/alt+delete", "Delete word forwards"),
                ("ctrl+u", "Delete to start of line"),
                ("ctrl+k", "Delete to end of line"),
                ("ctrl+y", "Paste the most-recently-deleted text"),
                ("alt+y", "Cycle through the deleted text after pasting"),
                ("ctrl+-", "Undo"),
            ],
        ),
        (
            "Other",
            &[
                ("tab", "Path completion / accept autocomplete"),
                ("escape", "Cancel autocomplete / abort streaming"),
                ("ctrl+c", "Clear editor (first) / exit (second)"),
                ("ctrl+d", "Exit (when editor is empty)"),
                ("ctrl+z", "Suspend to background"),
                ("shift+tab", "Cycle thinking level"),
                ("ctrl+p/shift+ctrl+p", "Cycle models"),
                ("ctrl+l", "Open model selector"),
                ("ctrl+o", "Toggle tool output expansion"),
                ("ctrl+t", "Toggle thinking block visibility"),
                ("ctrl+g", "Edit message in external editor"),
                ("ctrl+x", "Copy last assistant message"),
                ("alt+enter", "Queue follow-up message"),
                ("alt+up", "Restore queued messages"),
                ("ctrl+v", "Paste image or text from clipboard"),
                ("/", "Slash commands"),
                ("!", "Run bash command"),
            ],
        ),
    ];

    let width = groups
        .iter()
        .flat_map(|(_, rows)| rows.iter())
        .map(|(keys, _)| key_display(keys).chars().count())
        .max()
        .unwrap_or(0);

    let mut out = String::new();
    for (index, (title, rows)) in groups.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(title);
        out.push('\n');
        for (keys, what) in rows.iter() {
            let keys = key_display(keys);
            out.push_str(&format!("  {keys:<width$}  {what}\n"));
        }
    }
    out.trim_end().to_string()
}

fn key_display(keys: &str) -> String {
    keys.split('/')
        .map(|combination| {
            combination
                .split('+')
                .map(capitalize_part)
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn capitalize_part(part: &str) -> String {
    let part = match (cfg!(target_os = "macos"), part.eq_ignore_ascii_case("alt")) {
        (true, true) => "option",
        _ => part,
    };
    let mut characters = part.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}

fn compact(context: &CommandContext<'_>, argument: Option<&str>) -> CommandOutcome {
    if context.message_count == 0 {
        return CommandOutcome::error("nothing to compact yet");
    }
    CommandOutcome::Compact {
        instructions: argument
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string),
    }
}

fn help_text() -> String {
    let width = COMMANDS
        .iter()
        .map(|command| command.usage().chars().count())
        .max()
        .unwrap_or(0);

    COMMANDS
        .iter()
        .map(|command| {
            format!(
                "{:width$}  {}",
                command.usage(),
                command.description,
                width = width
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use micro_models::Catalog;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU32;
    use std::sync::atomic::Ordering;

    pub struct Harness {
        pub catalog: Catalog,
        pub auth: AuthStore,
        pub sessions: SessionStore,
        pub workspace: PathBuf,
    }

    impl Harness {
        pub fn new(label: &str) -> Self {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            let root = std::env::temp_dir().join(format!(
                "micro-commands-{label}-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let workspace = root.join("workspace");
            std::fs::create_dir_all(&workspace).unwrap();

            Harness {
                catalog: Catalog::bundled(),
                auth: AuthStore::open_at(root.join("auth.json")).unwrap(),
                sessions: SessionStore::new(root.join("sessions")),
                workspace,
            }
        }

        pub fn context(&self) -> CommandContext<'_> {
            CommandContext {
                catalog: &self.catalog,
                auth: &self.auth,
                sessions: &self.sessions,
                workspace: &self.workspace,
                provider: "anthropic",
                model: None,
                session_id: None,
                message_count: 0,
                usage: micro_types::Usage::default(),
                collapse_changelog: false,
                scoped_models: &[],
                tree_filter: Default::default(),
                cache_warming: None,
            }
        }
    }

    /// The picker an outcome carries, or a panic naming what came back instead.
    pub fn picker(outcome: &CommandOutcome) -> &Picker {
        match outcome {
            CommandOutcome::Choose(picker) => picker,
            other => panic!("expected a picker, got {other:?}"),
        }
    }

    pub fn text(outcome: &CommandOutcome) -> &str {
        outcome
            .text()
            .unwrap_or_else(|| panic!("expected a message, got {outcome:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    #[test]
    fn a_thinking_level_is_for_this_session_unless_saved_as_the_default() {
        let CommandOutcome::SetThinking { level, save } = thinking(Some("high"), None) else {
            panic!("expected a level");
        };
        assert_eq!(level, ThinkingLevel::High);
        assert!(!save);

        let offered = thinking(None, None);
        let saving = picker(&offered).items[0].save.clone().expect("a save line");
        assert_eq!(saving, "/thinking --default off");
        let CommandOutcome::SetThinking { level, save } =
            thinking(saving.strip_prefix("/thinking "), None)
        else {
            panic!("expected a level");
        };
        assert_eq!(level, ThinkingLevel::Off);
        assert!(save);
    }

    #[test]
    fn only_the_levels_the_model_offers_are_listed_and_accepted() {
        let catalog = Catalog::bundled();
        let sonnet = catalog.get("anthropic", "claude-sonnet-4-6").unwrap();
        let listed: Vec<String> = picker(&thinking(None, Some(sonnet)))
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(listed, ["off", "minimal", "low", "medium", "high", "max"]);

        let refused = thinking(Some("xhigh"), Some(sonnet));
        assert_eq!(
            text(&refused),
            "unknown thinking level `xhigh`: available levels are off, minimal, low, medium, high, max"
        );

        let opus = catalog.get("anthropic", "claude-opus-4-7").unwrap();
        let CommandOutcome::SetThinking { level, .. } = thinking(Some("xhigh"), Some(opus)) else {
            panic!("expected a level");
        };
        assert_eq!(level, ThinkingLevel::XHigh);
    }

    #[test]
    fn a_model_that_does_not_reason_offers_only_off() {
        let catalog = Catalog::bundled();
        let gpt4o = catalog.get("openai", "gpt-4o").unwrap();
        let listed: Vec<String> = picker(&thinking(None, Some(gpt4o)))
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect();
        assert_eq!(listed, ["off"]);
    }

    #[test]
    fn the_default_flag_is_split_off_the_argument() {
        assert_eq!(as_default(None), (false, None));
        assert_eq!(as_default(Some("opus")), (false, Some("opus")));
        assert_eq!(as_default(Some("--default opus")), (true, Some("opus")));
        assert_eq!(as_default(Some("--default")), (true, None));
        assert_eq!(as_default(Some("--defaults")), (false, Some("--defaults")));
    }

    #[test]
    fn every_command_is_listed_once_and_describes_itself() {
        let mut names: Vec<&str> = commands().iter().map(|command| command.name).collect();
        let listed = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), listed, "a command name is repeated");

        for command in commands() {
            assert!(!command.description.is_empty(), "/{}", command.name);

            assert!(command
                .name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '-'));
        }
    }

    #[test]
    fn usage_shows_the_argument_a_command_takes() {
        assert_eq!(find("fork").unwrap().usage(), "/fork [entry]");
        assert_eq!(find("quit").unwrap().usage(), "/quit");
    }

    #[test]
    fn a_command_is_found_with_or_without_its_slash() {
        assert_eq!(find("/model").unwrap().name, "model");
        assert_eq!(find("MODEL").unwrap().name, "model");
        assert!(find("nope").is_none());
    }

    /// Every registered command answers when it is run, and none of them panic on the way.
    #[tokio::test]
    async fn every_registered_command_answers() {
        let root = std::env::temp_dir().join(format!("micro-every-command-{}", std::process::id()));
        let workspace = root.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();

        let catalog = Catalog::bundled();
        let auth = AuthStore::open_at(root.join("auth.json")).unwrap();
        let sessions = SessionStore::new(root.join("sessions"));
        let mut session = sessions
            .create(&workspace, "anthropic/claude-opus-5")
            .await
            .unwrap();
        session
            .append(&micro_types::Message::user("something was said"))
            .await
            .unwrap();
        let session_id = session.id().to_string();
        let model = catalog
            .resolve("anthropic/claude-opus-5")
            .model()
            .expect("the bundled catalog carries this model")
            .clone();

        let context = CommandContext {
            catalog: &catalog,
            auth: &auth,
            sessions: &sessions,
            workspace: &workspace,
            provider: "anthropic",
            model: Some(&model),
            session_id: Some(&session_id),
            message_count: 1,
            usage: micro_types::Usage::default(),
            collapse_changelog: false,
            scoped_models: &[],
            tree_filter: Default::default(),
            cache_warming: None,
        };

        let argument_for = |name: &str| match name {
            "import" => Some("nothing.jsonl"),
            "set" => Some("warnings"),
            "name" => Some("a name"),
            "tree" => Some("1"),
            "fork" => Some("0"),
            "thinking" => Some("low"),
            "theme" => Some("dark"),
            "trust" => Some("off"),
            "model" | "provider" | "login" | "logout" | "resume" | "export" => None,
            _ => None,
        };

        for command in commands() {
            if matches!(command.name, "login" | "quit") {
                continue;
            }
            let argument = argument_for(command.name);
            let outcome = run(command, argument, &context).await;
            assert!(
                !format!("{outcome:?}").contains("is not wired up"),
                "/{} is listed but not wired up",
                command.name
            );
        }
    }

    /// Every setting `/settings` offers can be set, and every value it refuses is a value nothing
    /// downstream would have honoured.
    #[test]
    fn every_offered_setting_can_be_set() {
        let mut config = micro_config::Config::default();
        for (name, value) in [
            ("auto_compact", "off"),
            ("hide_thinking", "off"),
            ("show_images", "off"),
            ("image_width_cells", "80"),
            ("auto_resize_images", "off"),
            ("block_images", "on"),
            ("skill_commands", "off"),
            ("content_padding", "2"),
            ("output_pad", "0"),
            ("interface_padding", "2"),
            ("autocomplete_max_items", "12"),
            ("show_hardware_cursor", "on"),
            ("terminal_progress", "off"),
            ("quiet_startup", "header"),
            ("copy_on_select", "off"),
            ("half_page_scroll", "on"),
            ("collapse_changelog", "on"),
            ("warnings", "off"),
            ("cache_miss_notices", "on"),
            ("double_escape", "fork"),
            ("follow_up_mode", "interrupt"),
            ("default_project_trust", "always"),
            ("http_idle_timeout", "300"),
            ("scoped_models", "anthropic/, google/gemini-3-pro"),
            ("transport", "auto"),
        ] {
            assign(&mut config, name, value).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(describe(&config, name).is_some(), "{name} cannot be read");
        }

        let now = config
            .resolve(&micro_config::Overrides::default(), |_| None)
            .unwrap();
        assert!(!now.auto_compact);
        assert_eq!(now.image_width_cells, 80);
        assert_eq!(now.autocomplete_max_items, 12);
        assert_eq!(now.http_idle_timeout, 300);
        assert_eq!(now.double_escape, micro_config::DoubleEscape::Fork);
        assert_eq!(now.follow_up_mode, micro_config::FollowUpMode::Interrupt);
        assert_eq!(now.scoped_models, vec!["anthropic/", "google/gemini-3-pro"]);
        assert_eq!(now.content_padding, 2);
        assert_eq!(now.output_pad, 0);
        assert!(!now.copy_on_select);
        assert!(now.half_page_scroll);
        assert_eq!(now.quiet_startup, micro_config::QuietStartup::Header);
        assert_eq!(now.transport, "auto");
    }

    #[test]
    fn a_value_a_setting_cannot_take_is_refused() {
        let mut config = micro_config::Config::default();
        assert!(assign(&mut config, "auto_compact", "maybe").is_err());
        assert!(assign(&mut config, "image_width_cells", "wide").is_err());
        assert!(assign(&mut config, "http_idle_timeout", "0").is_err());
        assert!(assign(&mut config, "double_escape", "sideways").is_err());
        assert!(assign(&mut config, "output_pad", "2").is_err());
        assert!(assign(&mut config, "quiet_startup", "sometimes").is_err());

        assert!(assign(&mut config, "transport", "websocket").is_err());
        assert!(assign(&mut config, "nothing_like_this", "on").is_err());
        assert_eq!(config, micro_config::Config::default(), "nothing stuck");
    }

    /// Every row `/settings` offers dispatches to a command that exists.
    #[test]
    fn every_settings_row_dispatches_somewhere_real() {
        let catalog = Catalog::bundled();
        let auth = AuthStore::open_at(
            std::env::temp_dir().join(format!("micro-settings-{}.json", std::process::id())),
        )
        .unwrap();
        let sessions = SessionStore::new(std::env::temp_dir().join("micro-settings-sessions"));
        let workspace = std::env::temp_dir();
        let context = CommandContext {
            catalog: &catalog,
            auth: &auth,
            sessions: &sessions,
            workspace: &workspace,
            provider: "anthropic",
            model: None,
            session_id: None,
            message_count: 0,
            usage: micro_types::Usage::default(),
            collapse_changelog: false,
            scoped_models: &[],
            tree_filter: Default::default(),
            cache_warming: None,
        };

        let CommandOutcome::Choose(picker) = settings_menu(&context) else {
            panic!("settings offers a choice");
        };
        assert!(picker.items.len() >= 20, "{}", picker.items.len());
        for item in &picker.items {
            let name = item
                .command
                .trim_start_matches('/')
                .split_whitespace()
                .next()
                .expect("a command");
            assert!(find(name).is_some(), "/{name} is not a command");
        }
    }

    #[test]
    fn every_hotkey_row_names_a_key_that_is_bound() {
        let text = hotkeys_text();
        for group in ["Navigation", "Editing", "Other"] {
            assert!(text.contains(group), "{text}");
        }
        assert!(text.contains("Send message"), "{text}");
        assert!(text.contains("Cycle thinking level"), "{text}");
        assert!(
            text.contains("Paste image or text from clipboard"),
            "{text}"
        );
        assert!(text.contains("Run bash command"), "{text}");
    }

    /// A key is read the way a keyboard is labelled, and `alt` is `Option` on a Mac.
    #[test]
    fn a_key_is_shown_the_way_it_is_read() {
        assert_eq!(key_display("enter"), "Enter");
        assert_eq!(key_display("shift+enter/ctrl+j"), "Shift+Enter/Ctrl+J");
        let word_left = key_display("alt+left");
        match cfg!(target_os = "macos") {
            true => assert_eq!(word_left, "Option+Left"),
            false => assert_eq!(word_left, "Alt+Left"),
        }
    }

    #[test]
    fn an_empty_prefix_completes_to_everything() {
        assert_eq!(complete("").len(), commands().len());
        assert_eq!(complete("/").len(), commands().len());
    }

    #[test]
    fn completion_narrows_as_the_prefix_grows() {
        let names: Vec<&str> = complete("/c").iter().map(|c| c.name).collect();
        assert_eq!(
            names,
            vec!["clone", "changelog", "copy", "compact", "clear", "cwd"]
        );

        let names: Vec<&str> = complete("/co").iter().map(|c| c.name).collect();
        assert_eq!(names, vec!["copy", "compact"]);

        let names: Vec<&str> = complete("/com").iter().map(|c| c.name).collect();
        assert_eq!(names, vec!["compact"]);

        assert!(complete("/zz").is_empty());
    }

    #[test]
    fn completion_ignores_case_and_stops_once_an_argument_begins() {
        assert_eq!(complete("/MOD").len(), 1);
        assert!(complete("/model ").is_empty());
        assert!(complete("/model op").is_empty());
    }

    #[test]
    fn help_lists_every_command_with_its_description() {
        let help = help_text();
        for command in commands() {
            assert!(help.contains(&command.usage()), "missing {}", command.name);
            assert!(help.contains(command.description));
        }
    }

    #[tokio::test]
    async fn ordinary_text_is_not_a_command() {
        let harness = Harness::new("prompt");
        assert!(dispatch("explain this file", &harness.context())
            .await
            .is_none());
        assert!(dispatch("/usr/bin/env", &harness.context()).await.is_none());
    }

    #[tokio::test]
    async fn an_unknown_command_says_what_was_probably_meant() {
        let harness = Harness::new("unknown");
        let outcome = dispatch("/modl", &harness.context()).await.unwrap();

        assert!(outcome.is_error());
        assert!(
            text(&outcome).contains("did you mean /model"),
            "{outcome:?}"
        );

        let outcome = dispatch("/xyzzy", &harness.context()).await.unwrap();
        assert!(text(&outcome).contains("/help"), "{outcome:?}");
    }

    #[tokio::test]
    async fn a_command_that_takes_no_argument_says_so() {
        let harness = Harness::new("no-argument");
        let outcome = dispatch("/clear now", &harness.context()).await.unwrap();

        assert!(outcome.is_error());
        assert_eq!(text(&outcome), "/clear takes no argument");
    }

    #[tokio::test]
    async fn the_simple_commands_report_their_effect() {
        let harness = Harness::new("simple");
        let context = harness.context();

        assert!(matches!(
            dispatch("/clear", &context).await,
            Some(CommandOutcome::Clear)
        ));
        assert!(matches!(
            dispatch("/quit", &context).await,
            Some(CommandOutcome::Quit)
        ));
        assert!(matches!(
            dispatch("/help", &context).await,
            Some(CommandOutcome::Message { .. })
        ));
    }

    #[tokio::test]
    async fn cwd_reports_the_workspace_root() {
        let harness = Harness::new("cwd");
        let outcome = dispatch("/cwd", &harness.context()).await.unwrap();

        assert_eq!(text(&outcome), harness.workspace.display().to_string());
    }

    #[tokio::test]
    async fn compacting_an_empty_conversation_is_refused() {
        let harness = Harness::new("compact");
        let outcome = dispatch("/compact", &harness.context()).await.unwrap();
        assert!(outcome.is_error());

        let context = CommandContext {
            message_count: 4,
            usage: micro_types::Usage::default(),
            collapse_changelog: false,
            scoped_models: &[],
            tree_filter: Default::default(),
            cache_warming: None,
            ..harness.context()
        };
        assert!(matches!(
            dispatch("/compact", &context).await,
            Some(CommandOutcome::Compact { instructions: None })
        ));
    }
}
