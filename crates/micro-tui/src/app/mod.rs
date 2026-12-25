//! What the interface knows.

mod actions;
mod overlays;
#[cfg(test)]
mod tests;
mod ui_requests;

use crate::capabilities::ImageProtocol;
use crate::clipboard;
use crate::commands::Applied;
use crate::commands::Commands;
use crate::commands::ConversationState;
use crate::commands::Preferences;
use crate::editor::Editor;
use crate::fork_selector::ForkSelector;
use crate::menu::Menu;
use crate::picker::Picker;
use crate::render::links::Links;
use crate::render::pictures::Pictures;
use crate::render::pictures::Placement;
use crate::render::status::shorten_home;
use crate::render::transcript::Display;
use crate::render::transcript::Rendered;
use crate::session_selector::SessionSelector;
use crate::theme::Theme;
use crate::transcript::NoticeLevel;
use crate::transcript::Transcript;
use micro_commands::InspectionItem;
use micro_commands::MessageKind;
use micro_types::AgentEvent;
use micro_types::ContentBlock;
use micro_types::Message;
use micro_types::ThinkingLevel;
use ratatui::style::Color;
use ratatui::text::Line;
use ratatui::text::Span;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;
use std::time::Instant;

/// Rows a page moves, as a share of the visible transcript.
const PAGE_OVERLAP: usize = 2;

pub use micro_runtime::LoadedResources as Resources;
pub use micro_runtime::ResourceSection;

pub struct TuiOptions {
    /// The workspace the agent is working in, which is also where a `!` command runs.
    pub cwd: PathBuf,
    /// The model as a user would name it, for the footer.
    pub model: String,
    pub context_window: u32,
    pub thinking: ThinkingLevel,
    /// The palette to paint in.
    pub theme: Option<Theme>,
    /// Where tool calls come to be approved, when anything is gating them.
    pub questions: Option<crate::ui::UiRequests>,
    /// How a slash command is run.
    pub commands: Option<Box<dyn Commands + 'static>>,
    /// What the user settled in `/settings`.
    pub settings: Preferences,
    /// Something to say before anything else happens, such as that nobody is signed in to the
    /// service serving the chosen model.
    pub notice: Option<String>,
    /// A command line run as soon as the interface opens, such as `/resume` when the session to
    /// continue is to be chosen.
    pub opening_line: Option<String>,
    pub opening_images: Vec<ContentBlock>,
    /// The provider serving the model, named in the footer when the model does not say.
    pub provider: String,

    pub subscription: bool,
    /// Whether the conversation summarizes itself once it fills the window.
    pub auto_compact: bool,
    /// What the model charges, for the session's running cost.
    pub price: Option<micro_models::ModelCost>,
    /// Durable cost read from the session ledger.
    pub session_cost: Option<f64>,
    /// Durable all-turn and latest-turn usage read from the session ledger.
    pub session_usage: Option<(micro_types::Usage, micro_types::Usage)>,
    /// Whether this run has experimental behavior turned on, which is worth showing because it
    /// changes what micro does.
    pub experimental: bool,
    /// How much of the terminal to take.
    pub tui_mode: crate::TuiMode,
    /// What was loaded before the session started, named on the first screen.
    pub resources: Resources,

    pub terminal_input: Option<crate::ui::TerminalInputAsker>,
    /// Where the interface asks the host something off the render path.
    pub host_asker: Option<crate::ui::HostAsker>,
    /// Names of tools whose `render_shell` asked for `"self"`.
    pub self_framed_tools: HashSet<String>,
    /// Commands supplied by extensions and skills, offered beside the built-in ones.
    pub extension_commands: Vec<crate::menu::MenuItem>,
    /// Where a phone reaches this session, once one has been handed it.
    pub remote: Option<crate::remote::Remote>,
}

impl Default for TuiOptions {
    fn default() -> Self {
        TuiOptions {
            cwd: std::env::current_dir().unwrap_or_default(),
            model: String::new(),
            context_window: 0,
            thinking: ThinkingLevel::Off,
            theme: None,
            questions: None,
            terminal_input: None,
            host_asker: None,
            self_framed_tools: HashSet::new(),
            extension_commands: Vec::new(),
            remote: None,
            notice: None,
            opening_line: None,
            opening_images: Vec::new(),
            provider: String::new(),
            subscription: false,
            auto_compact: true,
            price: None,
            session_cost: None,
            session_usage: None,
            experimental: false,
            tui_mode: Default::default(),
            resources: Default::default(),
            commands: None,
            settings: Preferences::default(),
        }
    }
}

/// What the event loop should do about a key it has already been handled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing further.
    Handled,
    /// Leave.
    Quit,
    /// Stop what is running.
    Interrupt,
    /// Hand the prompt to `$EDITOR`.
    ExternalEditor,
    /// Reason this hard from the next turn on.
    ThinkingChanged(ThinkingLevel),
    /// Step to the next model in the catalog, or the previous one.
    CycleModel(bool),
    /// Drop to the shell.
    Suspend,
}

/// A credential being collected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPrompt {
    /// What is being asked for, which is the provider when a credential is wanted and the question
    /// itself when an extension is asking.
    pub provider: String,
    /// The variables that would supply the key instead, worth naming while asking.
    pub env_names: Vec<String>,
    key: String,
    /// Set when the user pressed enter, so the loop can collect it.
    done: bool,
    /// Whether what is typed is drawn back.
    pub masked: bool,
}

impl KeyPrompt {
    /// How much has been typed, which is all a renderer may know about a secret.
    pub fn len(&self) -> usize {
        self.key.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.key.is_empty()
    }

    /// What has been typed, for a prompt that is not asking for a secret.
    pub fn text(&self) -> &str {
        &self.key
    }

    /// A prompt with a key already in it, for a renderer's tests.
    #[cfg(test)]
    pub fn for_test(provider: &str, env_names: Vec<String>, key: &str) -> Self {
        KeyPrompt {
            provider: provider.to_string(),
            env_names,
            key: key.to_string(),
            done: false,
            masked: true,
        }
    }
}

/// A prompt held until the current work can accept it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedMessage {
    pub text: String,
    pub kind: QueueKind,
}

/// Why a prompt is waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueKind {
    Steering,
    FollowUp,
}

/// The turn in flight.
struct Turn {
    /// What to call what is happening, in the activity line.
    label: &'static str,
    started: Instant,
    /// The user asked for it to stop, and it has not stopped yet.
    interrupting: bool,
}

