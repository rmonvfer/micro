//! Assembling a ready-to-run agent from the user's configuration, credentials, and workspace.

pub mod attachment_read;
mod child_live;
mod delegated;
pub use child_live::{child_can_steer, steer_child, stop_child, watch_child, ChildLiveSnapshot};
use delegated::DelegatedSessions;

use crate::commands::CliCommands;
use anyhow::anyhow;
use anyhow::Context as _;
use anyhow::Result;
use micro_agent::Agent;
use micro_auth::AuthStore;
use micro_context::InstructionLoader;
use micro_models::Catalog;
use micro_models::ModelDef;
use micro_session::Session;
use micro_session::SessionStore;
use micro_types::Message;
use micro_types::ThinkingLevel;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

const BASE_PROMPT: &str = "You are micro, an agent working in a terminal. Use the \
provided tools to inspect and change the workspace in order to complete tasks. \
Read a file before editing it. Prefer the search tools over shell commands for finding code. \
Be concise: report what you did and what the user should do next. \
For questions about micro itself (its configuration, tools, sandbox, architecture, \
or usage—use the micro_docs tool to consult its built-in documentation. \
For display mathematics, use a Typst math block delimited by `$$` on its own lines. \
Use Typst math syntax, such as `frac(a, b)`, `sqrt(x)`, and `sum_(i=1)^n i`, not LaTeX and not inside backticks. \
Graphical terminals draw pictures: reading an image file puts it on the user's screen as well as \
in front of you, so read one to show it to them";

/// Where a run's model comes from, which decides how it is looked up and what happens when it
/// cannot be used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ModelOrigin {
    /// Named for this run, as loosely as `/model` allows. It has to resolve.
    #[default]
    Named,
    /// Written in the settings, as loosely as `/model` allows. It gives way to the default when it
    /// is gone.
    Configured,
    /// The exact model a conversation was held with. It gives way to the default when it is gone.
    Held,
}

/// How the user asked for a model and provider before anything was resolved.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub model: Option<String>,
    pub model_origin: ModelOrigin,
    pub provider: Option<String>,
    pub thinking: ThinkingLevel,
    /// When this names anything, only these tools are offered to the model.
    pub tools: Vec<String>,
    /// Tools to withhold, whatever else is on offer.
    pub exclude_tools: Vec<String>,
    /// What this run is to look at beyond the usual places, and what it is to leave alone.
    pub resources: Resources,
}

/// Which session a run opens, and what it is called, as the command line asked.
#[derive(Debug, Clone, Default)]
pub struct Opening {
    /// Allow this host to open delegated child sessions.
    pub child_agents: bool,
    /// Register the update tool for hosts that present thread task checklists.
    pub task_checklists: bool,
    /// Offer the tool that reads attached files, for hosts that save files with a conversation.
    pub file_attachments: bool,
    pub questionnaire: Option<micro_commands::ui::UiAsker>,
    pub browser: Option<crate::browser_tool::BrowserChannel>,
    pub device_access: Option<micro_device::DeviceAccess>,
    pub store: Option<SessionStore>,
    pub fork: Option<String>,
    /// A saved session to carry on.
    pub resume: Option<String>,
    /// An exact id to carry on in this workspace, or to start a session under when none has it.
    pub session_id: Option<String>,
    /// The name the session goes by from the start.
    pub name: Option<String>,
}

/// One loaded resource category reported to the host UI on startup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResourceSection {
    /// What the section is called, written as `[Context]`, `[Skills]` and so on.
    pub name: String,
    /// What is in it, by name.
    pub names: Vec<String>,
    /// Where each of them was read from, in the same order.
    pub paths: Vec<String>,
}

/// Everything the first screen says was loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedResources {
    pub sections: Vec<ResourceSection>,
}

impl LoadedResources {
    /// Add a section, unless nothing was found for it.
    pub fn add(&mut self, name: &str, names: Vec<String>, paths: Vec<String>) {
        if names.is_empty() {
            return;
        }
        self.sections.push(ResourceSection {
            name: name.to_string(),
            names,
            paths,
        });
    }

    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }
}

/// Where a run looks for what it loads, when the command line says something about it.
#[derive(Debug, Clone, Default)]
pub struct Resources {
    /// Skills from here as well as from the usual two places.
    pub skills: Vec<PathBuf>,
    pub no_skills: bool,
    /// Prompt templates from here as well.
    pub prompt_templates: Vec<PathBuf>,
    pub no_prompt_templates: bool,
    /// Whether AGENTS.md and its kind are read at all.
    pub no_context_files: bool,
}

