//! Runs micro agents for threads.
//!
//! Each thread owns one micro session. The session lives on a tokio runtime
//! shared by the whole app, because micro's providers and tools are built on
//! tokio. The thread talks to it through two channels: [`Command`]s go in,
//! [`EngineEvent`]s come out. Questions micro asks the user (project trust,
//! sandbox access, extension prompts) come out as [`Question`]s that the
//! interface answers.

mod approval;
mod checkpoint;
mod history;
pub(crate) use approval::{ApprovalActivity, ApprovalRequest, ApprovalStatus};
mod questionnaire;
pub(crate) use questionnaire::Questionnaire;

pub(crate) use checkpoint::TurnCheckpoint;
pub(crate) use history::{History, HistoryItem, ModelSelection, TimelineMarker, TurnHistory};

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicI64, Ordering::Relaxed},
        Arc, OnceLock,
    },
};

use crate::store::Access;
use anyhow::{Context as _, Result};
use gpui::{App, Global};
use micro_agent::{Agent, ModelSwap};
use micro_commands::{
    Applied, CommandOutcome, Commands as _, ConversationState, UiAsker, UiRequest,
};
use micro_models::{Catalog, ModelDef};
use micro_runtime::attachments::Attachment;
use micro_runtime::{
    browser_tool::{BrowserChannel, BrowserRequest},
    commands::CliCommands,
};
use micro_runtime::{extensions, model_registry, remote, runtime, sandbox};
use micro_session::{Session, SessionStore};
use micro_types::{
    AgentEvent, CompactionActivity, CompactionReason, CompactionStatus, ContentBlock, Message,
    ThinkingLevel,
};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot, Mutex};

/// The tokio runtime micro runs on, kept alive for the life of the app.
struct EngineRuntime {
    handle: tokio::runtime::Handle,
    _runtime: tokio::runtime::Runtime,
    sessions: SessionStore,
}

impl Global for EngineRuntime {}

static HOSTS: std::sync::OnceLock<Arc<micro_runtime::host_pool::HostPool>> =
    std::sync::OnceLock::new();

/// The extension hosts every thread of the app shares.
pub(crate) fn hosts() -> Option<&'static Arc<micro_runtime::host_pool::HostPool>> {
    HOSTS.get()
}

/// Drain closing session handles and shut down pooled extension hosts within a bounded timeout.
pub async fn shutdown_all(
    handle: tokio::runtime::Handle,
    closing: Vec<tokio::task::JoinHandle<()>>,
) {
    let hosts = HOSTS.get().cloned();
    let drain = handle.spawn(async move {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async move {
            let mut join_set = tokio::task::JoinSet::new();
            for task in closing {
                join_set.spawn(async move {
                    let _ = task.await;
                });
            }
            if let Some(pool) = hosts {
                for pooled in pool.hosts().await {
                    join_set.spawn(async move {
                        pooled.host.shutdown("app_quit").await;
                    });
                }
            }
            while join_set.join_next().await.is_some() {}
        })
        .await;
    });
    let _ = drain.await;
}

pub fn init(sessions: SessionStore, cx: &mut App) {
    let _ = HOSTS.set(micro_runtime::host_pool::HostPool::new("gui"));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .thread_name("micro")
        .enable_all()
        .build()
        .expect("failed to start the tokio runtime");
    let handle = runtime.handle().clone();
    crate::tokio_bridge::init_from_handle(cx, handle.clone());
    cx.set_global(EngineRuntime {
        handle,
        _runtime: runtime,
        sessions,
    });
}

pub fn handle(cx: &App) -> tokio::runtime::Handle {
    cx.global::<EngineRuntime>().handle.clone()
}

pub fn session_store(cx: &App) -> &SessionStore {
    &cx.global::<EngineRuntime>().sessions
}

/// What the user sends the agent: text, images, and file attachments.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub images: Vec<Attachment>,
    pub files: Vec<micro_types::FileAttachment>,
}

impl Prompt {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
            files: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.images.is_empty() && self.files.is_empty()
    }

    /// The user message the agent is given, preserving file order.
    pub fn into_message(self) -> Message {
        self.into_message_at(next_prompt_timestamp())
    }

    fn into_message_at(self, timestamp: i64) -> Message {
        let mut content: Vec<ContentBlock> = self
            .images
            .into_iter()
            .map(|image| ContentBlock::Image {
                data: image.data,
                mime_type: image.mime_type,
            })
            .collect();
        let text = self.text.trim();
        if !text.is_empty() || (content.is_empty() && self.files.is_empty()) {
            content.push(ContentBlock::text(text));
        }
        content.extend(
            self.files
                .into_iter()
                .map(|attachment| ContentBlock::File { attachment }),
        );
        Message::User { content, timestamp }
    }

    /// The prompt a queued message carried, including attachments.
    fn from_message(message: &Message) -> Self {
        let images = message
            .content()
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Image { data, mime_type } => Some(Attachment {
                    mime_type: mime_type.clone(),
                    data: data.clone(),
                }),
                _ => None,
            })
            .collect();
        let files = message
            .content()
            .iter()
            .filter_map(|block| match block {
                ContentBlock::File { attachment } => Some(attachment.clone()),
                _ => None,
            })
            .collect();
        Self {
            text: message_text(message),
            images,
            files,
        }
    }
}

/// Keep acknowledgement unambiguous when multiple prompts are sent within one millisecond.
fn next_prompt_timestamp() -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = micro_types::now_ms();
    let previous = LAST
        .try_update(Relaxed, Relaxed, |last| Some(now.max(last + 1)))
        .unwrap();
    now.max(previous + 1)
}

#[derive(Clone, Debug)]
pub(crate) struct SteeringMessage {
    pub timestamp: i64,
    pub prompt: Prompt,
}

impl SteeringMessage {
    pub(crate) fn new(prompt: Prompt) -> Self {
        Self {
            timestamp: next_prompt_timestamp(),
            prompt,
        }
    }

    pub(crate) fn into_message(self) -> Message {
        self.prompt.into_message_at(self.timestamp)
    }

    fn from_message(message: &Message) -> Option<Self> {
        let Message::User { timestamp, .. } = message else {
            return None;
        };
        Some(Self {
            timestamp: *timestamp,
            prompt: Prompt::from_message(message),
        })
    }
}

/// What a thread asks of its session.
#[derive(Debug)]
pub enum Command {
    /// Start a turn with this prompt, or queue it as a follow-up while one runs.
    Prompt(Prompt),
    /// Tell the running turn this before its next model call.
    Steer {
        message: SteeringMessage,
        turn: u64,
    },
    /// Abandon the running turn.
    Stop,
    EditFrom(String),
    SetModel {
        provider: String,
        id: String,
        thinking: Option<ThinkingLevel>,
    },
    SetThinking(ThinkingLevel),
    /// Run one of micro's slash commands, a skill, or an extension command.
    Slash(String),
}

/// Where a session is opened, and which saved session it carries on.
#[derive(Clone, Debug)]
pub struct SessionConfig {
    pub cwd: PathBuf,
    pub resume: Option<String>,
    pub model: Option<(String, String)>,
    pub thinking: Option<ThinkingLevel>,
    /// The sandbox policy to run under, as micro's `--sandbox` takes it;
    /// micro's own settings decide when `None`.
    pub sandbox: Option<String>,
    pub device_access: micro_device::device::DeviceAccess,
}

/// Where a slash command comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandSource {
    Micro,
    Skill,
    Prompt,
    Extension,
}

/// A command the composer offers after `/`.
#[derive(Clone, Debug, PartialEq)]
pub struct SlashCommand {
    pub name: String,
    /// How the argument reads, such as `[index]`, when it takes one.
    pub argument: Option<String>,
    pub description: String,
    pub source: CommandSource,
}

/// A list micro offers to choose from, such as `/resume` or `/model`.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub title: String,
    pub hint: Option<String>,
    pub items: Vec<ChoiceItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChoiceItem {
    pub label: String,
    pub detail: String,
    /// The command line that choosing this item runs.
    pub command: String,
    pub current: bool,
}

/// Facts about a session that the interface shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub id: String,
    pub provider: String,
    pub model_id: String,
    pub model_name: String,
    pub context_window: u32,
    pub thinking: ThinkingLevel,
    pub thinking_levels: Vec<ThinkingLevel>,
    /// The sandbox policy commands run under, as micro names it.
    pub sandbox: String,
    pub commands: Vec<SlashCommand>,
}

/// Something micro asks the user, with the way back for the answer.
pub struct Question {
    pub method: String,
    pub title: String,
    pub detail: Option<String>,
    pub options: Vec<String>,
    pub(crate) questionnaire: Option<Questionnaire>,
    request: UiRequest,
}

impl Question {
    pub(crate) fn is_pending(&self) -> bool {
        self.request.is_pending()
    }