/// The wrapped transcript, kept between frames.
#[derive(Default)]
struct Cache {
    shape: Option<Shape>,
    rendered: Rendered,
    /// Where each entry's rows begin, so a conversation can be redrawn from the middle.
    starts: Vec<usize>,
    /// Where each entry's links and images begin, for the same reason.
    links_from: Vec<usize>,
    pictures_from: Vec<usize>,
}

/// What every entry's rows depend on beyond the entry itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    width: usize,
    show_thinking: bool,
    focus: Option<usize>,
}

pub struct App {
    pub transcript: Transcript,
    pub editor: Editor,
    /// The palette everything is painted in.
    pub theme: Theme,
    /// Whether the model's reasoning is shown alongside its answers.
    pub show_thinking: bool,
    /// How hard the model is reasoning, for the footer and the editor's rules.
    pub thinking: ThinkingLevel,
    /// The levels the model can be asked for, which cycling steps through.
    thinking_levels: Vec<ThinkingLevel>,
    pub context_window: u32,
    /// The workspace, shortened the way a shell prompt shortens it.
    pub cwd: String,
    /// The workspace itself, for a command run with `!`.
    pub workspace: PathBuf,
    /// Advanced by the event loop, so the spinner turns while a turn runs.
    pub tick: usize,

    worked: bool,
    /// Whether the previous action was escape, so two escapes can clear the prompt.
    escape_pending: bool,
    /// Whether ctrl+c has been pressed once on an empty prompt, so the next one leaves.
    quitting: bool,
    pub should_quit: bool,

    model: String,
    /// The model that answered last, as `provider/id`, when it is not the one selected: what a
    /// virtual model routed the response to.
    routed: Option<String>,
    turn: Option<Turn>,
    /// Whether the active operation is compacting the conversation.
    compacting: bool,
    /// Prompts waiting to be sent, in the order they were written.
    pending: VecDeque<QueuedMessage>,
    /// Lines the interface asked for itself, which go out before anything the user typed.
    injected: VecDeque<String>,
    menu: Option<Menu>,
    picker: Option<Picker>,
    /// The prompts `/fork` offers to branch from, while they are being chosen from.
    fork_selector: Option<ForkSelector>,
    /// The sessions `/resume` offers to continue, while they are being chosen from.
    session_selector: Option<SessionSelector>,
    key_prompt: Option<KeyPrompt>,
    /// A question an extension asked, waiting for whatever overlay is showing it.
    question: Option<crate::ui::UiRequest>,
    /// What each extension is reporting, by the key it reports under.
    pub extension_status: std::collections::BTreeMap<String, String>,
    /// The workspace's files, for completing a name after `@`.
    file_index: Option<Vec<String>>,

    handed_over: usize,

    pub subscription: bool,
    /// Whether the conversation summarizes itself once it fills the window.
    pub auto_compact: bool,
    /// The provider serving the model, named in the footer when the model does not say.
    pub provider: String,
    /// What a million tokens costs, for the running total.
    pub price: Option<micro_models::ModelCost>,
    session_cost: Option<f64>,
    session_usage: Option<(micro_types::Usage, micro_types::Usage)>,
    /// Images taken off the clipboard, riding with the next prompt.
    attachments: Vec<ContentBlock>,
    /// The tool result the reader has selected, as an index into the transcript.
    focus: Option<usize>,
    /// How far back from the end of the conversation the reader has scrolled.
    scroll: usize,

    viewport: usize,
    /// The columns content wraps to, and the rows the whole frame has.
    width: usize,
    /// The columns the transcript's text wraps to.
    transcript_width: usize,
    rows: u16,
    cache: Cache,
    /// Set by jump-to-char: the next printable key moves the cursor to it.
    jump: Option<bool>,
    /// Answers taken in so far, so a cache notice knows there was a cache to read.
    answers: usize,
    hyperlinks: bool,
    /// Whether the terminal shows 24-bit color, or needs every theme brought down to its palette.
    true_color: bool,
    images: Option<ImageProtocol>,
    /// Where the images go on the frame just laid out, for the terminal to draw once the rows they
    /// sit on have landed.
    placements: Vec<Placement>,
    /// What the user settled in `/settings`, honoured wherever it applies.
    settings: Preferences,
    /// What was loaded before the session started.
    resources: Resources,
    /// How much of the terminal this run took, which decides whether the spinner's rows are held
    /// open while nothing is running.
    tui_mode: crate::TuiMode,
    /// The branch the workspace is on, for the footer.
    branch: Option<String>,
    /// Receives the branch name from the background git probe started in [`App::new`].
    branch_rx: Option<std::sync::mpsc::Receiver<Option<String>>>,

    startup_expanded: bool,
    /// What an extension asked the activity line to call what is happening, in place of the turn's
    /// own word for it.
    working_message: Option<String>,
    /// Whether the spinner's row is drawn at all, apart from whether its rows are held open.
    working_visible: bool,
    /// The spinner's animation, in place of the built-in braille frames.
    working_indicator: Option<WorkingIndicator>,
    /// The label a folded reasoning block collapses to.
    hidden_thinking_label: Option<String>,
    /// Lines an extension asked shown above or below the input, by the key it asked under.
    widgets: std::collections::BTreeMap<String, Widget>,
    /// Whether an extension is listening to every key before the interface decides what to do with
    /// it.
    wants_terminal_input: bool,
    /// A terminal title an extension asked for since the last frame, taken and written once by
    /// whoever owns the terminal.
    title_change: Option<String>,
    /// Lines standing in for the opening screen, from `setHeader`.
    header_override: Option<Vec<String>>,
    /// Lines standing in for the footer, from `setFooter`.
    footer_override: Option<Vec<String>>,
    /// What a live component's lines are standing in for, by the id it was registered under.
    component_slots: std::collections::HashMap<String, ComponentSlot>,
    /// A live component shown with keyboard focus, from `custom()`.
    component_overlay: Option<ComponentOverlay>,
    /// A local, read-only ledger view opened by `/bill`, `/why-miss`, or `/request`.
    inspection: Option<InspectionOverlay>,
    /// The component `setEditorComponent` replaced the built-in editor with, and what it last
    /// looked like.
    editor_component: Option<ComponentOverlay>,

    drawn: Drawn,
    /// Tools a deactivated extension provided, waiting to be taken off the agent.
    retired_tools: Vec<String>,
    /// Names of tools whose `render_shell` asked for `"self"`, kept so a conversation rebuilt mid-
    /// run.
    self_framed_tools: HashSet<String>,

    extension_commands: Vec<crate::menu::MenuItem>,
    /// A multi-line editor shown for an extension's `editor()`, holding the keyboard until it
    /// submits or is cancelled.
    extension_editor: Option<ExtensionEditorOverlay>,