/// The two things a run needs from a provider: something to talk to it with, and the credential to
/// talk with.
struct Resolved {
    /// Where the credential's account is served, when the catalog's address is not it.
    base_url: Option<String>,
    client: std::sync::Arc<dyn micro_provider::Provider>,
    api_key: micro_provider::ApiKey,
}

/// Everything a run needs, resolved and ready.
pub struct Runtime {
    /// Reads the files attached to the conversation, when the host asked for it.
    pub attachment_reader: Option<Arc<attachment_read::ReadAttachment>>,
    pub agent: Agent,

    pub notice: Option<String>,
    /// Why the run is on the default model, when the saved one could not be used.
    pub model_notice: Option<String>,
    /// Things that went wrong but did not stop the run, such as a configured MCP server that would
    /// not start.
    pub warnings: Vec<String>,
    /// Shared, because branching and renaming reach the same open session the writer task is
    /// appending to.
    pub session: Arc<Mutex<Session>>,
    /// Whether the session was carried on from disk rather than started.
    pub resumed: bool,
    pub history: Vec<Message>,
    pub model: ModelDef,

    pub subscription: bool,
    pub recorder: tokio::sync::mpsc::UnboundedReceiver<micro_agent::Record>,
    pub activity_recorder: tokio::sync::mpsc::WeakUnboundedSender<micro_agent::Record>,
    /// Delivers agent lifecycle events to remote observers.
    pub forwarder: tokio::task::JoinHandle<()>,
    /// Every time the agent's model or reasoning level is set.
    pub selections: tokio::sync::mpsc::UnboundedReceiver<micro_agent::SelectionChange>,
    /// What a paired phone is told about the session.
    pub snapshot: Arc<Mutex<crate::remote::Snapshot>>,
    /// How the interface runs slash commands.
    pub commands: CliCommands,
    /// The half of the phone seam the interface keeps, so a session handed to a phone can be
    /// reached from one.
    pub remote: crate::remote::Remote,
    /// What was loaded before the session started, for the first screen to name.
    pub resources: LoadedResources,
    pub skills: Vec<micro_skills::Skill>,
}

pub fn pick_model(catalog: &Catalog, selection: &Selection) -> Result<ModelDef> {
    let query = match &selection.model {
        Some(query) => query.clone(),
        None => return default_model(catalog, selection.provider.as_deref()),
    };

    let resolution = catalog.resolve(&query);
    if let Some(model) = resolution.model() {
        return Ok(model.clone());
    }

    let candidates = resolution.candidates();
    if candidates.is_empty() {
        return Err(anyhow!(
            "no model matches `{query}`. Run `micro models` to see what is available."
        ));
    }

    let names: Vec<String> = candidates
        .iter()
        .take(10)
        .map(|model| model.qualified_id())
        .collect();
    Err(anyhow!(
        "`{query}` matches {} models:\n  {}",
        candidates.len(),
        names.join("\n  ")
    ))
}

/// Fold what the providers themselves are serving today into `catalog`.
///
/// A model released since this build shipped is in nobody's bundled catalog, so provider listings
/// can refresh the catalog before a model is selected.
pub async fn merge_live_listings(
    catalog: &mut Catalog,
    store: &AuthStore,
) -> anyhow::Result<crate::codex_models::Freshness> {
    let codex = crate::codex_models::apply(catalog, store).await;
    merge_additional_listings(catalog, store).await;
    codex
}

pub async fn merge_additional_listings(catalog: &mut Catalog, store: &AuthStore) {
    let client = reqwest::Client::new();
    let copilot = match store.resolve(micro_auth::GITHUB_COPILOT).await {
        Ok(credential) => Some(credential),
        Err(error) => {
            // Someone who never signed in to Copilot is not missing anything. Someone whose
            // credential is there and will not come good is, and the reason is theirs to see:
            // otherwise a Copilot model that cannot be asked about looks like one that is not real.
            if store.get(micro_auth::GITHUB_COPILOT).is_some() {
                eprintln!("note: cannot ask GitHub Copilot what it serves: {error}");
            }
            None
        }
    };
    let copilot_base = copilot
        .as_ref()
        .and_then(|credential| micro_auth::copilot::base_url_from_token(credential.token()));
    let credentials = copilot
        .as_ref()
        .map(|credential| micro_models::CopilotCredentials {
            token: credential.token(),
            base_url: copilot_base
                .as_deref()
                .unwrap_or(micro_models::COPILOT_BASE_URL),
        });

    for failure in catalog.merge_live_listings(&client, credentials).await {
        eprintln!("note: {failure}");
    }
}