    pub(crate) fn submit_questionnaire(mut self) {
        if let Some(answer) = self
            .questionnaire
            .as_ref()
            .and_then(Questionnaire::submission)
        {
            self.request.answer(answer);
        }
    }

    /// Answer with one of the offered options.
    pub fn choose(mut self, option: &str) {
        let answer = match self.method.as_str() {
            "confirm" => json!({ "confirmed": option == "yes" }),
            _ => json!({ "value": option }),
        };
        self.request.answer(answer);
    }

    /// Answer a free-text question.
    pub fn reply(mut self, text: String) {
        self.request.answer(json!({ "value": text }));
    }

    pub fn cancel(mut self) {
        self.request.cancel();
    }

    /// Answer a request that needs no decision from the user.
    fn acknowledge(mut self, answer: Value) {
        self.request.answer(answer);
    }
}

impl std::fmt::Debug for Question {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Question")
            .field("method", &self.method)
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct ExtensionDrawing {
    pub method: String,
    pub owner: Option<String>,
    pub key: String,
    pub detail: Option<String>,
    pub lines: Vec<String>,
}

/// What a session reports back to its thread.
#[derive(Debug)]
pub enum EngineEvent {
    /// The session is ready. `history` is what a resumed session already said.
    Ready {
        info: SessionInfo,
        history: History,
        saved: bool,
    },
    Agent(AgentEvent),
    Question(Question),
    SandboxApproval(ApprovalRequest),
    BrowserRequest(BrowserRequest),
    ExtensionDrawing(ExtensionDrawing),
    PackageThemes(Vec<PathBuf>),
    SelectTheme(String),
    /// micro said something outside the conversation.
    Notice(String),
    /// An extension asked for this to be sent as the user's next prompt.
    ExtensionPrompt(String),
    /// A command offers a list to choose from.
    Choose(Choice),
    /// A command changed the active conversation or branch.
    Reloaded {
        history: History,
        session_id: Option<String>,
    },
    TurnHistory(history::TurnHistory),
    EditReady(Prompt),
    EditFailed(String),
    Compaction(CompactionActivity),
    Activity(TimelineMarker),
    /// A recalled prompt to put in the composer.
    Draft(String),
    /// What the session has cost so far, when every charge in it is priced.
    Cost(Option<f64>),
    /// The running turn ended, finished or stopped.
    TurnStarted(u64),
    TurnFinished {
        interrupted: bool,
        seconds: u64,
        pending: Vec<SteeringMessage>,
    },
    SteeringDeferred(SteeringMessage),
    PromptDeferred(Prompt),
    ModelChanged(SessionInfo),
    ThinkingChanged(SessionInfo),
    ModelSelected {
        requested: (String, String),
        info: SessionInfo,
        error: Option<String>,
    },
    CommandsChanged(Vec<SlashCommand>),
    /// The session could not start, or stopped working.
    Failed(String),
}

/// The thread's end of a running session. Dropping it closes the command
/// channel, which lets the session finish writing its log and shut its
/// extensions down before it ends.
pub struct SessionHandle {
    commands: mpsc::UnboundedSender<Command>,
    shutdown: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl SessionHandle {
    #[cfg(test)]
    pub(super) fn command_channel(
        handle: &tokio::runtime::Handle,
    ) -> (Self, mpsc::UnboundedReceiver<Command>) {
        let (commands, receiver) = mpsc::unbounded_channel();
        let (shutdown, _) = oneshot::channel();
        (
            Self {
                commands,
                shutdown,
                task: handle.spawn(async {}),
            },
            receiver,
        )
    }

    pub fn send(&self, command: Command) {
        let _ = self.try_send(command);
    }

    pub fn try_send(&self, command: Command) -> Result<(), Command> {
        self.commands.send(command).map_err(|error| error.0)
    }

    pub(super) fn shut_down(self) -> tokio::task::JoinHandle<()> {
        drop(self.commands);
        drop(self.shutdown);
        self.task
    }
}

/// Start a session on the engine runtime.
pub fn start(
    config: SessionConfig,
    events: async_channel::Sender<EngineEvent>,
    previous: Option<tokio::task::JoinHandle<()>>,
    cx: &App,
) -> SessionHandle {
    let (commands, receiver) = mpsc::unbounded_channel();
    let (shutdown, closing) = oneshot::channel();
    let sessions = session_store(cx).clone();
    let task = handle(cx).spawn(async move {
        if let Some(previous) = previous {
            let _ = previous.await;
        }
        if receiver.is_closed() && receiver.is_empty() {
            return;
        }
        if let Err(error) = run_session(config, sessions, receiver, closing, events.clone()).await {
            let _ = events.send(EngineEvent::Failed(format!("{error:#}"))).await;
        }
    });
    SessionHandle {
        commands,
        shutdown,
        task,
    }
}

/// A model the user can switch a thread to.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelChoice {
    pub provider: String,
    /// The provider's name as shown to a person, e.g. "OpenRouter".
    pub provider_name: String,
    pub id: String,
    pub name: String,
    /// Tokens the model reads at most in one request.
    pub context_window: u32,
    /// Reasoning levels this model accepts.
    pub levels: Vec<ThinkingLevel>,
}

impl From<&micro_models::ModelDef> for ModelChoice {
    fn from(model: &micro_models::ModelDef) -> Self {
        Self {
            provider: model.provider.clone(),
            provider_name: micro_auth::provider_entry(&model.provider)
                .map(|entry| entry.name.clone())
                .unwrap_or_else(|| model.provider.clone()),
            id: model.id.clone(),
            name: model.name.clone(),
            context_window: model.context_window,
            levels: model.thinking_levels(),
        }
    }
}

/// The resolved composer model before a thread needs a running agent.
#[derive(Clone, Debug)]
pub(super) struct DraftModel {
    pub provider: String,
    pub id: String,
    pub name: String,
    pub levels: Vec<ThinkingLevel>,
}

fn model_selection(
    settings: &micro_config::Settings,
    selected: Option<&(String, String)>,
    thinking: Option<ThinkingLevel>,
) -> runtime::Selection {
    runtime::Selection {
        resources: runtime::Resources::default(),
        model: selected
            .map(|(provider, id)| format!("{provider}/{id}"))
            .or_else(|| settings.model.clone()),
        model_origin: match selected {
            Some(_) => runtime::ModelOrigin::Held,
            None => runtime::ModelOrigin::Configured,
        },
        provider: selected
            .map(|(provider, _)| provider.clone())
            .or_else(|| settings.provider.clone()),
        thinking: thinking.unwrap_or(settings.thinking),
        tools: Vec::new(),
        exclude_tools: Vec::new(),
    }
}

fn draft_model(catalog: &Catalog, selection: &runtime::Selection) -> Option<DraftModel> {
    let auth = micro_auth::AuthStore::open().ok();
    let explicit = selection.model.is_some();
    let is_available = |provider: &str| {
        auth.as_ref()
            .is_none_or(|store| store.status_of(provider).is_authenticated())
    };
    if let Ok(model) = runtime::pick_model(catalog, selection)
        && (explicit || is_available(&model.provider))
    {
        return Some(DraftModel {
            levels: model.thinking_levels(),
            provider: model.provider,
            id: model.id,
            name: model.name,
        });
    }
    // If the configured default (or first catalog model) belongs to a provider that is not
    // signed in, fall back to the first signed-in chat model in provider priority order.
    let store = auth.as_ref()?;
    let mut signed_in = std::collections::HashMap::new();
    let provider_order = micro_auth::providers();
    let mut candidates: Vec<_> = catalog
        .models()
        .iter()
        .filter(|model| {
            model.kind() == micro_models::ModelType::Chat
                && !model.output.contains(&micro_models::Modality::Image)
                && *signed_in
                    .entry(model.provider.as_str())
                    .or_insert_with(|| store.status_of(&model.provider).is_authenticated())
        })
        .collect();
    candidates.sort_by_key(|model| {
        provider_order
            .iter()
            .position(|provider| *provider == model.provider)
            .unwrap_or(usize::MAX)
    });
    let model = candidates.into_iter().next()?;
    Some(DraftModel {
        levels: model.thinking_levels(),
        provider: model.provider.clone(),
        id: model.id.clone(),
        name: model.name.clone(),
    })
}

/// Resolve the thread defaults shown in Settings with the same model selection as a new session.
pub(super) async fn default_model_for_settings(
    provider: Option<String>,
    model: Option<String>,
) -> Option<DraftModel> {
    let settings = micro_config::Settings {
        provider,
        model,
        ..Default::default()
    };
    draft_model(
        &full_catalog().await,
        &model_selection(&settings, None, None),
    )
}

pub(super) struct DraftMetadata {
    pub model: Option<DraftModel>,
    pub default_thinking: ThinkingLevel,
    pub access: Option<Access>,
}

pub(super) fn draft_model_metadata(
    selected: Option<&(String, String)>,
    cwd: &Path,
) -> DraftMetadata {
    let settings = settings();
    let access = draft_access(cwd, &settings);
    let selection = model_selection(&settings, selected, None);
    let cached_model = micro_auth::default_path().ok().and_then(|path| {
        let cache = CATALOG.lock().ok()?;
        let cached = cache
            .as_ref()
            .filter(|cached| cached.matches(&path, settings.live_models))?;
        Some(draft_model(&cached.catalog, &selection))
    });
    let model = cached_model
        .unwrap_or_else(|| {
            let local = Catalog::load().unwrap_or_else(|_| Catalog::bundled());
            draft_model(&local, &selection)
        })
        .or_else(|| {
            selected?;
            let written = selection.model.as_deref()?;
            let (provider, id) = written
                .split_once('/')
                .or_else(|| Some((selection.provider.as_deref()?, written)))?;
            Some(DraftModel {
                provider: provider.to_owned(),
                id: id.to_owned(),
                name: id.to_owned(),
                levels: Vec::new(),
            })
        });
    DraftMetadata {
        model,
        default_thinking: selection.thinking,
        access,
    }
}

fn draft_access(cwd: &Path, settings: &micro_config::Settings) -> Option<Access> {
    let root = runtime::workspace(cwd).ok()?;
    let trusted = draft_trust(&root, settings);
    let policy = |trusted| sandbox::policy(None, &root, trusted, settings).ok();
    let policy = match trusted {
        Some(trusted) => policy(trusted)?,
        None => {
            let global = policy(false)?;
            (global == policy(true)?).then_some(global)?
        }
    };
    Access::from_sandbox(policy.name())
}

fn draft_trust(root: &Path, settings: &micro_config::Settings) -> Option<bool> {
    if micro_config::requires_decision(root) {
        let trust = micro_config::config_dir()
            .ok()
            .and_then(|path| std::fs::read(path.join(micro_config::TRUST_FILE_NAME)).ok())
            .and_then(|bytes| serde_json::from_slice::<micro_config::TrustStore>(&bytes).ok())
            .unwrap_or_default();
        known_trust(root, settings, &trust)
    } else {
        Some(true)
    }
}

pub(super) fn builtin_slash_commands() -> &'static [SlashCommand] {
    static COMMANDS: OnceLock<Vec<SlashCommand>> = OnceLock::new();
    COMMANDS.get_or_init(|| {
        micro_commands::commands()
            .iter()
            .map(|command| SlashCommand {
                name: command.name.to_string(),
                argument: command.argument.map(str::to_string),
                description: command.description.to_string(),
                source: CommandSource::Micro,
            })
            .collect()
    })
}