    autocomplete_triggers: Vec<char>,
    /// A `getSuggestions` question `sync_menu` owes an extension, taken once by the event loop.
    pending_suggestion_request: Option<SuggestionRequest>,
    /// An `applyCompletion` question queued by committing an extension's own menu item, taken once
    /// by the event loop.
    pending_completion_request: Option<CompletionRequest>,
    /// Mouse text selection in screen coordinates.
    selection: Option<crate::render::selection::Selection>,
    /// The last press of the mouse button: when, where, and how many presses in a row landed there.
    last_click: Option<(std::time::Instant, (u16, u16), u8)>,
    /// Where the jump-to-latest label sits on screen while the conversation is scrolled up.
    jump_label: Option<ratatui::layout::Rect>,
    /// The open transcript search, holding the keyboard for its query.
    search: Option<crate::search::Search>,
    /// Counts every time the transcript's rows are laid out again, so a search knows its matches
    /// are stale.
    lines_version: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SuggestionRequest {
    pub lines: Vec<String>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub prefix: String,
}

/// What the interface asks an extension's `applyCompletion` about, once the reader commits one of
/// its items: the buffer, the cursor.
#[derive(Debug, Clone, PartialEq)]
pub struct CompletionRequest {
    pub lines: Vec<String>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub item: serde_json::Value,
    pub prefix: String,
}

/// A live component holding keyboard focus in place of something built in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ComponentOverlay {
    component_id: String,
    lines: Vec<String>,
    cursor: Option<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InspectionOverlay {
    title: String,
    text: String,
    items: Vec<InspectionItem>,
    selected: usize,
    detail_open: bool,
    scroll: usize,
    /// The selected detail or standalone text, wrapped once for the current frame width.
    body: Vec<Line<'static>>,
    body_width: usize,
    body_detail: Option<usize>,
}

/// The data needed to render an open inspection overlay.
pub type Inspection<'a> = (
    &'a str,
    &'a str,
    &'a [InspectionItem],
    &'a [Line<'static>],
    usize,
    bool,
    usize,
);

/// A real [`Editor`] shown for an extension's `editor()`, unlike [`ComponentOverlay`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct ExtensionEditorOverlay {
    title: String,
    editor: Editor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ComponentSlot {
    Header,
    Footer,
    Widget(String),
}

/// Which extension put each lasting thing on the screen.
#[derive(Debug, Default)]
struct Drawn {
    /// The extension behind each widget key, and each status key.
    widgets: std::collections::BTreeMap<String, String>,
    status: std::collections::BTreeMap<String, String>,
    header: Option<String>,
    footer: Option<String>,
    editor: Option<String>,
}

impl Drawn {
    /// Note that this extension is now behind this key, and forget whoever was before.
    fn by(map: &mut std::collections::BTreeMap<String, String>, key: &str, owner: Option<&String>) {
        match owner {
            Some(owner) => {
                map.insert(key.to_string(), owner.clone());
            }
            None => {
                map.remove(key);
            }
        }
    }

    /// Every key this extension is behind, so what it drew can be taken back by key.
    fn keys_of(map: &std::collections::BTreeMap<String, String>, extension: &str) -> Vec<String> {
        map.iter()
            .filter(|(_, owner)| owner.as_str() == extension)
            .map(|(key, _)| key.clone())
            .collect()
    }
}

/// A slot as `register_component_slot`'s detail names it: `"header"`, `"footer"`, or
/// `"widget:<key>"`.
fn component_slot_named(name: Option<&str>) -> Option<ComponentSlot> {
    match name? {
        "header" => Some(ComponentSlot::Header),
        "footer" => Some(ComponentSlot::Footer),
        rest => rest
            .strip_prefix("widget:")
            .map(|key| ComponentSlot::Widget(key.to_string())),
    }
}

/// A spinner's animation, asked for in place of the built-in one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingIndicator {
    pub frames: Vec<String>,
    /// How long each frame is shown before the next.
    pub interval_ms: u64,
}

/// Where a widget's lines are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WidgetPlacement {
    Above,
    Below,
}

/// One widget an extension is showing beside the input.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Widget {
    lines: Vec<String>,
    placement: WidgetPlacement,
}

const MAX_WIDGET_LINES: usize = 10;

/// The zero-width marker pi's own components emit at the cursor position when they want a hardware
/// cursor shown.
const CURSOR_MARKER: &str = "\x1b_pi:c\x07";

/// A live component's lines, with the cursor marker taken out of whichever one carried it.
fn strip_cursor_marker(lines: Vec<String>) -> (Vec<String>, Option<(usize, usize)>) {
    for (row, line) in lines.iter().enumerate() {
        if let Some(at) = line.find(CURSOR_MARKER) {
            let mut stripped = lines.clone();
            stripped[row] = format!("{}{}", &line[..at], &line[at + CURSOR_MARKER.len()..]);
            return (stripped, Some((row, at)));
        }
    }
    (lines, None)
}

/// The branch a workspace is on, or nothing when it is not a repository.
fn git_branch(workspace: &std::path::Path) -> Option<String> {
    let asked = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(workspace)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if !asked.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&asked.stdout).trim().to_string();

    (!branch.is_empty() && branch != "HEAD").then_some(branch)
}