/// The model a run asked for, taken at its word, for when nothing that could be consulted has heard
/// of it.
///
/// A name that says which provider it belongs to — itself, or through the provider the run chose —
/// is one this build can put a request to. Whether that provider serves it is the provider's answer
/// to give, and it gives it when the request is made.
fn assumed_model(catalog: &Catalog, selection: &Selection) -> Option<ModelDef> {
    let query = selection.model.as_deref()?.trim();
    let (provider, id) = match query.split_once('/') {
        Some((provider, id)) => (provider, id),
        None => (selection.provider.as_deref()?, query),
    };
    catalog.assume(micro_auth::canonical_provider(provider), id)
}

/// Whether micro knows `provider`, from its own table or because the catalog lists models of it.
fn knows_provider(catalog: &Catalog, provider: &str) -> bool {
    micro_auth::providers().contains(&provider) || catalog.by_provider(provider).next().is_some()
}

/// Whether `query` is qualified by a name that belongs to nothing here: neither a provider nor, as
/// in `moonshotai/kimi-k3`, the vendor a provider lists models under. Matching such a query loosely
/// would find a model it was never the name of.
fn is_gone(catalog: &Catalog, query: &str) -> bool {
    let Some((owner, _)) = query.trim().split_once('/') else {
        return false;
    };
    let is_vendor = |id: &str| {
        id.split_once('/')
            .is_some_and(|(vendor, _)| vendor.eq_ignore_ascii_case(owner))
    };
    !knows_provider(catalog, micro_auth::canonical_provider(owner))
        && !catalog.models().iter().any(|model| {
            model.provider.eq_ignore_ascii_case(owner)
                || is_vendor(&model.id)
                || model.aliases.iter().any(|alias| is_vendor(alias))
        })
}

/// The catalog's entry for the model a run asked for, looked up as its origin allows.
fn listed_model(catalog: &Catalog, selection: &Selection) -> Result<ModelDef> {
    let Some(query) = selection.model.as_deref() else {
        return pick_model(catalog, selection);
    };
    let found = match selection.model_origin {
        ModelOrigin::Held => query
            .split_once('/')
            .and_then(|(provider, id)| catalog.get(micro_auth::canonical_provider(provider), id))
            .cloned(),
        ModelOrigin::Configured if is_gone(catalog, query) => None,
        _ => return pick_model(catalog, selection),
    };
    found.ok_or_else(|| anyhow!("nothing here lists `{query}`"))
}

/// Whether the model a run asked for may give way to the default. One named for the run may not,
/// nor may a configured name several models answer to, since only the user can say which was meant.
fn may_give_way(catalog: &Catalog, selection: &Selection) -> bool {
    let Some(query) = selection.model.as_deref() else {
        return false;
    };
    match selection.model_origin {
        ModelOrigin::Named => false,
        ModelOrigin::Held => true,
        ModelOrigin::Configured => {
            is_gone(catalog, query) || catalog.resolve(query).candidates().len() < 2
        }
    }
}

/// Whether the model a session was held with, by its qualified id, belongs to a provider that can
/// still be reached.
fn can_restore(catalog: &Catalog, model_id: &str) -> bool {
    let Some((provider, id)) = model_id.split_once('/') else {
        return false;
    };
    let provider = micro_auth::canonical_provider(provider);
    match catalog.get(provider, id) {
        Some(model) => model.kind() == micro_models::ModelType::Chat,
        None => knows_provider(catalog, provider),
    }
}

/// The model a run uses when the saved one cannot be used: the one the settings name, or the first
/// one there is a credential for.
fn model_without_saved(catalog: &Catalog, settings: &micro_config::Settings) -> Result<ModelDef> {
    let configured = Selection {
        model: settings.model.clone(),
        model_origin: ModelOrigin::Configured,
        provider: settings.provider.clone(),
        ..Selection::default()
    };
    let model = listed_model(catalog, &configured)
        .ok()
        .or_else(|| assumed_model(catalog, &configured))
        .filter(|model| model.kind() == micro_models::ModelType::Chat);
    match model {
        Some(model) => Ok(model),
        None => default_model(catalog, settings.provider.as_deref())
            .or_else(|_| default_model(catalog, None)),
    }
}