pub(super) async fn draft_slash_commands(cwd: &Path) -> Vec<SlashCommand> {
    let Ok(root) = runtime::workspace(cwd) else {
        return builtin_slash_commands().to_vec();
    };
    let settings = settings();
    let trusted = draft_trust(&root, &settings).unwrap_or(false);
    let (skills, prompts) = runtime::discover_file_commands(&root, &settings, trusted).await;
    slash_commands(&skills, &prompts, None)
}

pub(super) fn known_trust(
    root: &Path,
    settings: &micro_config::Settings,
    store: &micro_config::TrustStore,
) -> Option<bool> {
    store
        .decision(root)
        .map(|d| d.trusted)
        .or(match settings.default_project_trust {
            micro_config::ProjectTrust::Always => Some(true),
            micro_config::ProjectTrust::Never => Some(false),
            micro_config::ProjectTrust::Ask => None,
        })
}

/// How long a catalog with live listings is reused before it is fetched again.
const CATALOG_TTL: std::time::Duration = std::time::Duration::from_secs(600);

struct CachedCatalog {
    fetched: std::time::Instant,
    live: bool,
    auth_path: PathBuf,
    auth_revision: Option<std::time::SystemTime>,
    codex_fresh: bool,
    catalog: Catalog,
}

impl CachedCatalog {
    fn matches(&self, path: &Path, live: bool) -> bool {
        self.auth_path == path
            && self.live == live
            && self.fetched.elapsed() < CATALOG_TTL
            && self.auth_revision == auth_revision(path)
    }
}

fn auth_revision(path: &Path) -> Option<std::time::SystemTime> {
    path.metadata().ok()?.modified().ok()
}

static CATALOG: std::sync::Mutex<Option<CachedCatalog>> = std::sync::Mutex::new(None);

struct CatalogListing {
    catalog: Catalog,
    codex_error: Option<String>,
}

impl CatalogListing {
    fn refreshed(
        mut catalog: Catalog,
        result: Result<micro_runtime::codex_models::Freshness>,
    ) -> (Self, bool) {
        let cacheable = matches!(result, Ok(micro_runtime::codex_models::Freshness::Current));
        let codex_error = result.err().map(|error| {
            catalog.apply_codex_listing(&[]);
            format!("Could not load Codex models: {error:#}")
        });
        (
            Self {
                catalog,
                codex_error,
            },
            cacheable,
        )
    }
}

async fn catalog_listing(auth: &micro_auth::AuthStore, live: bool) -> CatalogListing {
    let revision = auth_revision(auth.path());
    let cached = CATALOG.lock().ok().and_then(|cache| {
        let cached = cache
            .as_ref()
            .filter(|cached| cached.matches(auth.path(), live))?;
        Some((cached.catalog.clone(), cached.fetched, cached.codex_fresh))
    });
    let (mut catalog, fetched) = match cached {
        Some((catalog, _, true)) => {
            return CatalogListing {
                catalog,
                codex_error: None,
            };
        }
        Some((catalog, fetched, false)) => (catalog, fetched),
        None => {
            let mut catalog = Catalog::load().unwrap_or_else(|_| Catalog::bundled());
            if live {
                runtime::merge_additional_listings(&mut catalog, auth).await;
            }
            (catalog, std::time::Instant::now())
        }
    };
    let result = micro_runtime::codex_models::apply(&mut catalog, auth).await;
    let (listing, codex_fresh) = CatalogListing::refreshed(catalog, result);
    if let Ok(mut cached) = CATALOG.lock() {
        *cached = Some(CachedCatalog {
            fetched,
            live,
            auth_path: auth.path().to_owned(),
            auth_revision: revision,
            codex_fresh,
            catalog: listing.catalog.clone(),
        });
    }
    listing
}