impl App {
    pub fn new(history: &[Message], options: TuiOptions) -> Self {
        let capabilities = crate::capabilities::detect(&options.settings.terminal);
        let workspace = options.cwd;
        let (branch_tx, branch_rx) = std::sync::mpsc::channel();
        let probe_workspace = workspace.clone();
        let _ = std::thread::Builder::new()
            .name("micro-git-branch".to_string())
            .spawn(move || {
                let _ = branch_tx.send(git_branch(&probe_workspace));
            });
        let notice = options.notice;
        let opening_line = options.opening_line;
        let self_framed_tools = options.self_framed_tools;
        let extension_commands = options.extension_commands;
        let mut transcript = Transcript::from_messages(history);
        transcript.set_self_framed_tools(self_framed_tools.clone());
        let mut app = App {
            transcript,
            extension_commands,
            editor: Editor::new(),
            theme: options
                .theme
                .unwrap_or_else(Theme::dark)
                .for_color_depth(capabilities.true_color),
            show_thinking: !options.settings.hide_thinking,
            thinking: options.thinking,
            thinking_levels: ThinkingLevel::without_model(),
            context_window: options.context_window,
            worked: false,
            quitting: false,
            escape_pending: false,
            cwd: shorten_home(&workspace.display().to_string()),
            workspace,
            tick: 0,
            should_quit: false,
            model: options.model,
            routed: None,
            turn: None,
            compacting: false,
            pending: VecDeque::new(),
            injected: VecDeque::new(),
            menu: None,
            picker: None,
            fork_selector: None,
            session_selector: None,
            key_prompt: None,
            question: None,
            extension_status: Default::default(),
            file_index: None,
            handed_over: 0,
            subscription: options.subscription,
            auto_compact: options.auto_compact,
            provider: options.provider,
            price: options.price,
            session_cost: options.session_cost,
            session_usage: options.session_usage,
            attachments: options.opening_images,
            focus: None,
            scroll: 0,
            viewport: 0,
            width: 80,
            transcript_width: 80,
            rows: 24,
            cache: Cache::default(),
            jump: None,
            answers: 0,
            hyperlinks: capabilities.hyperlinks,
            true_color: capabilities.true_color,

            images: match options.settings.show_images {
                true => capabilities.images,
                false => None,
            },
            placements: Vec::new(),
            settings: options.settings,
            resources: options.resources,
            tui_mode: options.tui_mode,
            branch: None,
            branch_rx: Some(branch_rx),
            startup_expanded: false,
            working_message: None,
            working_visible: true,
            working_indicator: None,
            hidden_thinking_label: None,
            widgets: Default::default(),
            wants_terminal_input: false,
            title_change: None,
            header_override: None,
            footer_override: None,
            component_slots: Default::default(),
            drawn: Drawn::default(),
            retired_tools: Vec::new(),
            component_overlay: None,
            inspection: None,
            editor_component: None,
            self_framed_tools,
            extension_editor: None,
            autocomplete_triggers: Vec::new(),
            pending_suggestion_request: None,
            pending_completion_request: None,
            selection: None,
            last_click: None,
            jump_label: None,
            search: None,
            lines_version: 0,
        };

        app.sync_header();
        if let Some(notice) = notice {
            app.notice(notice, MessageKind::Info);
        }
        if let Some(line) = opening_line {
            app.queue_line(line);
        }
        app
    }

    /// The block the scrollback opens with, as the settings, an extension and the reader have it.
    fn header(&self) -> crate::transcript::Header {
        use crate::transcript::Header;
        let quiet = self.settings.quiet_startup;
        match &self.header_override {
            Some(lines) => Header::Custom(lines.clone()),
            None if !quiet.shows_header() => Header::Quiet,
            None => Header::Startup {
                expanded: self.startup_expanded,
                resources: quiet.lists_resources().then(|| self.resources.clone()),
            },
        }
    }

    /// Bring the block the scrollback opens with in line with what it should show.
    fn sync_header(&mut self) {
        let header = self.header();
        self.transcript.set_header(header);
    }

    /// What the user settled in `/settings`, for the parts of the frame drawn elsewhere.
    pub fn settings(&self) -> &Preferences {
        &self.settings
    }

    /// Whether the two rows the spinner draws in are held open.
    pub fn reserves_activity_rows(&self) -> bool {
        match self.tui_mode {
            crate::TuiMode::Inline => self.worked,

            crate::TuiMode::Fullscreen => self.is_running(),
        }
    }

    /// The model as the footer names it.
    pub fn model_id(&self) -> &str {
        &self.model
    }

    pub fn set_model_label(&mut self, model: String) {
        self.model = model;
        self.routed = None;
    }

    /// The model a virtual model sent the latest response to.
    pub fn routed_model(&self) -> Option<&str> {
        self.routed.as_deref()
    }

    /// Note which model answered, when it is not the one selected.
    fn note_answered_by(&mut self, message: &micro_types::AssistantMessage) {
        if message.stop_reason == micro_types::StopReason::Error || message.model.is_empty() {
            return;
        }
        let answered = format!("{}/{}", message.provider, message.model);
        let selected = self.model.as_str();
        let same = answered == selected
            || message.model == selected
            || selected.ends_with(&format!("/{}", message.model));
        self.routed = (!same).then_some(answered);
    }

    /// Price the session against a different model's rates.
    pub fn set_price(&mut self, price: micro_models::ModelCost) {
        self.price = Some(price);
    }

    pub fn set_tui_mode(&mut self, mode: crate::TuiMode) {
        self.tui_mode = mode;
    }

    /// Remember which theme was asked for, so it is rebuilt the same way when the terminal changes.
    pub fn set_theme_setting(&mut self, setting: impl Into<String>) {
        self.settings.theme = setting.into();
    }

    /// Take a theme rebuilt from the terminal's colors, repainting only when it changed.
    pub fn refresh_theme(&mut self, theme: Theme) {
        if theme.for_color_depth(self.true_color) != self.theme {
            self.set_theme(theme);
        }
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme.for_color_depth(self.true_color);
        self.cache.shape = None;
        self.refresh_inspection_body();
    }

    pub fn set_thinking(&mut self, level: ThinkingLevel) {
        self.thinking = level;
    }

    /// Take in the levels the model in use can be asked for.
    pub fn set_thinking_levels(&mut self, levels: Vec<ThinkingLevel>) {
        self.thinking_levels = levels;
    }

    /// Whether the model in use can be asked to reason at all.
    pub fn supports_thinking(&self) -> bool {
        self.thinking_levels
            .iter()
            .any(|level| *level != ThinkingLevel::Off)
    }

    /// The colour reasoning effort is marked in, drawn on the input's rules.
    pub fn thinking_color(&self) -> Color {
        match self.thinking {
            ThinkingLevel::Off => self.theme.thinking_off,
            ThinkingLevel::Minimal => self.theme.thinking_low,
            ThinkingLevel::Low => self.theme.thinking_low,
            ThinkingLevel::Medium => self.theme.thinking_medium,
            ThinkingLevel::High => self.theme.thinking_high,
            ThinkingLevel::XHigh => self.theme.thinking_high,
            ThinkingLevel::Max | ThinkingLevel::Ultra => self.theme.thinking_high,
        }
    }

    /// How many images are riding with the next prompt.
    pub fn attachments(&self) -> usize {
        self.attachments.len()
    }

    /// The frame the next repaint will be laid out in. The transcript wraps to the same width
    /// until [`App::set_transcript_width`] says otherwise.
    pub fn set_frame(&mut self, width: usize, rows: u16) {
        self.width = width.max(1);
        self.transcript_width = self.width;
        self.rows = rows;
        self.refresh_inspection_body();
    }

    /// The columns the transcript's text wraps to, inside its padding.
    pub fn set_transcript_width(&mut self, width: usize) {
        self.transcript_width = width.max(1);
    }