/// What is said when a saved model gives way to the one that is running.
pub(crate) fn could_not_restore(saved: &str, running: &str) -> String {
    format!("Could not restore model {saved}. Using {running}.")
}

/// The first model of the requested provider, or of any provider that has a credential.
fn default_model(catalog: &Catalog, provider: Option<&str>) -> Result<ModelDef> {
    let wanted = provider.map(micro_auth::canonical_provider);
    if wanted.is_none()
        && let Ok(auth) = AuthStore::open()
    {
        for known in micro_auth::providers() {
            if auth.status_of(known).is_authenticated()
                && let Some(model) = catalog
                    .models()
                    .iter()
                    .find(|m| m.provider == known && m.kind() == micro_models::ModelType::Chat)
            {
                return Ok(model.clone());
            }
        }
    }
    catalog
        .models()
        .iter()
        .find(|model| wanted.is_none_or(|provider| model.provider == provider))
        .cloned()
        .ok_or_else(|| match provider {
            Some(provider) => anyhow!("no models known for provider `{provider}`"),
            None => anyhow!("the model catalog is empty"),
        })
}

/// Build the agent, opening or resuming a session and wiring durable persistence.
#[allow(clippy::too_many_arguments)]
pub async fn build(
    root: &Path,
    selection: &Selection,
    opening: &Opening,
    settings: &micro_config::Settings,
    trusted: bool,
    sandbox: micro_sandbox::Sandbox,
    access_approver: Option<Arc<dyn micro_tools::AccessApprover>>,
    sandbox_overridden: bool,
) -> Result<Runtime> {
    micro_provider::set_idle_timeout(settings.http_idle_timeout);

    let store = Arc::new(AuthStore::open().context("cannot open the credential store")?);
    let mut catalog = Catalog::load().unwrap_or_else(|_| Catalog::bundled());

    let codex_selected = selection
        .provider
        .as_deref()
        .is_some_and(|p| micro_auth::canonical_provider(p) == micro_auth::OPENAI_CODEX)
        || selection
            .model
            .as_deref()
            .is_some_and(|m| m.starts_with("openai-codex/"));
    let listing = if settings.live_models {
        merge_live_listings(&mut catalog, &store).await
    } else if codex_selected {
        crate::codex_models::apply(&mut catalog, &store).await
    } else {
        Ok(crate::codex_models::Freshness::Current)
    };
    if let Err(error) = listing {
        catalog.apply_codex_listing(&[]);
        if codex_selected && listed_model(&catalog, selection).is_err() {
            return Err(error.context("Could not load Codex models"));
        }
        eprintln!("note: could not refresh Codex models: {error}");
    }

    // A model is looked up so that what it costs and how much it holds are known, not for permission
    // to use it. When neither the catalog on hand nor the provider's own listing has heard of the
    // name, the name is still taken at its word rather than kept from starting.
    let mut taken_at_its_word = None;
    let picked = match listed_model(&catalog, selection) {
        Ok(model) => Ok(model),

        Err(unknown) => {
            if !settings.live_models
                && !codex_selected
                && let Err(error) = merge_live_listings(&mut catalog, &store).await
            {
                catalog.apply_codex_listing(&[]);
                eprintln!("note: could not refresh Codex models: {error}");
            }
            match listed_model(&catalog, selection) {
                Ok(model) => Ok(model),
                Err(_) => match assumed_model(&catalog, selection) {
                    Some(model) => {
                        taken_at_its_word = Some(format!(
                            "nothing here lists `{}`, so it is taken at its word: what it costs and \
                             how much it holds are unknown until {} can be asked.",
                            model.qualified_id(),
                            model.provider
                        ));
                        Ok(model)
                    }
                    None => Err(unknown),
                },
            }
        }
    };
    let saved = selection
        .model
        .as_deref()
        .filter(|_| may_give_way(&catalog, selection));
    let mut model_notice = None;
    let model = match (picked, saved) {
        (Ok(model), None) => model,
        (Ok(model), Some(_)) if model.kind() == micro_models::ModelType::Chat => model,
        (Err(unknown), None) => return Err(unknown),
        (_, Some(saved)) => {
            taken_at_its_word = None;
            let model = model_without_saved(&catalog, settings)?;
            model_notice = Some(could_not_restore(saved, &model.qualified_id()));
            model
        }
    };

    let provider_name = selection
        .provider
        .clone()
        .filter(|_| model_notice.is_none())
        .unwrap_or_else(|| model.provider.clone());
    let recorded_model_cost = taken_at_its_word.is_none().then(|| model.cost.clone());

    let models = micro_provider::ModelRuntime::new(catalog.clone(), Arc::clone(&store));

    let mut resolved = match micro_provider::resolve(&store, &model).await {
        Ok(resolved) => Resolved {
            client: resolved.client,
            api_key: resolved.api_key,
            base_url: resolved.base_url,
        },
        // A provider that would not resolve now may resolve later: a token service having a bad
        // minute is not a session's problem unless it lasts. The credential stays tied to the store
        // so every request asks it again, rather than being frozen as the nothing it is at present.
        Err(_) => Resolved {
            client: micro_provider::client_for_model(&model),
            api_key: micro_provider::ApiKey::Stored {
                store: Arc::clone(&store),
                provider: provider_name.clone(),
                resolved: String::new(),
            },
            base_url: None,
        },
    };

    let notice = match (
        resolved.api_key.is_blank(),
        store.get(&provider_name).is_some(),
    ) {
        (false, _) => None,
        (true, true) => Some(format!(
            "The stored credential for {provider_name} is empty. Run `/login \
             {provider_name}` to replace it."
        )),
        (true, false) => Some(format!(
            "Not signed in to {provider_name}. Run `/login {provider_name}`, or `/model` \
             to choose a service you are signed in to."
        )),
    };

    if micro_auth::canonical_provider(&provider_name) == "openai-codex" {
        let transport = micro_provider::Transport::named(&settings.transport).unwrap_or_default();
        resolved.client =
            std::sync::Arc::new(micro_provider::Codex::new().with_transport(transport));
    }

    let sessions = match &opening.store {
        Some(store) => store.clone(),
        None => SessionStore::from_env().context("cannot open the session store")?,
    };
    let (mut session, history, resumed) = open_session(&sessions, opening, root, &model).await?;
    if let Some(name) = opening
        .name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
    {
        session
            .rename(name)
            .await
            .context("cannot name the session")?;
    }
    // The session moves to the model that answers in place of the one it was held with, so this is
    // said once.
    let held_with = session.meta().model_id.clone();
    if resumed
        && selection.model_origin != ModelOrigin::Named
        && !held_with.is_empty()
        && !can_restore(&catalog, &held_with)
    {
        let running = model.qualified_id();
        model_notice = Some(could_not_restore(&held_with, &running));
        session
            .set_model_id(running)
            .await
            .context("cannot record the session's model")?;
    }
    let session_id = session.id().to_string();
    let session = Arc::new(Mutex::new(session));

    let (decisions, refusals) = tokio::sync::mpsc::unbounded_channel();
    let guard = crate::sandbox::guard(&sandbox, Some(decisions));
    let mut tools = micro_tools::builtin_tools(root.to_path_buf(), guard.clone());
    let attachment_reader = opening.file_attachments.then(|| {
        let reader = Arc::new(attachment_read::ReadAttachment::new(
            sessions.root(),
            &history,
        ));
        tools.push(reader.clone());
        reader
    });
    let child_agents = opening.child_agents && !sessions.is_in_memory();
    if child_agents {
        tools.push(Arc::new(micro_agent::SubagentTool));
    }
    if let Some(approver) = access_approver {
        tools.push(Arc::new(micro_tools::RequestSandboxAccess::new(
            guard.clone(),
            approver,
        )));
    }

    if let Some(asker) = &opening.questionnaire {
        tools.push(Arc::new(crate::questionnaire::AskUser::new(asker.clone())));
    }

    if let Some(browser) = &opening.browser {
        tools.push(Arc::new(browser.clone()));
    }

    let builtin: Vec<String> = tools.iter().map(|tool| tool.definition().name).collect();

    let mcp = mcp_servers(root, trusted, &store, selection);
    let mcp_notices = connect_mcp(&mcp, &mut tools).await;
    if opening.task_checklists {
        let name = crate::tasks::UPDATE_PLAN;
        if !tools.iter().any(|tool| tool.definition().name == name) {
            tools.push(Arc::new(crate::tasks::UpdatePlan));
        }
        let name = crate::tasks::PROPOSE_PLAN;
        if !tools.iter().any(|tool| tool.definition().name == name) {
            tools.push(Arc::new(crate::tasks::ProposePlan));
        }
    }
    if let Some(access) = &opening.device_access
        && !tools.iter().any(|tool| tool.definition().name == "device")
    {
        tools.push(Arc::new(micro_device::DeviceTool::new(access.clone())));
    }

    let codemode = crate::codemode::wanted(&selection.tools, &selection.exclude_tools);
    if codemode {
        tools.push(crate::codemode::tool(
            settings,
            Arc::clone(&session),
            models.clone(),
        ));
    }

    let tools = offered(tools, &selection.tools, &selection.exclude_tools);
    let tools = with_search(tools, &mcp.arrivals());
    let undeclared = undeclared_servers(&mcp, &tools);
    let mcp_section = mcp.prompt_section(&undeclared, codemode);
    let servers_section = crate::mcp::ServersSection::new(mcp.clone(), undeclared, codemode);

    let available_tools: Vec<String> = tools.iter().map(|tool| tool.definition().name).collect();
    let default_tools = crate::default_tools::DefaultTools::new(
        builtin.clone(),
        settings.default_tools.clone(),
        root,
        trusted,
        !selection.tools.is_empty(),
    );
    let initial_offer = default_tools.initial_offer(&available_tools);
    let tool_names: Vec<String> = initial_offer
        .clone()
        .unwrap_or_else(|| available_tools.clone());

    let context = load_context(
        root,
        settings.skill_commands,
        trusted,
        &selection.resources,
        mcp_section.as_deref(),
    )
    .await;
    if settings.quiet_startup.lists_resources() {
        for diagnostic in &context.diagnostics {
            eprintln!("note: {diagnostic}");
        }
    }

    let prompts = load_prompts(root, trusted, &selection.resources);
    let resources = resources(&context, &prompts);

    let (recorder, receiver) = tokio::sync::mpsc::unbounded_channel();
    let activity_recorder = recorder.downgrade();
    tokio::spawn(record_decisions(refusals, recorder.clone()));

    let mut warnings = mcp_notices;
    warnings.extend(taken_at_its_word);
    if sandbox.policy().allows_all_writes() {
        let _ = recorder.send(micro_agent::Record::Event {
            event: micro_types::LedgerEvent::SandboxDecision {
                policy: sandbox.policy().name().to_string(),
                operation: "session-start".to_string(),
                path_or_host: root.display().to_string(),
                allowed: true,
                tool_call_id: None,
            },
            blobs: Vec::new(),
        });
        warnings.push(format!(
            "the sandbox is off: commands run under `{}` can reach anything you can. \
             `--sandbox workspace-write` confines them to {}.",
            sandbox.policy(),
            root.display()
        ));
    }

    let (watching, watched) = tokio::sync::mpsc::unbounded_channel();
    let (selection_watch, selections) = tokio::sync::mpsc::unbounded_channel();

    let skills = context.skills.clone();

    let offered_tools: Arc<std::sync::RwLock<Option<Vec<String>>>> =
        Arc::new(std::sync::RwLock::new(initial_offer));
    let agent = Agent::new(
        Arc::clone(&resolved.client),
        tools,
        with_host(
            model.to_runtime(selection.thinking),
            resolved.base_url.as_deref(),
        ),
        resolved.api_key.clone(),
    )
    .with_offered_tools(Arc::clone(&offered_tools))
    .with_arrivals(mcp.arrivals())
    .with_live_section(Arc::new(servers_section), mcp_section.clone())
    .with_prefix_spans(context.prefix_spans)
    .with_system_prompt(context.system_prompt)
    .with_history(history.clone())
    .with_context_window(model.context_window as usize)
    .with_recorder(recorder)
    .with_observer(watching)
    .with_selection_watch(selection_watch)
    .with_cache_key(session_id.clone())
    .with_compaction_budgets(compaction_budgets(&settings.compaction))
    .with_image_limits(image_limits(&settings.image_limits))
    .with_cache_warming(cache_warming(settings));

    let agent = match recorded_model_cost {
        Some(cost) => agent.with_model_cost(cost),
        None => agent,
    };

    let agent = if child_agents {
        agent.with_child_sessions(Arc::new(DelegatedSessions {
            sessions: sessions.clone(),
            parent: Arc::clone(&session),
            workspace: root.to_path_buf(),
            catalog: Arc::new(catalog.clone()),
        }))
    } else {
        agent
    };
    let prefix = agent.prefix_control();
    let cache_warming = agent.cache_warming_watch();

    let agent = match settings.auto_compact {
        true => agent,
        false => agent.without_compaction(),
    };

    let agent = match spending_limit(settings, &sessions, &catalog, &session_id, &model).await {
        Some(budget) => agent.with_budget(budget),
        None => agent,
    };

    let mirror: crate::remote::Mirror = Arc::default();
    let forwarder = tokio::spawn(forward_events(watched, Arc::clone(&mirror)));

    let (seam, remote) = crate::remote::Seam::build();
    let snapshot = Arc::new(Mutex::new(crate::remote::Snapshot {
        model: model.qualified_id(),
        provider: model.provider.clone(),
        thinking: model
            .to_runtime(selection.thinking)
            .thinking
            .as_str()
            .to_string(),
        session_name: session_id.clone(),
        cwd: root.display().to_string(),
    }));
    let commands = CliCommands::new(crate::commands::HostParts {
        catalog,
        auth: Arc::clone(&store),
        sessions,
        workspace: root.to_path_buf(),
        provider: provider_name,
        model: model.clone(),
        session: Arc::clone(&session),
        session_id,
        prefix,
        config_home: micro_dirs::config_dir().unwrap_or_default(),
        data_home: micro_dirs::data_dir().unwrap_or_default(),
        scoped_models: settings.scoped_models.clone(),
        resources: selection.resources.clone(),
        tree_filter: settings.tree_filter_mode,
        cache_warming: cache_warming.clone(),
        skills_enabled: settings.skill_commands,
        collapse_changelog: settings.collapse_changelog,
        thinking: selection.thinking,
        anthropic_extra_usage: settings.anthropic_extra_usage,
        prompts,
        skills: skills.clone(),
        tool_names,
        mcp,
        mcp_section,
        available_tools,
        default_tools,
        offered_tools,
        sandbox: guard.clone(),
        project_trusted: trusted,
        sandbox_overridden,
        seam,
        mirror,
        snapshot: Arc::clone(&snapshot),
    });

    Ok(Runtime {
        attachment_reader,
        agent,
        notice,
        model_notice,
        warnings,
        session,
        resumed,
        history,

        subscription: resolved.api_key.as_str().starts_with("sk-ant-oat"),
        resources,
        remote,
        model,
        recorder: receiver,
        activity_recorder,
        forwarder,
        selections,
        snapshot,
        commands,
        skills,
    })
}