/// Models and pricing available to the session, including other providers when one listing fails.
pub async fn full_catalog() -> Catalog {
    match micro_auth::AuthStore::open() {
        Ok(auth) => catalog_listing(&auth, settings().live_models).await.catalog,
        Err(_) => Catalog::load().unwrap_or_else(|_| Catalog::bundled()),
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct AvailableModels {
    pub models: Vec<ModelChoice>,
    pub error: Option<String>,
}

/// Chat choices and any provider-listing error that the native picker can retry.
pub(super) async fn model_choices() -> Result<AvailableModels> {
    let auth = micro_auth::AuthStore::open().context("Could not read provider sign-ins")?;
    let listing = catalog_listing(&auth, settings().live_models).await;
    Ok(signed_in_choices(listing, &auth))
}

fn signed_in_choices(listing: CatalogListing, auth: &micro_auth::AuthStore) -> AvailableModels {
    let catalog = listing.catalog;
    let mut signed_in = std::collections::HashMap::new();
    let mut models: Vec<ModelChoice> = catalog
        .models()
        .iter()
        .filter(|model| {
            model.kind() == micro_models::ModelType::Chat
                && !model.output.contains(&micro_models::Modality::Image)
        })
        .filter(|model| {
            *signed_in
                .entry(model.provider.clone())
                .or_insert_with(|| auth.status_of(&model.provider).is_authenticated())
        })
        .map(ModelChoice::from)
        .collect();
    let provider_order = micro_auth::providers();
    models.sort_by_key(|model| {
        provider_order
            .iter()
            .position(|provider| *provider == model.provider)
            .unwrap_or(usize::MAX)
    });
    AvailableModels {
        models,
        error: listing.codex_error,
    }
}

pub(crate) fn settings() -> micro_config::Settings {
    micro_config::Config::load_with(&[])
        .and_then(|config| config.resolve_from_env(&micro_config::Overrides::default()))
        .unwrap_or_else(|error| {
            log::warn!("micro settings: {error}; using defaults");
            micro_config::Settings::default()
        })
}

/// Whether micro may load this project's own settings and extensions,
/// asking through `asker` when nobody decided yet.
async fn project_trusted(root: &Path, settings: &micro_config::Settings, asker: &UiAsker) -> bool {
    if !micro_config::requires_decision(root) {
        return true;
    }
    let mut store = micro_config::TrustStore::load().await.unwrap_or_default();
    if let Some(trusted) = known_trust(root, settings, &store) {
        return trusted;
    }
    let answer = asker
        .ask(
            "confirm",
            "Trust this project folder?",
            Some(format!(
                "{}\n\nThis lets micro load {} settings and resources, and run this project's extensions.",
                root.display(),
                micro_config::PROJECT_DIR
            )),
            vec!["yes".into(), "no".into()],
        )
        .await;
    let trusted = answer.get("confirmed").and_then(Value::as_bool) == Some(true);
    store.decide(root, trusted);
    if let Err(error) = store.save().await {
        log::warn!("the trust decision was not saved: {error}");
    }
    trusted
}

async fn info(live: &Live) -> SessionInfo {
    let runtime = live.agent.model();
    SessionInfo {
        id: live.session.lock().await.id().to_string(),
        provider: live.model.provider.clone(),
        model_id: live.model.id.clone(),
        model_name: live.model.name.clone(),
        context_window: live.model.context_window,
        thinking: runtime.thinking,
        thinking_levels: runtime.thinking_levels(),
        sandbox: live.sandbox.clone(),
        commands: live.slash_commands.clone(),
    }
}

/// Everything a running session holds on to.
struct Live {
    agent: Agent,
    attachment_reader: Option<Arc<runtime::attachment_read::ReadAttachment>>,
    session: Arc<Mutex<Session>>,
    model: ModelDef,
    catalog: Catalog,
    commands: CliCommands,
    slash_commands: Vec<SlashCommand>,
    sandbox: String,
}

async fn run_session(
    config: SessionConfig,
    sessions: SessionStore,
    mut commands: mpsc::UnboundedReceiver<Command>,
    mut closing: oneshot::Receiver<()>,
    events: async_channel::Sender<EngineEvent>,
) -> Result<()> {
    let (asker, mut questions) = micro_commands::ui_channel();
    // Questions can come while the session is still starting (project
    // trust), so they are forwarded from the start.
    let forward = events.clone();
    let (question_tx, mut question_rx) = mpsc::unbounded_channel::<UiRequest>();
    tokio::spawn(async move {
        while let Some(request) = questions.recv().await {
            if question_tx.send(request).is_err() {
                break;
            }
        }
    });
    let starting = boot(&config, sessions, asker.clone(), &events);
    tokio::pin!(starting);
    let booted = loop {
        tokio::select! {
            booted = &mut starting => break booted,
            Some(request) = question_rx.recv() => {
                forward_question(request, &forward).await;
            }
            _ = &mut closing => return Ok(()),
        }
    };
    let Booted {
        mut live,
        history,
        writer,
        forwarder,
        extensions,
        model_notice,
    } = booted?;

    let saved = live.session.lock().await.is_saved();
    let _ = events
        .send(EngineEvent::Ready {
            info: info(&live).await,
            history,
            saved,
        })
        .await;
    if let Some(text) = model_notice {
        notice(&events, text).await;
    }
    report_cost(&mut live, &events).await;

    let mut queued = VecDeque::new();
    let mut turn = 0;
    loop {
        let command = match queued.pop_front() {
            Some(command) => command,
            None => tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => command,
                    None => break,
                },
                Some(request) = question_rx.recv() => {
                    forward_question(request, &events).await;
                    continue;
                }
            },
        };
        match command {
            Command::Prompt(prompt) => {
                turn += 1;
                let _ = events.send(EngineEvent::TurnStarted(turn)).await;
                let previous = live.session.lock().await.tree().head().map(str::to_owned);
                let before = capture_checkpoint(config.cwd.clone()).await;
                let started = std::time::Instant::now();
                let (ended, pending) = run_turn(
                    &mut live,
                    (prompt, turn),
                    &mut commands,
                    &mut question_rx,
                    &mut queued,
                    &events,
                )
                .await;
                let seconds = started.elapsed().as_secs();
                let reason = match live.agent.messages().last() {
                    Some(Message::Assistant(message)) => Some(message.stop_reason),
                    _ => None,
                };
                let interrupted =
                    ended != TurnEnd::Done || reason == Some(micro_types::StopReason::Aborted);
                if interrupted {
                    TimelineMarker::Interrupted { seconds }.record(&live.agent);
                } else if reason != Some(micro_types::StopReason::Error) {
                    TimelineMarker::Worked { seconds }.record(&live.agent);
                }
                writer.flush().await;
                let boundary =
                    first_turn_user(live.session.lock().await.tree(), previous.as_deref());
                if let Some((entry, span)) = boundary {
                    let checkpoint = match before {
                        Some((root, before)) => capture_checkpoint(config.cwd.clone())
                            .await
                            .filter(|(after_root, _)| *after_root == root)
                            .map(|(_, after)| TurnCheckpoint {
                                entry: entry.clone(),
                                root,
                                before,
                                after,
                            }),
                        None => None,
                    };
                    let record = checkpoint::TurnRecord {
                        entry,
                        span,
                        checkpoint,
                    };
                    if let Err(error) = record.record(&live.agent) {
                        log::warn!("Could not record turn history: {error:#}");
                    }
                    writer.flush().await;
                }
                let history = history::TurnHistory::from_tree(live.session.lock().await.tree());
                let _ = events.send(EngineEvent::TurnHistory(history)).await;
                let _ = events
                    .send(EngineEvent::TurnFinished {
                        interrupted,
                        seconds,
                        pending,
                    })
                    .await;
                report_cost(&mut live, &events).await;
                if ended == TurnEnd::Closed {
                    break;
                }
            }
            Command::Steer { message, .. } => {
                let _ = events.send(EngineEvent::SteeringDeferred(message)).await;
            }
            Command::Stop => {}
            Command::EditFrom(entry) => {
                writer.flush().await;
                if let Err(error) = edit_from(&mut live, &config.cwd, &entry, &events).await {
                    let _ = events
                        .send(EngineEvent::EditFailed(format!("{error:#}")))
                        .await;
                }
            }
            Command::SetModel {
                provider,
                id,
                thinking,
            } => {
                let previous = current_selection(&live.agent);
                let error = select_model(&mut live, &provider, &id, thinking)
                    .await
                    .err();
                if error.is_none() {
                    record_selection_change(&live.agent, previous, &events).await;
                }
                let _ = events
                    .send(EngineEvent::ModelSelected {
                        requested: (provider, id),
                        info: info(&live).await,
                        error,
                    })
                    .await;
            }
            Command::SetThinking(level) => {
                let previous = current_selection(&live.agent);
                live.agent.set_thinking(level);
                record_selection_change(&live.agent, previous, &events).await;
                live.commands
                    .thinking_changed(live.agent.model().thinking, false)
                    .await;
                let _ = events
                    .send(EngineEvent::ModelChanged(info(&live).await))
                    .await;
            }
            Command::Slash(line) => {
                writer.flush().await;
                if let Some(prompt) = run_slash(
                    &mut live,
                    &line,
                    &mut commands,
                    &mut question_rx,
                    &mut queued,
                    &events,
                )
                .await
                {
                    queued.push_back(Command::Prompt(Prompt::text(prompt)));
                }
            }
        }
    }

    drop(live);
    if tokio::time::timeout(std::time::Duration::from_secs(2), forwarder)
        .await
        .is_err()
    {
        log::warn!("the event forwarder did not stop in time");
    }
    writer.finish().await;
    if let Some(host) = extensions {
        host.shutdown("quit").await;
    }
    Ok(())
}

fn first_turn_user(tree: &micro_session::Tree, previous: Option<&str>) -> Option<(String, usize)> {
    let path = tree.path_to(tree.head()?)?;
    let start = match previous {
        Some(id) => path.iter().position(|entry| entry.id == id)? + 1,
        None => 0,
    };
    path[start..]
        .iter()
        .enumerate()
        .find(|(_, entry)| matches!(entry.message, Message::User { .. }))
        .map(|(offset, entry)| (entry.id.clone(), path.len() - start - offset))
}

async fn capture_checkpoint(cwd: PathBuf) -> Option<(PathBuf, String)> {
    match tokio::task::spawn_blocking(move || checkpoint::capture(&cwd)).await {
        Ok(Ok(snapshot)) => Some(snapshot),
        Ok(Err(error)) => {
            log::debug!("Could not capture turn files: {error:#}");
            None
        }
        Err(error) => {
            log::warn!("Turn file capture stopped: {error}");
            None
        }
    }
}

async fn edit_from(
    live: &mut Live,
    cwd: &Path,
    id: &str,
    events: &async_channel::Sender<EngineEvent>,
) -> Result<()> {
    let ((prompt, messages, history), session_id) = {
        let mut session = live.session.lock().await;
        let rewound = rewind(&mut session, cwd, id).await?;
        (rewound, session.is_saved().then(|| session.id().to_owned()))
    };
    if let Some(reader) = &live.attachment_reader {
        reader.reset(&messages);
    }
    live.agent.set_messages(messages);
    let _ = events
        .send(EngineEvent::Reloaded {
            history,
            session_id,
        })
        .await;
    let _ = events.send(EngineEvent::EditReady(prompt)).await;
    Ok(())
}