    /// How many rows the transcript has to draw in.
    pub fn set_viewport(&mut self, rows: usize) {
        self.viewport = rows;
        self.clamp_scroll();
    }

    pub fn rows(&self) -> u16 {
        self.rows
    }

    pub fn scroll(&self) -> usize {
        self.scroll
    }

    pub fn lines(&self) -> &[Line<'static>] {
        &self.cache.rendered.lines
    }

    /// The conversation the terminal should keep, which the live region no longer needs.
    pub fn take_scrolled_out(&mut self) -> Vec<Line<'static>> {
        if self.turn.is_some() {
            return Vec::new();
        }
        let settled = self.cache.rendered.lines.len();
        if settled <= self.handed_over {
            return Vec::new();
        }
        let taken = self.cache.rendered.lines[self.handed_over..settled].to_vec();
        self.handed_over = settled;
        taken
    }

    pub fn forget_scrolled_out(&mut self) {
        self.handed_over = 0;
    }

    pub fn links(&self) -> &Links {
        &self.cache.rendered.links
    }

    pub fn pictures(&self) -> &Pictures {
        &self.cache.rendered.pictures
    }

    /// Say where the images go on the frame that has just been laid out.
    pub fn set_placements(&mut self, placements: Vec<Placement>) {
        self.placements = placements;
    }

    /// Where the images go on the frame that has just been laid out.
    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }

    pub fn replace_extension_commands(&mut self, commands: Vec<crate::menu::MenuItem>) {
        self.extension_commands = commands;
    }

    pub fn menu(&self) -> Option<&Menu> {
        self.menu.as_ref()
    }

    /// How many completions the menu may show at once.
    pub fn menu_rows(&self) -> usize {
        self.settings.autocomplete_max_items
    }

    pub fn picker(&self) -> Option<&Picker> {
        self.picker.as_ref()
    }

    /// The built-in editor's text as it stands right now.
    pub fn editor_text(&self) -> String {
        self.editor.text()
    }

    pub fn key_prompt(&self) -> Option<&KeyPrompt> {
        self.key_prompt.as_ref()
    }

    pub fn selection(&self) -> Option<&crate::render::selection::Selection> {
        self.selection.as_ref()
    }

    /// Put the selected text on the clipboard, once the frame it was read from has been laid out.
    pub fn copy_selection(&mut self, text: &str) {
        let Some(request) = self
            .selection
            .as_mut()
            .and_then(|selection| selection.copy_pending.take())
        else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let copied = clipboard::write_text(text);
        if request == crate::render::selection::CopyRequest::Asked {
            match copied {
                true => self.notice("Copied selection to clipboard", MessageKind::Info),
                false => self.notice("No clipboard on this system.", MessageKind::Error),
            }
        }
    }

    /// How many presses in a row have landed at this point, counting this one.
    fn count_click(&mut self, at: (u16, u16)) -> u8 {
        let now = std::time::Instant::now();
        let count = match self.last_click {
            Some((then, place, count))
                if place == at && now.duration_since(then) <= MULTI_CLICK_INTERVAL =>
            {
                count % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, at, count));
        count
    }

    /// Whether something is holding the keyboard.
    pub fn overlay_is_open(&self) -> bool {
        self.key_prompt.is_some()
            || self.picker.is_some()
            || self.fork_selector.is_some()
            || self.session_selector.is_some()
            || self.component_overlay.is_some()
            || self.inspection.is_some()
            || self.extension_editor.is_some()
    }

    pub fn is_running(&self) -> bool {
        self.turn.is_some()
    }

    pub fn is_interrupting(&self) -> bool {
        self.turn.as_ref().is_some_and(|turn| turn.interrupting)
    }

    pub fn elapsed(&self) -> Duration {
        self.turn
            .as_ref()
            .map(|turn| turn.started.elapsed())
            .unwrap_or_default()
    }

    /// What the activity line calls what is happening.
    pub fn activity(&self) -> String {
        match &self.working_message {
            Some(message) => message.clone(),
            None => self
                .turn
                .as_ref()
                .map(|turn| turn.label)
                .unwrap_or("working")
                .to_string(),
        }
    }

    /// Whether the activity line is drawn at all right now.
    pub fn working_visible(&self) -> bool {
        self.working_visible
    }

    pub fn indicator_frame(&self) -> &str {
        match &self.working_indicator {
            Some(indicator) if indicator.frames.is_empty() => "",
            Some(indicator) => {
                let interval = indicator.interval_ms.max(1) as u128;
                let index =
                    (self.elapsed().as_millis() / interval) as usize % indicator.frames.len();
                &indicator.frames[index]
            }
            None => crate::render::status::spinner_frame(self.tick),
        }
    }

    /// The label a folded reasoning block collapses to.
    pub fn hidden_thinking_label(&self) -> &str {
        self.hidden_thinking_label
            .as_deref()
            .unwrap_or("Thinking...")
    }

    /// Lines an extension asked shown above the input, each already cut to [`MAX_WIDGET_LINES`]
    /// with a note when it was.
    pub fn widgets_above(&self) -> Vec<Vec<String>> {
        self.widgets_for(WidgetPlacement::Above)
    }

    /// Lines an extension asked shown below the input, each already cut to [`MAX_WIDGET_LINES`]
    /// with a note when it was.
    pub fn widgets_below(&self) -> Vec<Vec<String>> {
        self.widgets_for(WidgetPlacement::Below)
    }

    fn widgets_for(&self, placement: WidgetPlacement) -> Vec<Vec<String>> {
        self.widgets
            .values()
            .filter(|widget| widget.placement == placement)
            .map(|widget| match widget.lines.len() > MAX_WIDGET_LINES {
                true => {
                    let mut shown: Vec<String> = widget.lines[..MAX_WIDGET_LINES].to_vec();
                    shown.push("... (widget truncated)".to_string());
                    shown
                }
                false => widget.lines.clone(),
            })
            .collect()
    }

    /// Whether an extension is listening to every key before the interface itself acts on it.
    pub fn wants_terminal_input(&self) -> bool {
        self.wants_terminal_input
    }

    /// A terminal title an extension asked for since this was last called.
    pub fn take_title_change(&mut self) -> Option<String> {
        self.title_change.take()
    }

    #[cfg(test)]
    pub fn header_override(&self) -> Option<&[String]> {
        self.header_override.as_deref()
    }

    pub fn footer_override(&self) -> Option<&[String]> {
        self.footer_override.as_deref()
    }

    pub fn component_overlay_id(&self) -> Option<&str> {
        self.component_overlay
            .as_ref()
            .map(|overlay| overlay.component_id.as_str())
    }

    /// The lines a `custom()` overlay is currently drawn with.
    pub fn component_overlay_lines(&self) -> Option<&[String]> {
        self.component_overlay
            .as_ref()
            .map(|overlay| overlay.lines.as_slice())
    }

    /// The hardware cursor requested by the open component, measured in its rendered lines.
    pub fn component_overlay_cursor(&self) -> Option<(usize, usize)> {
        self.component_overlay
            .as_ref()
            .and_then(|overlay| overlay.cursor)
    }

    pub fn inspection(&self) -> Option<Inspection<'_>> {
        self.inspection.as_ref().map(|overlay| {
            (
                overlay.title.as_str(),
                overlay.text.as_str(),
                overlay.items.as_slice(),
                overlay.body.as_slice(),
                overlay.selected,
                overlay.detail_open,
                overlay.scroll,
            )
        })
    }

    pub fn open_inspection(&mut self, title: String, text: String, items: Vec<InspectionItem>) {
        self.inspection = Some(InspectionOverlay {
            title,
            text,
            items,
            selected: 0,
            detail_open: false,
            scroll: 0,
            body: Vec::new(),
            body_width: 0,
            body_detail: None,
        });
        self.refresh_inspection_body();
    }

    /// Wrap the open inspection's scrollable text once, rather than once per frame.
    fn refresh_inspection_body(&mut self) {
        let Some(overlay) = self.inspection.as_mut() else {
            return;
        };
        let detail = overlay.detail_open.then_some(overlay.selected);
        if overlay.body_width == self.width && overlay.body_detail == detail {
            return;
        }
        let text = match detail {
            Some(selected) => overlay
                .items
                .get(selected)
                .map(|item| item.detail.as_str())
                .unwrap_or_default(),
            None => overlay.text.as_str(),
        };
        let style = self.theme.body();
        overlay.body.clear();
        for source in text.lines() {
            overlay.body.extend(crate::wrap::wrap_spans(
                &[Span::styled(source.to_string(), style)],
                self.width,
                2,
            ));
        }
        overlay.body_width = self.width;
        overlay.body_detail = detail;
    }

    /// Redraw the open `custom()` overlay with what its component looked like after handling a key.
    pub fn set_component_overlay_lines(&mut self, component_id: &str, lines: Vec<String>) {
        if let Some(overlay) = self.component_overlay.as_mut() {
            if overlay.component_id == component_id {
                (overlay.lines, overlay.cursor) = strip_cursor_marker(lines);
            }
        }
    }

    /// The component id `setEditorComponent` replaced the built-in editor with.
    pub fn editor_component_id(&self) -> Option<&str> {
        self.editor_component
            .as_ref()
            .map(|component| component.component_id.as_str())
    }

    /// What the editor's replacement is currently drawn with.
    pub fn editor_component_lines(&self) -> &[String] {
        self.editor_component
            .as_ref()
            .map(|component| component.lines.as_slice())
            .unwrap_or_default()
    }

    /// The hardware cursor requested by the editor replacement, measured in its rendered lines.
    pub fn editor_component_cursor(&self) -> Option<(usize, usize)> {
        self.editor_component
            .as_ref()
            .and_then(|component| component.cursor)
    }

    /// Redraw the editor's replacement with what it looked like after handling a key.
    pub fn set_editor_component_lines(&mut self, component_id: &str, lines: Vec<String>) {
        if let Some(component) = self.editor_component.as_mut() {
            if component.component_id == component_id {
                (component.lines, component.cursor) = strip_cursor_marker(lines);
            }
        }
    }

    /// The title an extension's `editor()` opened with, so `render::overlay` can label the dialog.
    pub fn extension_editor_title(&self) -> Option<&str> {
        self.extension_editor
            .as_ref()
            .map(|overlay| overlay.title.as_str())
    }

    /// The editor an extension's `editor()` is currently driving, so `render::overlay` can draw it.
    pub fn extension_editor(&self) -> Option<&Editor> {
        self.extension_editor
            .as_ref()
            .map(|overlay| &overlay.editor)
    }

    /// Prompts waiting to be sent, with the state that made each wait.
    pub fn queued_messages(&self) -> Vec<QueuedMessage> {
        self.pending.iter().cloned().collect()
    }

    pub fn is_compacting(&self) -> bool {
        self.compacting
    }

    /// Start showing compaction progress while keeping the editor available for queued messages.
    pub fn begin_compaction(&mut self) {
        self.compacting = true;
        self.busy("compacting context");
    }

    /// Stop showing compaction progress.
    pub fn finish_compaction(&mut self) {
        self.compacting = false;
        self.idle();
    }

    /// The count of prompts waiting to be sent.
    pub fn queued(&self) -> usize {
        self.pending.len()
    }

    /// State a command needs to know about the conversation it runs against.
    pub fn conversation_state(&self) -> ConversationState {
        ConversationState {
            message_count: self.transcript.conversation_len(),
            usage: self.transcript.total_usage(),
        }
    }

    /// Say that something is happening, so the activity line has a word for it.
    pub fn busy(&mut self, label: &'static str) {
        self.worked = true;
        self.turn = Some(Turn {
            label,
            started: Instant::now(),
            interrupting: false,
        });
    }

    pub fn idle(&mut self) {
        self.turn = None;
    }

    /// Put a line of the interface's own into the conversation.
    pub fn notice(&mut self, text: impl Into<String>, kind: MessageKind) {
        if matches!(kind, MessageKind::Warning) && !self.settings.warnings {
            return;
        }
        let level = match kind {
            MessageKind::Info => NoticeLevel::Info,
            MessageKind::Warning => NoticeLevel::Warning,
            MessageKind::Error => NoticeLevel::Error,
        };
        self.transcript.push_notice(text, level);
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.notice(text, MessageKind::Warning);
    }

    pub fn open_picker(&mut self, choices: micro_commands::Picker) {
        self.picker = Some(Picker::new(choices));
    }

    /// Offer the conversation's prompts to branch a new session from.
    pub fn open_fork_selector(&mut self, points: Vec<micro_commands::ForkPoint>) {
        self.fork_selector = Some(ForkSelector::new(points));
    }

    pub fn fork_selector(&self) -> Option<&ForkSelector> {
        self.fork_selector.as_ref()
    }

    /// Offer the recorded sessions to continue, or bring the open selector up to date with them.
    pub fn open_session_selector(&mut self, choices: micro_commands::SessionChoices) {
        match self.session_selector.as_mut() {
            Some(open) => open.update(choices),
            None => self.session_selector = Some(SessionSelector::new(choices)),
        }
    }

    pub fn session_selector(&self) -> Option<&SessionSelector> {
        self.session_selector.as_ref()
    }

    /// Whether the overlay is one of the lists drawn straight onto the screen.
    pub fn list_is_open(&self) -> bool {
        self.picker.is_some() || self.fork_selector.is_some() || self.session_selector.is_some()
    }

    /// The open list, for whoever is keeping it up to date.
    pub fn picker_mut(&mut self) -> Option<&mut Picker> {
        self.picker.as_mut()
    }

    /// What the persisted ledger says the complete session has cost so far.
    pub fn session_cost(&self) -> Option<f64> {
        self.session_cost
    }

    pub fn set_session_observability(
        &mut self,
        observed: Option<(Option<f64>, micro_types::Usage, micro_types::Usage)>,
    ) {
        if let Some((cost, total, last)) = observed {
            self.session_cost = cost;
            self.session_usage = Some((total, last));
        }
    }

    pub fn total_usage(&self) -> micro_types::Usage {
        self.session_usage
            .map(|(total, _)| total)
            .unwrap_or_else(|| self.transcript.total_usage())
    }

    pub fn last_usage(&self) -> micro_types::Usage {
        self.session_usage
            .map(|(_, last)| last)
            .unwrap_or_else(|| self.transcript.last_usage())
    }

    /// The branch the workspace is on, once the background probe has finished.
    pub fn branch(&self) -> Option<&str> {
        self.branch.as_deref()
    }

    /// Receive the workspace branch from the background git probe without blocking.
    pub fn poll_branch(&mut self) -> bool {
        let Some(rx) = self.branch_rx.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Ok(branch) => {
                self.branch = branch;
                self.branch_rx = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.branch_rx = None;
                false
            }
        }
    }

    pub fn footer_provider(&self) -> Option<&str> {
        let provider = self.provider.trim();
        (!provider.is_empty()).then_some(provider)
    }

    /// The tools a deactivated extension provided, taken once so they are removed once.
    pub fn take_retired_tools(&mut self) -> Vec<String> {
        std::mem::take(&mut self.retired_tools)
    }

    /// Ask for a credential.
    pub fn open_key_prompt(&mut self, provider: String, env_names: Vec<String>) {
        self.key_prompt = Some(KeyPrompt {
            provider,
            env_names,
            key: String::new(),
            done: false,
            masked: true,
        });
    }

    /// Ask the user something in words, and show what they type.
    pub fn open_input(&mut self, question: String, placeholder: Option<String>) {
        self.key_prompt = Some(KeyPrompt {
            provider: question,
            env_names: placeholder.into_iter().collect(),
            key: String::new(),
            done: false,
            masked: false,
        });
    }

    /// Close the prompt without taking what was typed.
    pub fn dismiss_key_prompt(&mut self) {
        self.key_prompt = None;
    }

    /// The credential, once the user has finished typing it.
    pub fn take_key_prompt(&mut self) -> Option<(String, String)> {
        let finished = self
            .key_prompt
            .as_ref()
            .is_some_and(|prompt| prompt.done && !prompt.is_empty());
        match finished {
            false => None,
            true => self
                .key_prompt
                .take()
                .map(|prompt| (prompt.provider, prompt.key)),
        }
    }

    /// The next prompt to send, if one has been submitted.
    pub fn take_submission(&mut self) -> Option<String> {
        if let Some(line) = self.injected.pop_front() {
            return Some(line);
        }
        if !self.settings.steer_all_at_once || self.pending.len() < 2 {
            return self.pending.pop_front().map(|message| message.text);
        }
        let all: Vec<String> = self.pending.drain(..).map(|message| message.text).collect();
        Some(all.join("\n\n"))
    }

    /// Send a line as though the user had typed it.
    pub fn queue_line(&mut self, line: impl Into<String>) {
        self.injected.push_back(line.into());
    }

    /// Queue a line after the active turn, as though it was entered with the follow-up shortcut.
    pub fn queue_follow_up_line(&mut self, line: impl Into<String>) -> Outcome {
        let line = line.into();
        if line.trim().is_empty() {
            return Outcome::Handled;
        }
        self.pending.push_back(QueuedMessage {
            text: line,
            kind: QueueKind::FollowUp,
        });
        match self.settings.follow_up_interrupts && self.is_running() && !self.compacting {
            true => self.interrupt(),
            false => Outcome::Handled,
        }
    }

    /// Record a command the user ran themselves.
    pub fn push_bash(&mut self, command: &str, shared: bool) {
        self.transcript.push_bash(command, shared);
    }

    /// Take a submitted line and make the message the agent will be given.
    pub fn begin_turn(&mut self, line: &str) -> Message {
        self.transcript.push_user(line);
        let attached = std::mem::take(&mut self.attachments);
        for block in &attached {
            if let ContentBlock::Image { data, mime_type } = block {
                self.transcript.push_image(data.clone(), mime_type.clone());
            }
        }
        self.editor.remember(line);
        self.busy("thinking");

        let mut content = attached;
        content.push(ContentBlock::text(line));
        Message::User {
            content,
            timestamp: micro_types::now_ms(),
        }
    }

    /// The turn is over, however it ended.
    pub fn finish_turn(&mut self, aborted: bool) {
        self.transcript.close();
        self.turn = None;
        if aborted {
            self.notice("Interrupted", MessageKind::Info);
        }
    }

    /// Take in something the agent reported.
    pub fn apply_event(&mut self, event: AgentEvent) {
        let answers_before = self.answers;
        self.transcript.apply(&event);
        if let AgentEvent::MessageEnd { message } = &event {
            if let micro_types::Message::Assistant(assistant) = message {
                self.note_answered_by(assistant);
            }
            self.answers = self.answers.saturating_add(1);
            self.report_cache_miss(answers_before);
        }
    }

    /// A turn that wrote the cache without reading any of it paid twice for a context it already
    /// had.
    fn report_cache_miss(&mut self, answers_before: usize) {
        if !self.settings.cache_miss_notices || answers_before == 0 {
            return;
        }
        let usage = self.transcript.last_usage();
        if usage.cache_write == 0 || usage.cache_read > 0 {
            return;
        }
        self.warn(format!(
            "Cache miss: {} tokens were written to the cache again",
            usage.cache_write
        ));
    }

    /// Take in what the host did with a command.
    pub fn apply_result(&mut self, applied: Applied) {
        match applied {
            Applied::RunGrantedCommand { command } => self.queue_line(format!("!{command}")),
            Applied::Nothing => {}

            Applied::Model { .. } | Applied::SystemPrompt { .. } => {}
            Applied::Note { text, kind } => self.notice(text, kind),
            Applied::Conversation {
                messages,
                note,
                draft,
                ..
            } => {
                self.transcript = Transcript::from_messages(&messages);
                // What the session has cost is read again for the conversation now showing.
                self.session_cost = None;
                self.session_usage = None;
                if let Some(draft) = draft {
                    self.editor.set_text(&draft);
                }
                self.transcript
                    .set_self_framed_tools(self.self_framed_tools.clone());
                self.sync_header();
                self.cache.shape = None;
                self.focus = None;

                self.scroll = 0;
                if let Some(note) = note {
                    self.notice(note, MessageKind::Info);
                }
            }
        }
    }

    /// Put the last answer on the system clipboard.
    pub fn copy_last_answer(&mut self) {
        let Some(answer) = self.transcript.last_answer() else {
            self.notice("No agent messages to copy yet.", MessageKind::Error);
            return;
        };
        match clipboard::write_text(&answer) {
            true => self.notice("Copied last agent message to clipboard", MessageKind::Info),
            false => self.notice("No clipboard on this system.", MessageKind::Error),
        }
    }

    /// Write the conversation to a file beside the workspace.
    pub fn export(&mut self, path: Option<&str>) {
        let default = format!("micro-conversation-{}.md", micro_types::now_ms() / 1000);
        let target = self.workspace.join(path.unwrap_or(&default));

        let mut out = String::new();
        for entry in self.transcript.entries() {
            match entry {
                crate::transcript::Entry::User(text) => {
                    out.push_str(&format!("## Prompt\n\n{text}\n\n"))
                }
                crate::transcript::Entry::Bash { command, .. } => {
                    out.push_str(&format!("## Command\n\n```\n$ {command}\n```\n\n"))
                }
                crate::transcript::Entry::Assistant(assistant) => {
                    if !assistant.text.trim().is_empty() {
                        out.push_str(&format!("## Answer\n\n{}\n\n", assistant.text));
                    }
                }
                crate::transcript::Entry::Tool(tool) => out.push_str(&format!(
                    "### Tool: {}\n\n```\n{}\n```\n\n",
                    tool.name,
                    tool.output.as_deref().unwrap_or("(still running)")
                )),
                crate::transcript::Entry::Compaction { summary, .. } => {
                    out.push_str(&format!("## Compacted\n\n{summary}\n\n"))
                }
                crate::transcript::Entry::Image { mime_type, .. } => {
                    out.push_str(&format!("_({mime_type} attached)_\n\n"))
                }
                crate::transcript::Entry::Header(_) | crate::transcript::Entry::Notice { .. } => {}
                crate::transcript::Entry::Custom { label, lines } => {
                    out.push_str(&format!("## {label}\n\n{}\n\n", lines.join("\n")))
                }
            }
        }

        match std::fs::write(&target, out) {
            Ok(()) => self.notice(
                format!("Exported to {}", target.display()),
                MessageKind::Info,
            ),
            Err(error) => self.notice(
                format!("Could not export the conversation: {error}"),
                MessageKind::Error,
            ),
        }
    }

    /// Wrap the transcript for the frame about to be drawn, reusing the last frame's rows when
    /// nothing that affects them has changed.
    pub fn refresh_lines(&mut self) {
        self.sync_header();
        let shape = Shape {
            width: self.transcript_width,
            show_thinking: self.show_thinking,
            focus: self.focus,
        };

        let from = match self.cache.shape == Some(shape) {
            true => self.transcript.dirty_from().min(self.cache.starts.len()),
            false => 0,
        };
        if self.cache.shape == Some(shape) && from >= self.transcript.entries().len() {
            self.transcript.settled();
            return;
        }

        let was = self.cache.rendered.lines.len();

        let kept_rows = self
            .cache
            .starts
            .get(from)
            .copied()
            .unwrap_or(self.cache.rendered.lines.len());
        let kept_links = self
            .cache
            .links_from
            .get(from)
            .copied()
            .unwrap_or(self.cache.rendered.links.len());
        let kept_pictures = self
            .cache
            .pictures_from
            .get(from)
            .copied()
            .unwrap_or(self.cache.rendered.pictures.len());
        let mut rendered = match from {
            0 => Rendered {
                lines: Vec::new(),
                links: match self.hyperlinks {
                    true => Links::new(),
                    false => Links::disabled(),
                },
                pictures: Pictures::new(self.images)
                    .sized(
                        self.settings.image_width_cells as usize,
                        self.settings.auto_resize_images,
                    )
                    .indented(self.settings.output_pad as usize),
            },
            _ => {
                let mut kept = std::mem::take(&mut self.cache.rendered);
                kept.lines.truncate(kept_rows);
                kept.links.truncate(kept_links);
                kept.pictures.truncate(kept_pictures);
                kept
            }
        };
        self.cache.starts.truncate(from);
        self.cache.links_from.truncate(from);
        self.cache.pictures_from.truncate(from);

        crate::render::transcript::append(
            &self.transcript,
            &self.theme,
            &Display {
                width: self.transcript_width,
                show_thinking: self.show_thinking,
                focus: self.focus,
                from,
                hyperlinks: self.hyperlinks,
                images: self.images,
                image_width: self.settings.image_width_cells as usize,
                resize_images: self.settings.auto_resize_images,
                mermaid: self.settings.mermaid,
                hidden_thinking_label: std::borrow::Cow::Owned(
                    self.hidden_thinking_label().to_string(),
                ),
                workspace: self.workspace.clone(),
                pad: self.settings.output_pad as usize,
            },
            &mut rendered,
            &mut self.cache.starts,
        );

        while self.cache.links_from.len() < self.cache.starts.len() {
            self.cache.links_from.push(rendered.links.len());
            self.cache.pictures_from.push(rendered.pictures.len());
        }

        let grew = rendered.lines.len().saturating_sub(was);
        self.lines_version += 1;
        self.cache.shape = Some(shape);
        self.cache.rendered = rendered;
        if self.scroll > 0 {
            self.scroll += grew;
        }
        self.transcript.settled();
        self.clamp_scroll();
    }
}

/// How soon a press must follow the last at the same place to count toward a double or triple
/// click.
const MULTI_CLICK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

/// What a reasoning level is called where a user reads it.
pub fn thinking_name(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Off => "off",
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::XHigh => "xhigh",
        ThinkingLevel::Max => "max",
        ThinkingLevel::Ultra => "ultra",
    }
}

/// A byte count as a person would write it.
pub(crate) fn human_size(bytes: usize) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.0} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}