/// When the settings have micro keep a prompt cache warm, and how long each provider keeps one.
pub fn cache_warming(settings: &micro_config::Settings) -> micro_agent::CacheWarming {
    micro_agent::CacheWarming {
        mode: match settings.cache_warming {
            micro_config::CacheWarming::Off => micro_agent::CacheWarmingMode::Off,
            micro_config::CacheWarming::Streaming => micro_agent::CacheWarmingMode::Streaming,
            micro_config::CacheWarming::Idle => micro_agent::CacheWarmingMode::Idle,
        },
        lifetimes: settings
            .prompt_cache_lifetimes
            .iter()
            .map(|(key, seconds)| (key.clone(), std::time::Duration::from_secs(*seconds)))
            .collect(),
    }
}

/// The compaction budgets the settings name, ordinary and per model, each model's falling back
/// field by field to the ordinary ones.
pub fn compaction_budgets(
    settings: &micro_config::CompactionSettings,
) -> micro_context::CompactionBudgets {
    let tokens =
        |value: Option<u64>| value.map(|value| usize::try_from(value).unwrap_or(usize::MAX));
    let budget = |reserve: Option<u64>, keep: Option<u64>| micro_context::CompactionBudget {
        reserve_tokens: tokens(reserve),
        keep_recent_tokens: tokens(keep),
    };
    let ordinary = budget(settings.reserve_tokens, settings.keep_recent_tokens);
    micro_context::CompactionBudgets {
        ordinary,
        models: settings
            .model_overrides
            .iter()
            .map(|(model, own)| {
                (
                    model.clone(),
                    budget(own.reserve_tokens, own.keep_recent_tokens).or(ordinary),
                )
            })
            .collect(),
    }
}