async fn rewind(
    session: &mut Session,
    cwd: &Path,
    id: &str,
) -> Result<(Prompt, Vec<Message>, History)> {
    let tree = session.tree();
    let path = tree
        .head()
        .and_then(|head| tree.path_to(head))
        .unwrap_or_default();
    let index = path
        .iter()
        .position(|entry| entry.id == id && matches!(entry.message, Message::User { .. }))
        .context("This message is no longer on the active conversation")?;
    let entry = path[index];
    let parent = entry.parent_id.clone().unwrap_or_default();
    let prompt = Prompt::from_message(&entry.message);
    let turns = checkpoint::TurnRecord::from_tree(tree);
    let rollback = if let Some(start) = turns
        .iter()
        .position(|turn| turn.entry == id && turn.checkpoint.is_some())
    {
        let checkpoints = turns
            .into_iter()
            .skip(start)
            .map(|turn| {
                turn.checkpoint
                    .context("A later turn has no file checkpoint")
            })
            .collect::<Result<Vec<_>>>()?;
        let cwd = cwd.to_owned();
        tokio::task::spawn_blocking(move || {
            if checkpoint::checkout_root(&cwd)? != checkpoints[0].root {
                anyhow::bail!("This turn belongs to a different checkout");
            }
            let rollback = checkpoint::Rollback::prepare(&checkpoints)?;
            if let Some(rollback) = &rollback {
                rollback.apply()?;
            }
            Ok::<_, anyhow::Error>(rollback)
        })
        .await??
    } else {
        None
    };
    if let Err(error) = session.branch_from(&parent).await {
        if let Some(rollback) = rollback {
            tokio::task::spawn_blocking(move || rollback.undo()).await??
        }
        return Err(error.into());
    }
    Ok((prompt, session.branch(), History::from_tree(session.tree())))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TurnEnd {
    Done,
    Interrupted,
    /// The thread let go of the session.
    Closed,
}

async fn run_turn(
    live: &mut Live,
    (prompt, turn_id): (Prompt, u64),
    commands: &mut mpsc::UnboundedReceiver<Command>,
    questions: &mut mpsc::UnboundedReceiver<UiRequest>,
    queued: &mut VecDeque<Command>,
    events: &async_channel::Sender<EngineEvent>,
) -> (TurnEnd, Vec<SteeringMessage>) {
    let steering = live.agent.steering();
    let attachment_reader = live.attachment_reader.clone();
    if let Some(reader) = &attachment_reader {
        reader.authorize(&prompt.files);
    }
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let mut turn = Box::pin(live.agent.run(prompt.into_message(), &sender));
    let mut response = history::PendingResponse::default();
    let mut ended = TurnEnd::Done;
    loop {
        tokio::select! {
            biased;
            Some(event) = receiver.recv() => {
                response.observe(&event);
                let _ = events.send(EngineEvent::Agent(event)).await;
            }
            Some(request) = questions.recv() => {
                forward_question(request, events).await;
            }
            command = commands.recv() => match command {
                Some(Command::Stop) => {
                    ended = TurnEnd::Interrupted;
                    break;
                }
                Some(Command::Steer { message, turn }) if turn == turn_id => {
                    if let Some(reader) = &attachment_reader {
                        reader.authorize(&message.prompt.files);
                    }
                    steering.steer(message.into_message());
                }
                Some(Command::Steer { message, .. }) => {
                    let _ = events.send(EngineEvent::SteeringDeferred(message)).await;
                }
                Some(Command::Prompt(prompt)) => {
                    let _ = events.send(EngineEvent::PromptDeferred(prompt)).await;
                }
                Some(change @ (Command::SetModel { .. } | Command::SetThinking(_))) => queued.push_back(change),
                Some(other) => {
                    let _ = events
                        .send(EngineEvent::Notice(format!(
                            "{} waits until the agent stops.",
                            describe(&other)
                        )))
                        .await;
                }
                None => {
                    ended = TurnEnd::Closed;
                    break;
                }
            },
            _ = &mut turn => break,
        }
    }
    drop(turn);
    while let Ok(event) = receiver.try_recv() {
        response.observe(&event);
        let _ = events.send(EngineEvent::Agent(event)).await;
    }
    if ended != TurnEnd::Done {
        if let Some(activity) = response.stopped_compaction() {
            live.agent.record_compaction_activity(&activity);
            let _ = events
                .send(EngineEvent::Agent(AgentEvent::Compaction { activity }))
                .await;
        }
        if let Some(message) = response.interrupted() {
            live.agent.record(message);
        }
    }
    // Keep unconsumed steering available even if the run stopped before its next model call.
    let pending = steering
        .take_all()
        .into_iter()
        .filter_map(|message| SteeringMessage::from_message(&message))
        .collect();
    (ended, pending)
}

fn describe(command: &Command) -> &'static str {
    match command {
        Command::SetModel { .. } => "Switching models",
        Command::SetThinking(_) => "Changing the thinking level",
        Command::Slash(_) => "That command",
        Command::EditFrom(_) => "Editing this message",
        Command::Prompt(_) | Command::Steer { .. } | Command::Stop => "That",
    }
}

fn message_text(message: &Message) -> String {
    message
        .content()
        .iter()
        .map(|block| block.as_text())
        .collect::<Vec<_>>()
        .join("")
}

/// Every command the composer can offer: micro's own, then skills, then
/// those extensions registered.
fn slash_commands(
    skills: &[micro_skills::Skill],
    prompts: &[micro_prompts::PromptTemplate],
    extensions: Option<&micro_extensions::Host>,
) -> Vec<SlashCommand> {
    let mut commands = builtin_slash_commands().to_vec();
    let taken =
        |commands: &[SlashCommand], name: &str| commands.iter().any(|command| command.name == name);
    for skill in skills {
        if !taken(&commands, &skill.name) {
            commands.push(SlashCommand {
                name: skill.name.clone(),
                argument: None,
                description: readable_description(&skill.description),
                source: CommandSource::Skill,
            });
        }
    }
    for prompt in prompts {
        if !taken(&commands, &prompt.name) {
            commands.push(SlashCommand {
                name: prompt.name.clone(),
                argument: prompt.argument_hint.clone(),
                description: readable_description(&prompt.description),
                source: CommandSource::Prompt,
            });
        }
    }
    for extension in extensions
        .map(|host| &host.loaded().extensions)
        .into_iter()
        .flatten()
    {
        for command in &extension.commands {
            if !taken(&commands, &command.name) {
                commands.push(SlashCommand {
                    name: command.name.clone(),
                    argument: None,
                    description: command.description.clone(),
                    source: CommandSource::Extension,
                });
            }
        }
    }
    commands
}