/// The image limits the settings name, ordinary and per model, each falling back limit by limit
/// to the ordinary ones and then to micro's defaults.
pub fn image_limits(
    settings: &micro_config::ImageLimitSettings,
) -> micro_tools::images::ImageLimitTable {
    let limits = |values: micro_config::ImageLimitValues| {
        let defaults = micro_tools::images::ImageLimits::default();
        micro_tools::images::ImageLimits {
            max_width: values.max_width.unwrap_or(defaults.max_width).max(1),
            max_height: values.max_height.unwrap_or(defaults.max_height).max(1),
            max_bytes: values
                .max_bytes
                .map(|bytes| usize::try_from(bytes).unwrap_or(usize::MAX))
                .unwrap_or(defaults.max_bytes),
            jpeg_quality: values
                .jpeg_quality
                .unwrap_or(defaults.jpeg_quality)
                .clamp(1, 100),
        }
    };
    micro_tools::images::ImageLimitTable {
        ordinary: limits(settings.limits),
        models: settings
            .model_overrides
            .iter()
            .map(|(model, own)| (model.clone(), limits(own.or(settings.limits))))
            .collect(),
    }
}

/// Open the session a run asked for: one to resume, one under an exact id, or a fresh one.
async fn open_session(
    sessions: &SessionStore,
    opening: &Opening,
    root: &Path,
    model: &ModelDef,
) -> Result<(Session, Vec<Message>, bool)> {
    if let Some(reference) = &opening.fork {
        let (source, id) = sessions.resolve_reference(reference, root).await?;
        let source = source.load(&id).await?;
        let forked = sessions
            .fork_loaded(&source.session, root, source.session.tree().head())
            .await?;
        let history = forked.branch();
        return Ok((forked, history, true));
    }
    let resume = match (&opening.resume, &opening.session_id) {
        (Some(id), _) => Some(id.as_str()),
        (None, Some(id)) if sessions.exists(id).await? => {
            let workspace = sessions.meta(id).await?.workspace;
            if !workspace.as_os_str().is_empty() && workspace != root {
                return Err(anyhow!(
                    "session {id} belongs to {}, not this workspace",
                    workspace.display()
                ));
            }
            Some(id.as_str())
        }
        (None, Some(id)) => {
            eprintln!("note: no session in this workspace has id {id}; starting one under it");
            let session = sessions
                .create_with_id(id, root, model.qualified_id())
                .await?;
            return Ok((session, Vec::new(), false));
        }
        (None, None) => None,
    };

    match resume {
        Some(id) => {
            let (source, id) = sessions.resolve_reference(id, root).await?;
            let loaded = source.load(&id).await?;
            if loaded.skipped_lines > 0 {
                eprintln!(
                    "note: skipped {} unreadable line(s) in session {id}",
                    loaded.skipped_lines
                );
            }
            Ok((loaded.session, loaded.messages, true))
        }
        None => Ok((
            sessions.create(root, model.qualified_id()).await?,
            Vec::new(),
            false,
        )),
    }
}