/// A description fit to show on one line; YAML block markers such as `>-`
/// that a skill's front matter left behind read as nothing.
fn readable_description(description: &str) -> String {
    let description = description.trim();
    match description {
        ">" | ">-" | ">+" | "|" | "|-" | "|+" => String::new(),
        description => description.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

/// Tell the thread what its session has cost, as micro's ledger prices it.
async fn report_cost(live: &mut Live, events: &async_channel::Sender<EngineEvent>) {
    if let Some((cost, _, _)) = live.commands.session_observability().await {
        let _ = events.send(EngineEvent::Cost(cost)).await;
    }
}

async fn notice(events: &async_channel::Sender<EngineEvent>, text: impl Into<String>) {
    let _ = events.send(EngineEvent::Notice(text.into())).await;
}

async fn compact(
    live: &mut Live,
    instructions: Option<&str>,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    questions: &mut mpsc::UnboundedReceiver<UiRequest>,
    queued: &mut VecDeque<Command>,
    events: &async_channel::Sender<EngineEvent>,
) {
    let mut activity = live.agent.compaction_activity(CompactionReason::Requested);
    live.agent.record_compaction_activity(&activity);
    let _ = events.send(EngineEvent::Compaction(activity.clone())).await;

    let result = wait_for_compaction(
        async {
            if !live.commands.compacting().await {
                return Err(CompactionStatus::Stopped {
                    detail: Some("An extension stopped the compaction.".into()),
                });
            }
            live.agent
                .compact_now_with_instructions(instructions)
                .await
                .map_err(|error| CompactionStatus::Failed {
                    error: error.to_string(),
                })
        },
        commands,
        questions,
        queued,
        events,
    )
    .await;

    activity.status = match &result {
        Ok(summary) => CompactionStatus::Completed {
            summary: micro_context::summary_text(summary)
                .unwrap_or_default()
                .to_owned(),
            tokens_after: micro_context::estimate_tokens(live.agent.messages()),
        },
        Err(status) => status.clone(),
    };
    live.agent.record_compaction_activity(&activity);
    let _ = events.send(EngineEvent::Compaction(activity)).await;
    if let Ok(summary) = result {
        live.commands.compacted(&message_text(&summary)).await;
    }
}

async fn wait_for_compaction(
    operation: impl std::future::Future<Output = Result<Message, CompactionStatus>>,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    questions: &mut mpsc::UnboundedReceiver<UiRequest>,
    queued: &mut VecDeque<Command>,
    events: &async_channel::Sender<EngineEvent>,
) -> Result<Message, CompactionStatus> {
    tokio::pin!(operation);
    loop {
        tokio::select! {
            biased;
            result = &mut operation => return result,
            Some(request) = questions.recv() => forward_question(request, events).await,
            command = commands.recv() => match command {
                Some(Command::Stop) | None => return Err(CompactionStatus::Stopped { detail: None }),
                Some(Command::Prompt(prompt)) => {
                    let _ = events.send(EngineEvent::PromptDeferred(prompt)).await;
                }
                Some(Command::Steer { message, .. }) => {
                    let _ = events.send(EngineEvent::SteeringDeferred(message)).await;
                }
                Some(command) => queued.push_back(command),
            },
        }
    }
}

/// Run a line that starts with `/` through micro's command dispatcher, the
/// way micro's terminal interface does. Returns a prompt to send when the
/// command turns into one (a skill, or a line micro does not know).
async fn run_slash(
    live: &mut Live,
    line: &str,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    questions: &mut mpsc::UnboundedReceiver<UiRequest>,
    queued: &mut VecDeque<Command>,
    events: &async_channel::Sender<EngineEvent>,
) -> Option<String> {
    let line = live.commands.submitted(line.to_string()).await?;
    let state = ConversationState {
        message_count: live.agent.messages().len(),
        usage: live
            .agent
            .messages()
            .iter()
            .filter_map(|message| match message {
                Message::Assistant(message) => Some(message.usage),
                _ => None,
            })
            .fold(micro_types::Usage::default(), micro_types::Usage::plus),
    };
    let Some(outcome) = live.commands.dispatch(&line, state).await else {
        return Some(line);
    };
    match outcome {
        CommandOutcome::Message { text, .. } => notice(events, text).await,
        CommandOutcome::Inspect { title, text, items } => {
            let mut said = vec![title];
            if !text.trim().is_empty() {
                said.push(text);
            }
            said.extend(
                items
                    .into_iter()
                    .map(|item| format!("{}  {}", item.label, item.detail)),
            );
            notice(events, said.join("\n")).await;
        }
        CommandOutcome::Send { prompt } => return Some(prompt),
        CommandOutcome::SetThinking { level, save } => {
            let previous = current_selection(&live.agent);
            let levels = live.agent.model().thinking_levels();
            live.agent
                .set_thinking(micro_types::clamp_thinking_level(&levels, level));
            record_selection_change(&live.agent, previous, events).await;
            live.commands
                .thinking_changed(live.agent.model().thinking, save)
                .await;
            let _ = events
                .send(EngineEvent::ThinkingChanged(info(live).await))
                .await;
        }
        CommandOutcome::Compact { instructions } => {
            compact(
                live,
                instructions.as_deref(),
                commands,
                questions,
                queued,
                events,
            )
            .await
        }
        CommandOutcome::Choose(picker) => {
            let _ = events
                .send(EngineEvent::Choose(Choice {
                    title: picker.title,
                    hint: picker.hint,
                    items: picker
                        .items
                        .into_iter()
                        .map(|item| ChoiceItem {
                            label: item.label,
                            detail: item.detail,
                            command: item.command,
                            current: item.current,
                        })
                        .collect(),
                }))
                .await;
        }
        CommandOutcome::PromptForApiKey { .. }
        | CommandOutcome::DeviceLogin { .. }
        | CommandOutcome::BrowserLogin { .. } => {
            notice(events, "Sign in to providers from Settings → Providers.").await
        }
        CommandOutcome::SetTheme {
            theme: micro_commands::ThemeChoice::Named(name),
        } => {
            let _ = events.send(EngineEvent::SelectTheme(name)).await;
        }
        CommandOutcome::CopyLastAnswer
        | CommandOutcome::SetTheme { .. }
        | CommandOutcome::SetTuiMode { .. }
        | CommandOutcome::Clear
        | CommandOutcome::Quit => {
            notice(
                events,
                format!("{line} belongs to micro's terminal interface."),
            )
            .await
        }
        outcome => {
            let applied = live.commands.apply(outcome).await;
            apply(live, applied, events).await;
        }
    }
    None
}

/// Take in what micro's command host did.
async fn apply(live: &mut Live, applied: Applied, events: &async_channel::Sender<EngineEvent>) {
    match applied {
        Applied::Nothing => {}
        Applied::Note { text, .. } => notice(events, text).await,
        Applied::Conversation {
            messages,
            note,
            draft,
            model,
        } => {
            if let Some(swap) = model {
                apply_model(live, *swap, events).await;
            }
            if let Some(reader) = &live.attachment_reader {
                reader.reset(&messages);
            }
            live.agent.set_messages(messages);
            let (history, session_id) = {
                let session = live.session.lock().await;
                let history = History::from_tree(session.tree());
                (history, session.is_saved().then(|| session.id().to_owned()))
            };
            let _ = events
                .send(EngineEvent::Reloaded {
                    history,
                    session_id,
                })
                .await;
            if let Some(draft) = draft {
                let _ = events.send(EngineEvent::Draft(draft)).await;
            }
            if let Some(note) = note {
                notice(events, note).await;
            }
        }
        Applied::SystemPrompt { note, .. } => {
            live.slash_commands = slash_commands(
                live.commands.skills(),
                live.commands.prompt_templates(),
                live.commands.extensions(),
            );
            let _ = events
                .send(EngineEvent::CommandsChanged(live.slash_commands.clone()))
                .await;
            if let Some(note) = note {
                notice(events, note).await;
            }
        }
        Applied::Model { swap, note } => {
            apply_model(live, *swap, events).await;
            if let Some(note) = note {
                notice(events, note).await;
            }
        }
        Applied::RunGrantedCommand { command } => {
            log::info!("micro granted a command harness does not run: {command}");
        }
    }
}

async fn apply_model(
    live: &mut Live,
    swap: ModelSwap,
    events: &async_channel::Sender<EngineEvent>,
) {
    let previous = current_selection(&live.agent);
    let restored = swap.source == micro_agent::ModelSource::Restore;
    if let Some(model) = live.catalog.get(&swap.model.provider, &swap.model.id) {
        live.model = model.clone();
    }
    live.agent.set_model(swap);
    if !restored {
        record_selection_change(&live.agent, previous, events).await;
    }
    let _ = events
        .send(EngineEvent::ModelChanged(info(live).await))
        .await;
}

fn current_selection(agent: &Agent) -> ModelSelection {
    let model = agent.model();
    ModelSelection {
        provider: model.provider.clone(),
        model: model.id.clone(),
        thinking: model.thinking,
    }
}

async fn record_selection_change(
    agent: &Agent,
    from: ModelSelection,
    events: &async_channel::Sender<EngineEvent>,
) {
    let to = current_selection(agent);
    if from != to && !agent.messages().is_empty() {
        let activity = TimelineMarker::SelectionChanged { from, to };
        activity.record(agent);
        let _ = events.send(EngineEvent::Activity(activity)).await;
    }
}

/// What micro asks of the interface, sorted the way micro's own terminal
/// interface sorts it: questions wait for the user; everything else is
/// acted on or acknowledged at once.
async fn forward_question(mut request: UiRequest, events: &async_channel::Sender<EngineEvent>) {
    let question = Question {
        method: request.method.clone(),
        title: request.title.clone(),
        detail: request.detail.clone(),
        options: request.options.clone(),
        questionnaire: (!request.questions.is_empty())
            .then(|| Questionnaire::new(std::mem::take(&mut request.questions))),
        request,
    };
    match question.method.as_str() {
        "select" | "sandbox_access" | "confirm" | "editor" | "input" | "ask_user" => {
            let _ = events.send(EngineEvent::Question(question)).await;
        }
        "send_user_message" => {
            let text = question.title.clone();
            question.acknowledge(json!({ "queued": true }));
            let _ = events.send(EngineEvent::ExtensionPrompt(text)).await;
        }
        "notify" | "custom_message" => {
            let text = match &question.detail {
                Some(detail) => format!("{}\n{detail}", question.title),
                None => question.title.clone(),
            };
            question.acknowledge(json!({ "shown": true }));
            let _ = events.send(EngineEvent::Notice(text)).await;
        }
        "set_status"
        | "set_widget"
        | "set_header"
        | "set_footer"
        | "set_title"
        | "deactivate_extension" => {
            let drawing = ExtensionDrawing {
                method: question.method.clone(),
                owner: question.request.extension.clone(),
                key: question.title.clone(),
                detail: question.detail.clone(),
                lines: question.options.clone(),
            };
            let shown = events
                .send(EngineEvent::ExtensionDrawing(drawing))
                .await
                .is_ok();
            question.acknowledge(json!({ "ok": shown }));
        }
        _ => question.acknowledge(json!({})),
    }
}

async fn select_model(
    live: &mut Live,
    provider: &str,
    id: &str,
    thinking: Option<ThinkingLevel>,
) -> Result<(), String> {
    let model = if provider == micro_auth::OPENAI_CODEX {
        let auth = micro_auth::AuthStore::open().map_err(|error| error.to_string())?;
        let listing = catalog_listing(&auth, settings().live_models).await;
        listing.catalog.get(provider, id).cloned().ok_or_else(|| {
            listing
                .codex_error
                .unwrap_or_else(|| format!("micro has no model {provider}/{id}"))
        })?
    } else {
        live.catalog
            .get(provider, id)
            .cloned()
            .ok_or_else(|| format!("micro has no model {provider}/{id}"))?
    };
    let level = thinking.unwrap_or(live.agent.model().thinking);
    match live
        .commands
        .apply(CommandOutcome::SetModel {
            model: Box::new(model.clone()),
            save: false,
        })
        .await
    {
        Applied::Model { mut swap, .. } => {
            swap.model.thinking = swap.model.clamp_thinking(level);
            live.commands
                .thinking_changed(swap.model.thinking, false)
                .await;
            live.agent.set_model(*swap);
        }
        Applied::Note { text, .. } => return Err(text),
        _ => return Err(format!("Could not select {}", model.qualified_id())),
    }
    live.model = model;
    Ok(())
}

struct Booted {
    live: Live,
    history: History,
    writer: runtime::Persistence,
    forwarder: tokio::task::JoinHandle<()>,
    extensions: Option<Arc<micro_extensions::Host>>,
    /// Why the session is on the default model, when its saved one could not be used.
    model_notice: Option<String>,
}

async fn saved_session_id(
    sessions: &SessionStore,
    candidate: Option<&str>,
) -> Result<Option<String>> {
    let Some(id) = candidate else { return Ok(None) };
    if sessions.exists(id).await? {
        Ok(Some(id.to_owned()))
    } else {
        Ok(None)
    }
}

/// Resolve settings, trust, sandbox, model and tools into a running agent,
/// the way the `micro` binary does for its interactive interface.
async fn boot(
    config: &SessionConfig,
    sessions: SessionStore,
    asker: UiAsker,
    events: &async_channel::Sender<EngineEvent>,
) -> Result<Booted> {
    let root = runtime::workspace(&config.cwd)?;
    let settings = settings();
    let selection = model_selection(&settings, config.model.as_ref(), config.thinking);
    let thinking = selection.thinking;
    let session_id = saved_session_id(&sessions, config.resume.as_deref()).await?;
    let (browser, mut browser_requests) = BrowserChannel::new();
    let browser_events = events.clone();
    tokio::spawn(async move {
        while let Some(request) = browser_requests.recv().await {
            if browser_events
                .send(EngineEvent::BrowserRequest(request))
                .await
                .is_err()
            {
                break;
            }
        }
    });
    let opening = runtime::Opening {
        child_agents: true,
        task_checklists: true,
        device_access: Some(config.device_access.clone()),
        questionnaire: Some(asker.clone()),
        browser: Some(browser),
        store: Some(sessions),
        fork: None,
        resume: None,
        session_id,
        name: None,
        hosts: hosts().cloned(),
    };
    let trusted = project_trusted(&root, &settings, &asker).await;
    let confined = sandbox::around(
        sandbox::policy(config.sandbox.as_deref(), &root, trusted, &settings)?,
        &root,
    );
    let approver = Arc::new(approval::GuiAccessApprover::new(events.clone()));
    let mut built = runtime::build(
        &root,
        &selection,
        &opening,
        &settings,
        trusted,
        true,
        "gui",
        confined.clone(),
        Some(approver.clone()),
        false,
    )
    .await
    .context("micro could not start a session")?;
    approver.attach_recorder(built.activity_recorder.clone());
    built.commands.set_notifier(asker.clone());

    let extensions = built.extensions.clone();
    let mut extension_state = None;
    if let Some(host) = extensions.as_ref() {
        let started = json!({ "reason": if built.resumed { "resume" } else { "startup" } });
        let _ = host
            .share_models(model_registry::catalog(Some(&built.models))["models"].take())
            .await;
        let _ = host.notify("session_start", started).await;

        let (tool_snippets, prompt_guidelines) =
            extensions::tool_prompt_options(&host.tools(), &built.tool_names);
        let state = Arc::new(tokio::sync::RwLock::new(extensions::State {
            thinking: built
                .model
                .to_runtime(thinking)
                .thinking
                .as_str()
                .to_string(),
            model: built.model.id.clone(),
            model_name: built.model.name.clone(),
            provider: built.model.provider.clone(),
            context_window: built.model.context_window,
            max_output_tokens: built.model.max_output_tokens,
            reasoning: built.model.reasoning,
            tools: built.tool_names.clone(),
            offered_tools: Arc::clone(&built.offered_tools),
            all_tools: extensions::all_tools(
                &host.loaded().extensions,
                &built.tool_definitions,
                &built.tool_names,
            ),
            all_commands: extensions::all_commands(&host.loaded().extensions),
            commands: micro_commands::commands()
                .iter()
                .map(|command| command.name.to_string())
                .collect(),
            system_prompt: built.system_prompt.clone(),
            scoped_models: settings.scoped_models.clone(),
            custom_prompt: built.custom_prompt.clone(),
            appended_prompt: built.appended_prompt.clone(),
            context_files: built.context_files.clone(),
            skills: built.skills.clone(),
            tool_snippets,
            prompt_guidelines,
            models: Some(built.models.clone()),
            mcp: Some(built.mcp.clone()),
        }));
        extension_state = Some(Arc::clone(&state));
        tokio::spawn(extensions::serve(
            Arc::clone(host),
            root.clone(),
            confined.clone(),
            built.broker.take().unwrap_or_else(extensions::Broker::open),
            Some(asker.clone()),
            state,
            Arc::clone(&built.session),
        ));
    }
    let (onward, selections) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(remote::follow_selection(
        built.selections,
        Arc::clone(&built.snapshot),
        onward,
    ));
    tokio::spawn(extensions::follow_selection(
        selections,
        extensions.clone(),
        extension_state,
    ));

    if !built.theme_paths.is_empty() {
        let _ = events
            .send(EngineEvent::PackageThemes(std::mem::take(
                &mut built.theme_paths,
            )))
            .await;
    }
    let slash_commands = slash_commands(
        &built.skills,
        built.commands.prompt_templates(),
        extensions.as_deref(),
    );
    let session = Arc::clone(&built.session);
    let history = History::from_tree(session.lock().await.tree());
    let writer = runtime::persist(built.session, built.recorder);
    // micro's startup notices speak to its command line (flags to pass,
    // commands to run); harness keeps them out of the conversation.
    if let Some(notice) = &built.notice {
        log::info!("micro: {notice}");
    }
    for warning in &built.warnings {
        log::warn!("micro: {warning}");
    }
    Ok(Booted {
        live: Live {
            agent: built.agent,
            attachment_reader: built.attachment_reader,
            session,
            model: built.model,
            catalog: full_catalog().await,
            commands: built.commands,
            slash_commands,
            sandbox: confined.policy().to_string(),
        },
        history,
        writer,
        forwarder: built.forwarder,
        extensions,
        model_notice: built.model_notice,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reopening_a_draft_ignores_a_reserved_id_until_it_has_a_transcript() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path());
        let mut previous = store
            .create_with_id("draft", directory.path(), "model")
            .await
            .unwrap();
        assert!(store
            .create_with_id("draft", directory.path(), "model")
            .await
            .is_err());
        assert_eq!(saved_session_id(&store, Some("draft")).await.unwrap(), None);
        let next = store.create(directory.path(), "model").await.unwrap();
        assert_ne!(next.id(), previous.id());

        previous
            .append(&Message::user("Continue here"))
            .await
            .unwrap();
        let saved = saved_session_id(&store, Some("draft"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved, previous.id());
        drop(previous);
        let loaded = store.load(&saved).await.unwrap();
        assert_eq!(
            loaded.messages.iter().map(message_text).collect::<Vec<_>>(),
            ["Continue here"]
        );
    }

    #[tokio::test]
    async fn rewind_reopens_the_selected_message_as_a_draft_and_persists_the_branch() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path());
        let mut session = store.create(directory.path(), "model").await.unwrap();
        session.append(&Message::user("earlier")).await.unwrap();
        session.append(&Message::user("edit me")).await.unwrap();
        session.append(&Message::user("later")).await.unwrap();
        let id = session.id().to_owned();

        let (draft, messages, history) = rewind(&mut session, directory.path(), "2").await.unwrap();
        assert_eq!(draft.text, "edit me");
        assert_eq!(
            messages.iter().map(message_text).collect::<Vec<_>>(),
            ["earlier"]
        );
        assert_eq!(history.1.users, ["1"]);

        let mut persisted = store.load(&id).await.unwrap().session;
        assert_eq!(persisted.tree().head(), Some("1"));
        persisted
            .append(&Prompt::text("replacement").into_message())
            .await
            .unwrap();
        let tree = store.read_tree(&id).await.unwrap();
        assert_eq!(tree.head(), Some("4"));
        assert!(rewind(&mut persisted, directory.path(), "2").await.is_err());
    }

    #[tokio::test]
    async fn a_broken_codex_sign_in_keeps_another_signed_in_provider_selectable() {
        let directory = tempfile::tempdir().unwrap();
        let auth = micro_auth::AuthStore::open_at(directory.path().join("auth.json")).unwrap();
        auth.set(
            micro_auth::OPENAI_CODEX,
            micro_auth::Credential::ApiKey {
                key: "missing-account-claim".into(),
            },
        )
        .unwrap();
        auth.set(
            micro_auth::ANTHROPIC,
            micro_auth::Credential::ApiKey {
                key: "local-test".into(),
            },
        )
        .unwrap();
        let choices = signed_in_choices(catalog_listing(&auth, false).await, &auth);
        assert!(choices
            .error
            .as_deref()
            .is_some_and(|error| error.contains("account identifier")));
        assert!(choices
            .models
            .iter()
            .any(|model| model.provider == micro_auth::ANTHROPIC));
        assert!(choices
            .models
            .iter()
            .all(|model| model.provider != micro_auth::OPENAI_CODEX));
        auth.remove(micro_auth::OPENAI_CODEX).unwrap();
        let retry = signed_in_choices(catalog_listing(&auth, false).await, &auth);
        assert!(retry.error.is_none());
        assert!(retry
            .models
            .iter()
            .any(|model| model.provider == micro_auth::ANTHROPIC));
    }

    #[test]
    fn unavailable_codex_listing_can_retry_without_hiding_other_providers() {
        let catalog = Catalog::bundled();
        let anthropic = catalog.by_provider("anthropic").count();
        let (failed, cacheable) =
            CatalogListing::refreshed(catalog.clone(), Err(anyhow::anyhow!("HTTP 503")));
        assert!(!cacheable);
        assert!(failed.codex_error.unwrap().contains("503"));
        assert_eq!(failed.catalog.by_provider("openai-codex").count(), 0);
        assert_eq!(failed.catalog.by_provider("anthropic").count(), anthropic);
        let (stale, cacheable) = CatalogListing::refreshed(
            catalog.clone(),
            Ok(micro_runtime::codex_models::Freshness::Stale),
        );
        assert!(!cacheable);
        assert!(stale.codex_error.is_none());
        assert_eq!(stale.catalog.len(), catalog.len());
        let (loaded, cacheable) =
            CatalogListing::refreshed(catalog, Ok(micro_runtime::codex_models::Freshness::Current));
        assert!(cacheable && loaded.codex_error.is_none());
    }

    #[test]
    fn configured_model_and_project_permissions_are_resolved_without_booting_a_session() {
        let folder = tempfile::tempdir().unwrap();
        let catalog = Catalog::bundled();
        let chosen = catalog
            .models()
            .iter()
            .find(|m| m.thinking_levels().contains(&ThinkingLevel::High))
            .unwrap();
        let config_file = folder.path().join("config.json");
        std::fs::write(
            &config_file,
            json!({"model":chosen.qualified_id(), "thinking":"high", "sandbox":"read-only"})
                .to_string(),
        )
        .unwrap();
        let settings = micro_config::Config::load_from(&config_file)
            .unwrap()
            .resolve(&micro_config::Overrides::default(), |_| None)
            .unwrap();
        let selection = model_selection(&settings, None, None);
        let model = draft_model(&catalog, &selection).unwrap();
        assert_eq!(
            (model.id, model.provider),
            (chosen.id.clone(), chosen.provider.clone())
        );
        assert_eq!(selection.thinking, ThinkingLevel::High);
        assert_eq!(selection.model_origin, runtime::ModelOrigin::Configured);
        assert_eq!(
            draft_access(folder.path(), &settings),
            Some(Access::ReadOnly)
        );
        let project_file = micro_config::ProjectConfig::path(folder.path());
        std::fs::create_dir(project_file.parent().unwrap()).unwrap();
        std::fs::write(project_file, r#"{"sandbox":"full"}"#).unwrap();
        assert_eq!(draft_access(folder.path(), &settings), None);
        let trusted = micro_config::Settings {
            default_project_trust: micro_config::ProjectTrust::Always,
            ..settings
        };
        assert_eq!(draft_access(folder.path(), &trusted), Some(Access::Full));
    }

    #[tokio::test]
    async fn stopping_requested_compaction_keeps_queued_commands_in_order() {
        let (send, mut commands) = mpsc::unbounded_channel();
        let (_ask, mut questions) = mpsc::unbounded_channel();
        let (events, _receive) = async_channel::unbounded();
        let mut queued = VecDeque::new();

        send.send(Command::Slash("/help".into())).unwrap();
        send.send(Command::SetThinking(ThinkingLevel::High))
            .unwrap();
        send.send(Command::Stop).unwrap();
        send.send(Command::Slash("/status".into())).unwrap();

        let result = wait_for_compaction(
            std::future::pending(),
            &mut commands,
            &mut questions,
            &mut queued,
            &events,
        )
        .await;

        assert_eq!(result, Err(CompactionStatus::Stopped { detail: None }));
        assert!(matches!(queued.pop_front(), Some(Command::Slash(line)) if line == "/help"));
        assert!(matches!(
            queued.pop_front(),
            Some(Command::SetThinking(ThinkingLevel::High))
        ));
        assert!(queued.is_empty());
        assert!(matches!(commands.try_recv().unwrap(), Command::Slash(line) if line == "/status"));
    }

    #[test]
    fn draft_and_first_request_resolve_the_same_routed_model_and_supported_effort() {
        let catalog = Catalog::bundled();
        let model = catalog
            .models()
            .iter()
            .find(|m| m.id.contains('/') && m.thinking_levels().len() > 1)
            .unwrap();
        let selected = (model.provider.clone(), model.id.clone());
        let target = model_selection(
            &micro_config::Settings::default(),
            Some(&selected),
            Some(ThinkingLevel::Max),
        );
        let draft = draft_model(&catalog, &target).unwrap();
        let runtime = runtime::pick_model(&catalog, &target)
            .unwrap()
            .to_runtime(target.thinking);
        assert_eq!(target.model, Some(model.qualified_id()));
        assert_eq!(target.model_origin, runtime::ModelOrigin::Held);
        assert_eq!(
            (draft.provider, draft.id),
            (runtime.provider.clone(), runtime.id.clone())
        );
        assert_eq!(draft.levels, runtime.thinking_levels());
        assert_eq!(
            runtime.thinking,
            micro_types::clamp_thinking_level(&draft.levels, ThinkingLevel::Max)
        );
    }

    #[test]
    fn file_only_prompts_survive_message_replay_in_attachment_order() {
        let prompt = Prompt {
            files: ["report.pdf", "summary.csv"]
                .into_iter()
                .map(|name| micro_types::FileAttachment {
                    name: name.into(),
                    path: PathBuf::from("/attachments").join(name),
                    size_bytes: 64,
                    published: true,
                })
                .collect(),
            ..Prompt::default()
        };
        assert!(!prompt.is_empty());
        let serialized = serde_json::to_string(&prompt.clone().into_message()).unwrap();
        let restored: Message = serde_json::from_str(&serialized).unwrap();
        assert_eq!(Prompt::from_message(&restored), prompt);
    }

    #[test]
    fn prompts_put_images_before_their_text() {
        let prompt = Prompt {
            text: "what is this".into(),
            files: Vec::new(),
            images: vec![Attachment {
                mime_type: "image/png".into(),
                data: "AAAA".into(),
            }],
        };
        let message = prompt.clone().into_message();
        assert_eq!(
            message.content(),
            &[
                ContentBlock::Image {
                    data: "AAAA".into(),
                    mime_type: "image/png".into(),
                },
                ContentBlock::text("what is this"),
            ]
        );
        assert_eq!(Prompt::from_message(&message), prompt);
    }

    #[test]
    fn an_image_alone_is_a_prompt() {
        let prompt = Prompt {
            text: String::new(),
            files: Vec::new(),
            images: vec![Attachment {
                mime_type: "image/png".into(),
                data: "AAAA".into(),
            }],
        };
        assert!(!prompt.is_empty());
        assert_eq!(prompt.into_message().content().len(), 1);
        assert!(Prompt::text("  ").is_empty());
        assert_eq!(Prompt::text("").into_message().content().len(), 1);
    }
}