/// Record tool policy decisions.
async fn record_decisions(
    mut decisions: tokio::sync::mpsc::UnboundedReceiver<micro_types::LedgerEvent>,
    recorder: tokio::sync::mpsc::UnboundedSender<micro_agent::Record>,
) {
    while let Some(event) = decisions.recv().await {
        let sent = recorder.send(micro_agent::Record::Event {
            event,
            blobs: Vec::new(),
        });
        if sent.is_err() {
            return;
        }
    }
}

mod context;
mod persistence;
#[cfg(test)]
mod tests;

pub use context::discover_file_commands;
use context::{
    connect_mcp, forward_events, mcp_servers, offered, resources, spending_limit,
    undeclared_servers, with_search,
};
pub(crate) use context::{load_context, load_prompts};
use persistence::append_record;
pub use persistence::{persist, Persistence, PersistenceFlusher};

pub fn workspace(requested: &Path) -> Result<PathBuf> {
    requested
        .canonicalize()
        .with_context(|| format!("workspace not found: {}", requested.display()))
}

/// Point a model at the host its credential names, when the credential names one.
pub fn with_host(mut model: micro_types::Model, base_url: Option<&str>) -> micro_types::Model {
    if let Some(base_url) = base_url.filter(|host| !host.trim().is_empty()) {
        model.base_url = base_url.to_string();
    }
    model
}
