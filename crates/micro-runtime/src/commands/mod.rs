//! Running slash commands on behalf of the interface.

use async_trait::async_trait;
use micro_auth::AuthStore;
use micro_commands::host::Applied;
use micro_commands::host::BashRun;
use micro_commands::host::Commands;
use micro_commands::host::ConversationState;
use micro_commands::host::Listings;
use micro_commands::ui::UiAsker;
use micro_commands::CommandContext;
use micro_commands::CommandOutcome;
use micro_commands::MenuItem;
use micro_commands::Picker;
use micro_models::Catalog;
use micro_models::ModelDef;
use micro_sandbox::SandboxPolicy;
use micro_session::Session;
use micro_session::SessionStore;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

pub struct CliCommands {
    catalog: Catalog,
    auth: Arc<AuthStore>,
    /// Every model of every type and the credentials to call them, which a virtual model's
    /// router dispatches through.
    models: micro_provider::ModelRuntime,
    sessions: SessionStore,
    workspace: PathBuf,
    provider: String,
    model: ModelDef,

    session: Arc<Mutex<Session>>,
    /// Held alongside so a command can be answered without waiting on the writer.
    session_id: String,

    prefix: micro_agent::PrefixControl,
    /// Where micro keeps what the user has settled, which is where a trust decision and a
    /// remembered model are written.
    config_home: PathBuf,
    /// Where micro keeps what it produced, which is where a phone pairing is written.
    data_home: PathBuf,

    skills_enabled: bool,
    scoped_models: Vec<String>,
    /// What this run was told to look at beyond the usual places, so a reload looks in the same
    /// places the first load did.
    resources: crate::runtime::Resources,
    tree_filter: micro_config::TreeFilter,
    /// What the agent's prompt-cache warmer is doing, for `/session`.
    cache_warming: micro_agent::WarmingWatch,

    collapse_changelog: bool,
    /// How hard the model is being asked to reason, so a model swap keeps it.
    thinking: micro_types::ThinkingLevel,
    /// The extension host, so a command an extension registered can be run.
    extensions: Option<Arc<micro_extensions::Host>>,
    /// How a phone reaches the interface, once this session has been handed to one.
    seam: crate::remote::Seam,
    /// Where the run is copied to while a phone is watching.
    mirror: crate::remote::Mirror,
    /// What the phone is told about the session.
    snapshot: Arc<Mutex<crate::remote::Snapshot>>,

    remote_started: bool,
    /// Warn that a subscription credential bills per token here.
    anthropic_extra_usage: bool,
    warned_about_extra_usage: bool,
    /// The user's own prompt files, which become commands named after them.
    prompts: Vec<micro_prompts::PromptTemplate>,
    /// The user's reusable instructions, which can be run explicitly by name.
    skills: Vec<micro_skills::Skill>,

    model_source: micro_agent::ModelSource,
    /// Every tool this run actually offers the model.
    tool_names: Vec<String>,
    /// The configured MCP servers, for `/mcp`.
    mcp: micro_mcp::Servers,
    /// What the system prompt says about servers whose tools are not declared.
    mcp_section: Option<String>,
    /// Where something finished in the background, such as a sign-in, is announced.
    notifier: Option<UiAsker>,
    /// Flushes queued session writes before swapping `*self.session.lock().await`.
    flusher: Option<crate::runtime::PersistenceFlusher>,
    /// Every tool the agent has, offered or not.
    available_tools: Vec<String>,
    /// What the `default_tools` setting selected, so `/reload` can turn on what it newly names.
    default_tools: crate::default_tools::DefaultTools,
    /// The agent's list of the tools it offers the model.
    offered_tools: Arc<std::sync::RwLock<Option<Vec<String>>>>,
    /// The policy that commands in this session currently use.
    sandbox: micro_tools::Guard,
    /// Whether this workspace was trusted when the session started.
    project_trusted: bool,
    /// Whether a command-line policy overrides settings for this run.
    sandbox_overridden: bool,
}

/// What `/session` says about the prompt-cache warmer.
fn warming_report(watch: &micro_agent::WarmingWatch) -> micro_commands::CacheWarmingReport {
    let status = watch.status();
    let mode = match watch.mode() {
        micro_agent::CacheWarmingMode::Off => "off",
        micro_agent::CacheWarmingMode::Streaming => "streaming",
        micro_agent::CacheWarmingMode::Idle => "idle",
    };
    micro_commands::CacheWarmingReport {
        mode: mode.to_string(),
        status: micro_agent::format_warming_status(&status, std::time::SystemTime::now()),
        costs: status
            .decision
            .filter(|decision| decision.economics_available)
            .map(|decision| (decision.miss_cost, decision.warm_cost)),
    }
}

pub struct HostParts {
    pub catalog: Catalog,
    pub auth: Arc<AuthStore>,
    pub models: micro_provider::ModelRuntime,
    pub sessions: SessionStore,
    pub workspace: PathBuf,
    pub provider: String,
    pub model: ModelDef,
    pub session: Arc<Mutex<Session>>,
    pub session_id: String,
    /// The agent's handle for what the model is told before the conversation.
    pub prefix: micro_agent::PrefixControl,
    pub config_home: PathBuf,
    pub data_home: PathBuf,
    pub skills_enabled: bool,
    /// The models the workspace put on its shortlist, which the model list opens on.
    pub scoped_models: Vec<String>,
    pub resources: crate::runtime::Resources,
    pub tree_filter: micro_config::TreeFilter,
    pub cache_warming: micro_agent::WarmingWatch,
    pub collapse_changelog: bool,
    pub thinking: micro_types::ThinkingLevel,
    pub anthropic_extra_usage: bool,
    pub extensions: Option<Arc<micro_extensions::Host>>,
    pub prompts: Vec<micro_prompts::PromptTemplate>,
    pub skills: Vec<micro_skills::Skill>,
    pub tool_names: Vec<String>,
    pub mcp: micro_mcp::Servers,
    pub mcp_section: Option<String>,
    pub available_tools: Vec<String>,
    pub default_tools: crate::default_tools::DefaultTools,
    pub offered_tools: Arc<std::sync::RwLock<Option<Vec<String>>>>,
    pub sandbox: micro_tools::Guard,
    pub project_trusted: bool,
    pub sandbox_overridden: bool,
    /// How a phone reaches the interface, once this session has been handed to one.
    pub seam: crate::remote::Seam,
    /// Where the run is copied to while a phone is watching.
    pub mirror: crate::remote::Mirror,
    /// What the phone is told about the session, kept current as it changes.
    pub snapshot: std::sync::Arc<Mutex<crate::remote::Snapshot>>,
}

impl CliCommands {
    pub fn prompt_templates(&self) -> &[micro_prompts::PromptTemplate] {
        &self.prompts
    }

    pub fn skills(&self) -> &[micro_skills::Skill] {
        &self.skills
    }

    pub fn extensions(&self) -> Option<&micro_extensions::Host> {
        self.extensions.as_deref()
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn command_menu(&self) -> Vec<MenuItem> {
        let mut known: std::collections::HashSet<String> = micro_commands::commands()
            .iter()
            .map(|command| command.name.to_string())
            .collect();
        let from_host = self
            .extensions
            .iter()
            .flat_map(|host| &host.loaded().extensions)
            .flat_map(|extension| &extension.commands)
            .map(|command| (&command.name, &command.description));
        let skills = self
            .skills
            .iter()
            .map(|skill| (&skill.name, &skill.description));
        let prompts = self
            .prompts
            .iter()
            .map(|prompt| (&prompt.name, &prompt.description));
        prompts
            .chain(skills)
            .chain(from_host)
            .filter(|(name, _)| known.insert((*name).clone()))
            .map(|(name, description)| MenuItem {
                value: name.clone(),
                description: description.clone(),
                raw: None,
            })
            .collect()
    }

    pub fn new(parts: HostParts) -> Self {
        CliCommands {
            catalog: parts.catalog,
            auth: parts.auth,
            models: parts.models,
            sessions: parts.sessions,
            workspace: parts.workspace,
            provider: parts.provider,
            model: parts.model,
            session: parts.session,
            session_id: parts.session_id,
            prefix: parts.prefix,
            config_home: parts.config_home,
            data_home: parts.data_home,
            skills_enabled: parts.skills_enabled,
            scoped_models: parts.scoped_models,
            resources: parts.resources,
            tree_filter: parts.tree_filter,
            cache_warming: parts.cache_warming,
            collapse_changelog: parts.collapse_changelog,
            thinking: parts.thinking,
            extensions: parts.extensions,
            anthropic_extra_usage: parts.anthropic_extra_usage,
            warned_about_extra_usage: false,
            prompts: parts.prompts,
            skills: parts.skills,
            seam: parts.seam,
            mirror: parts.mirror,
            snapshot: parts.snapshot,
            remote_started: false,
            model_source: micro_agent::ModelSource::Set,
            tool_names: parts.tool_names,
            mcp: parts.mcp,
            mcp_section: parts.mcp_section,
            notifier: None,
            flusher: None,
            available_tools: parts.available_tools,
            default_tools: parts.default_tools,
            offered_tools: parts.offered_tools,
            sandbox: parts.sandbox,
            project_trusted: parts.project_trusted,
            sandbox_overridden: parts.sandbox_overridden,
        }
    }

    /// Announce what finishes in the background through `notifier`.
    pub fn set_notifier(&mut self, notifier: UiAsker) {
        self.notifier = Some(notifier);
    }

    /// Flush queued persistence records before swapping the active session.
    pub fn set_flusher(&mut self, flusher: crate::runtime::PersistenceFlusher) {
        self.flusher = Some(flusher);
    }

    async fn swap_session(&mut self, next: Session) -> String {
        if let Some(flusher) = &self.flusher {
            flusher.flush().await;
        }
        let mut held = self.session.lock().await;
        let previous = held.path().display().to_string();
        self.session_id = next.id().to_string();
        *held = next;
        previous
    }

    /// Resolve a model into everything the agent needs to run it: a client for its provider and a
    /// credential to reach it.
    fn remember_model(&self, model: &ModelDef) -> Result<(), String> {
        let path = self.config_home.join(micro_config::FILE_NAME);
        let mut config = micro_config::Config::load_from(&path)
            .map_err(|error| format!("cannot read the settings: {error}"))?;
        config.model = Some(model.qualified_id());
        config.provider = Some(model.provider.clone());
        config
            .save_to(&path)
            .map_err(|error| format!("cannot write the settings: {error}"))
    }

    /// Write the chosen thinking level to the settings, so the next run uses it.
    fn remember_thinking(&self, level: micro_types::ThinkingLevel) -> Result<(), String> {
        let path = self.config_home.join(micro_config::FILE_NAME);
        let mut config = micro_config::Config::load_from(&path)
            .map_err(|error| format!("cannot read the settings: {error}"))?;
        config.thinking = Some(level);
        config
            .save_to(&path)
            .map_err(|error| format!("cannot write the settings: {error}"))
    }

    /// Open sandbox controls or apply a selected scope and policy.
    fn sandbox_command(&self, argument: Option<&str>) -> CommandOutcome {
        let requested = argument.unwrap_or_default().trim();
        if requested.is_empty() {
            let policy = self.sandbox.sandbox().policy().name();
            let source = if self.sandbox_overridden {
                "command line"
            } else if self.project_trusted
                && micro_config::ProjectConfig::load(&self.workspace, true)
                    .ok()
                    .and_then(|config| config.sandbox)
                    .is_some()
            {
                "project settings"
            } else {
                "user settings or default"
            };
            return CommandOutcome::Choose(
                Picker::new(
                    format!("Sandbox: {policy} ({source})"),
                    vec![
                        micro_commands::PickerItem::new(
                            "Session access",
                            "change access for commands in this session",
                            "/sandbox session",
                        ),
                        micro_commands::PickerItem::new(
                            "User default",
                            "choose the policy new sessions use",
                            "/sandbox user",
                        ),
                        micro_commands::PickerItem::new(
                            "Project policy",
                            match self.project_trusted {
                                true => "choose the policy this trusted project uses",
                                false => "trust this project before saving a project policy",
                            },
                            "/sandbox project",
                        ),
                    ],
                )
                .titled(),
            );
        }

        let scope = requested.split_whitespace().next().unwrap_or_default();
        if !["session", "user", "project"].contains(&scope) {
            return CommandOutcome::error("Usage: /sandbox [session|user|project]");
        }
        let selected = requested[scope.len()..].trim();
        if selected.is_empty() {
            let current = match scope {
                "session" => self.sandbox.sandbox().policy().name().to_string(),
                "user" => {
                    micro_config::Config::load_from(self.config_home.join(micro_config::FILE_NAME))
                        .ok()
                        .and_then(|config| config.sandbox)
                        .and_then(|value| value.as_str().map(str::to_string))
                        .unwrap_or_else(|| "workspace-write".to_string())
                }
                "project" => {
                    micro_config::ProjectConfig::load(&self.workspace, self.project_trusted)
                        .ok()
                        .and_then(|config| config.sandbox)
                        .and_then(|value| value.as_str().map(str::to_string))
                        .unwrap_or_else(|| "workspace-write".to_string())
                }
                _ => unreachable!(),
            };
            return CommandOutcome::Choose(
                Picker::new(
                    match scope {
                        "session" => "Session sandbox",
                        "user" => "User sandbox default",
                        "project" => "Project sandbox policy",
                        _ => unreachable!(),
                    },
                    [
                        ("read-only", "read anything, write nothing"),
                        ("workspace-write", "write inside the workspace only"),
                        ("full", "no command confinement"),
                    ]
                    .into_iter()
                    .map(|(policy, detail)| {
                        micro_commands::PickerItem::new(
                            policy,
                            detail,
                            format!("/sandbox {scope} {policy}"),
                        )
                        .current(policy == current)
                    })
                    .collect(),
                )
                .titled(),
            );
        }

        CommandOutcome::Sandbox {
            argument: Some(requested.to_string()),
        }
    }

    /// Apply a sandbox choice selected from the configuration UI.
    async fn sandbox(&mut self, argument: Option<&str>) -> Applied {
        let Some(argument) = argument else {
            return Applied::error("Choose a sandbox scope and policy.");
        };
        let mut parts = argument.split_whitespace();
        let (Some(scope), Some(policy), None) = (parts.next(), parts.next(), parts.next()) else {
            return Applied::error("Usage: /sandbox <session|user|project> <policy>");
        };
        let policy = match policy.parse::<SandboxPolicy>() {
            Ok(policy) => policy,
            Err(error) => return Applied::error(error.to_string()),
        };

        match scope {
            "session" => {
                self.sandbox
                    .set_sandbox(self.sandbox.sandbox_with_policy(policy.clone()));
                Applied::note(format!(
                    "Session sandbox is now {}. This grant ends when the session ends.",
                    policy.name()
                ))
            }
            "user" => {
                let path = self.config_home.join(micro_config::FILE_NAME);
                let mut config = match micro_config::Config::load_from(&path) {
                    Ok(config) => config,
                    Err(error) => {
                        return Applied::error(format!("Cannot read the settings: {error}"));
                    }
                };
                config.sandbox =
                    Some(serde_json::to_value(policy).expect("sandbox policy serializes"));
                match config.save_to(&path) {
                    Ok(()) => Applied::note("Saved the user sandbox default for new sessions."),
                    Err(error) => Applied::error(format!("Could not save the settings: {error}")),
                }
            }
            "project" => {
                if !self.project_trusted {
                    return Applied::error(
                        "Trust this project with `/trust on` before saving a project sandbox policy.",
                    );
                }
                let path = micro_config::ProjectConfig::path(&self.workspace);
                let mut settings = match fs::read_to_string(&path) {
                    Ok(contents) if !contents.trim().is_empty() => {
                        match serde_json::from_str::<serde_json::Map<String, Value>>(&contents) {
                            Ok(settings) => settings,
                            Err(error) => {
                                return Applied::error(format!(
                                    "Cannot read the project settings: {error}"
                                ));
                            }
                        }
                    }
                    Ok(_) => serde_json::Map::new(),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        serde_json::Map::new()
                    }
                    Err(error) => {
                        return Applied::error(format!(
                            "Cannot read the project settings: {error}"
                        ));
                    }
                };
                settings.insert(
                    "sandbox".to_string(),
                    serde_json::to_value(policy).expect("sandbox policy serializes"),
                );
                let Some(parent) = path.parent() else {
                    return Applied::error("Cannot find the project settings directory.");
                };
                if let Err(error) = fs::create_dir_all(parent)
                    .and_then(|()| {
                        serde_json::to_string_pretty(&settings).map_err(std::io::Error::other)
                    })
                    .and_then(|contents| fs::write(&path, format!("{contents}\n")))
                {
                    return Applied::error(format!("Could not save the project settings: {error}"));
                }
                Applied::note(
                    "Saved the sandbox policy for this trusted project. New sessions will use it.",
                )
            }
            _ => Applied::error("Usage: /sandbox <session|user|project> <policy>"),
        }
    }

    /// Run one of the user's own prompt files, if the line names one.
    fn prompt_command(&self, line: &str) -> Option<CommandOutcome> {
        let (name, arguments) = command_parts(line)?;
        let template = self.prompts.iter().find(|template| template.name == name)?;
        Some(CommandOutcome::Send {
            prompt: template.render(arguments),
        })
    }

    /// Run a skill explicitly, adding any text after its name as the user's request.
    async fn skill_command(&self, line: &str) -> Option<CommandOutcome> {
        let (name, arguments) = command_parts(line)?;
        let skill = self.skills.iter().find(|skill| skill.name == name)?;
        let source = match tokio::fs::read_to_string(&skill.path).await {
            Ok(source) => source,
            Err(error) => {
                return Some(CommandOutcome::error(format!(
                    "Could not read /{name}: {error}"
                )));
            }
        };
        let parsed = micro_skills::parse_frontmatter(&source);
        let instructions = parsed.body().trim();
        if instructions.is_empty() {
            return Some(CommandOutcome::error(format!(
                "/{name} has no instructions."
            )));
        }
        let prompt = match arguments.trim() {
            "" => instructions.to_string(),
            request => format!("{instructions}\n\n{request}"),
        };
        Some(CommandOutcome::Send { prompt })
    }

    /// What a sign-in leaves behind, however the credential was collected.
    async fn signed_in(&mut self, provider: &str) -> Applied {
        if micro_auth::canonical_provider(provider)
            == micro_auth::canonical_provider(&self.model.provider)
        {
            let model = self.model.clone();
            return match self.swap_to(&model, false).await {
                Applied::Model { swap, .. } => Applied::Model {
                    swap,
                    note: Some(format!("Signed in to {provider}.")),
                },
                other => other,
            };
        }

        Applied::note(format!(
            "Signed in to {provider}. Run `/model` to use one of its models."
        ))
    }

    /// Switch the session to `model`, and make it the default for later sessions when `save` is set.
    async fn swap_to(&mut self, model: &ModelDef, save: bool) -> Applied {
        let resolved = match self.virtual_client(model) {
            Some(routed) => Ok(routed),
            None => micro_provider::resolve(&self.auth, model).await,
        };
        let resolved = match resolved {
            Ok(resolved) => resolved,
            Err(error) => {
                return Applied::error(format!(
                    "Cannot use {}: {error}. Try `micro auth login {}`.",
                    model.qualified_id(),
                    model.provider
                ));
            }
        };

        if resolved.api_key.is_blank() {
            return Applied::error(format!(
                "No credential for {}. Run `micro auth login {}`.",
                model.provider, model.provider
            ));
        }

        let source = std::mem::replace(&mut self.model_source, micro_agent::ModelSource::Set);

        self.provider = model.provider.clone();
        self.model = model.clone();
        let session_model = model.qualified_id();
        if let Err(error) = self.session.lock().await.set_model_id(session_model).await {
            return Applied::error(format!("Could not update the session model: {error}"));
        }

        let remembered = match save {
            true => self.remember_model(model),
            false => Ok(()),
        };

        let mut note = match self.subscription_warning(resolved.api_key.as_str(), &model.provider) {
            Some(warning) => format!("Model: {}\n{warning}", model.qualified_id()),
            None => format!("Model: {}", model.qualified_id()),
        };
        match remembered {
            Ok(()) if save => note.push_str("\nSaved as the default model."),
            Ok(()) => {}
            Err(error) => note.push_str(&format!("\nIt was not saved as the default: {error}")),
        }

        Applied::Model {
            swap: Box::new(micro_agent::ModelSwap {
                provider: resolved.client,

                model: crate::runtime::with_host(
                    model.to_runtime(self.thinking),
                    resolved.base_url.as_deref(),
                ),
                api_key: resolved.api_key,
                context_window: model.context_window as usize,
                cost: model.cost.clone(),
                name: model.name.clone(),
                source,
            }),
            note: Some(note),
        }
    }

    /// The router a virtual model is used through, which needs no credential of its own.
    fn virtual_client(&self, model: &ModelDef) -> Option<micro_provider::ResolvedProvider> {
        if model.api != micro_models::WireApi::Virtual {
            return None;
        }
        let host = self.extensions.as_ref()?;
        let router = crate::virtual_models::Router::new(
            Arc::clone(host),
            self.models.clone(),
            model.clone(),
        );
        router.attach_session(Arc::clone(&self.session));
        Some(micro_provider::ResolvedProvider {
            client: Arc::new(router),
            api_key: "virtual".into(),
            base_url: None,
        })
    }

    fn subscription_warning(&mut self, api_key: &str, provider: &str) -> Option<String> {
        if !self.anthropic_extra_usage || self.warned_about_extra_usage {
            return None;
        }
        if micro_auth::canonical_provider(provider) != "anthropic"
            || !api_key.starts_with(ANTHROPIC_OAUTH_PREFIX)
        {
            return None;
        }
        self.warned_about_extra_usage = true;
        Some(ANTHROPIC_SUBSCRIPTION_AUTH_WARNING.to_string())
    }

    fn context(&self, state: ConversationState) -> CommandContext<'_> {
        CommandContext {
            catalog: &self.catalog,
            auth: &self.auth,
            sessions: &self.sessions,
            workspace: &self.workspace,
            provider: &self.provider,
            model: Some(&self.model),
            session_id: Some(&self.session_id),
            message_count: state.message_count,
            usage: state.usage,
            collapse_changelog: self.collapse_changelog,
            scoped_models: &self.scoped_models,
            tree_filter: self.tree_filter,
            cache_warming: Some(warming_report(&self.cache_warming)),
        }
    }

    /// Every branch entry on the current path, in path order.
    async fn branch_entries(&self) -> Vec<serde_json::Value> {
        let session = self.session.lock().await;
        let tree = session.tree();
        let mut entries: Vec<(usize, &micro_session::Entry)> = tree
            .entries()
            .iter()
            .filter_map(|entry| {
                tree.position_on_path(&entry.id)
                    .map(|position| (position, entry))
            })
            .collect();
        entries.sort_by_key(|(position, _)| *position);
        entries
            .into_iter()
            .map(|(_, entry)| {
                serde_json::json!({ "id": entry.id, "message": crate::remote::events::message_json(&entry.message) })
            })
            .collect()
    }

    /// Continue the open conversation from an earlier entry.
    async fn branch(&mut self, entry_id: &str) -> Applied {
        let old_leaf_id = self.session.lock().await.tree().head().map(str::to_string);
        if crate::extensions::cancelled(
            self.extensions.as_ref(),
            "session_before_tree",
            serde_json::json!({
                "preparation": {
                    "targetId": entry_id,
                    "oldLeafId": old_leaf_id,

                    "commonAncestorId": entry_id,
                    "entriesToSummarize": [],

                    "userWantsSummary": false,
                },
            }),
        )
        .await
        {
            return Applied::note("An extension stopped the move");
        }

        let mut session = self.session.lock().await;
        if session.tree().head() == Some(entry_id) {
            return Applied::note("Already at this point");
        }
        match session.branch_from(entry_id).await {
            Ok(true) => {}
            Ok(false) => {
                return Applied::error(format!(
                    "There is no entry {entry_id} in this conversation. Run /tree to list them."
                ));
            }
            Err(error) => return Applied::error(format!("Cannot record the move: {error}")),
        }

        crate::extensions::announce(
            self.extensions.as_ref(),
            "session_tree",
            serde_json::json!({
                "newLeafId": session.tree().head(),
                "oldLeafId": old_leaf_id,
            }),
        )
        .await;

        Applied::Conversation {
            draft: None,
            model: None,
            messages: session.branch(),
            note: Some("Navigated to selected point".to_string()),
        }
    }

    /// Reopen another session in place of this one.
    async fn resume(&mut self, session_id: &str) -> Applied {
        if crate::extensions::cancelled(
            self.extensions.as_ref(),
            "session_before_switch",
            serde_json::json!({ "reason": "resume", "targetSessionFile": session_id }),
        )
        .await
        {
            return Applied::note("An extension stopped the switch");
        }

        let loaded = match self.sessions.load(session_id).await {
            Ok(loaded) => loaded,
            Err(error) => {
                return Applied::error(format!("Cannot open session {session_id}: {error}"));
            }
        };

        let messages = loaded.messages;
        let model_id = loaded.session.meta().model_id.clone();
        let previous_session_file = self.swap_session(loaded.session).await;
        crate::extensions::announce(
            self.extensions.as_ref(),
            "session_start",
            serde_json::json!({ "reason": "resume", "previousSessionFile": previous_session_file }),
        )
        .await;

        let (model, note) = self.restore_model(&model_id).await;
        Applied::Conversation {
            messages,
            note: Some(note),
            draft: None,
            model,
        }
    }

    /// Go back to the model a resumed session was held with, when it is not the one running and
    /// it can still be used; otherwise say why the running one stays.
    async fn restore_model(
        &mut self,
        model_id: &str,
    ) -> (Option<Box<micro_agent::ModelSwap>>, String) {
        let running = self.model.qualified_id();
        if model_id.is_empty() || model_id == running {
            return (None, "Resumed session".to_string());
        }
        let found = model_id
            .split_once('/')
            .and_then(|(provider, id)| self.catalog.get(provider, id))
            .cloned();
        let Some(found) = found else {
            return (
                None,
                format!(
                    "Resumed session\n{}",
                    crate::runtime::could_not_restore(model_id, &running)
                ),
            );
        };
        match self.swap_to(&found, false).await {
            Applied::Model { swap, .. } => {
                (Some(swap), format!("Resumed session\nModel: {model_id}"))
            }
            _ => (
                None,
                format!(
                    "Resumed session\n{}",
                    crate::runtime::could_not_restore(model_id, &running)
                ),
            ),
        }
    }

    /// Start over: a fresh session, and a conversation with nothing in it.
    async fn start_new_session(&mut self) -> Applied {
        if crate::extensions::cancelled(
            self.extensions.as_ref(),
            "session_before_switch",
            serde_json::json!({ "reason": "new" }),
        )
        .await
        {
            return Applied::note("An extension stopped the switch");
        }

        let started = self
            .sessions
            .create(&self.workspace, self.model.qualified_id())
            .await;
        match started {
            Ok(session) => {
                let previous_session_file = self.swap_session(session).await;
                crate::extensions::announce(
                    self.extensions.as_ref(),
                    "session_start",
                    serde_json::json!({ "reason": "new", "previousSessionFile": previous_session_file }),
                )
                .await;
                Applied::Conversation {
                    draft: None,
                    model: None,
                    messages: Vec::new(),
                    note: Some("New session started".to_string()),
                }
            }
            Err(error) => Applied::error(format!("Could not start a new session: {error}")),
        }
    }

    /// Bring in a session log written elsewhere and carry on from it.
    async fn import(&mut self, path: &str) -> Applied {
        let source = match std::path::Path::new(path).is_absolute() {
            true => std::path::PathBuf::from(path),
            false => self.workspace.join(path),
        };

        let imported = match self
            .sessions
            .import(&source, &self.workspace, self.model.qualified_id())
            .await
        {
            Ok(imported) => imported,
            Err(error) => return Applied::error(format!("Failed to import session: {error}")),
        };

        let mut note = format!("Session imported from: {}", source.display());
        if imported.skipped_lines > 0 {
            note.push_str(&format!(
                " ({} line(s) could not be read and were left out)",
                imported.skipped_lines
            ));
        }

        let messages = imported.messages;
        let _ = self.swap_session(imported.session).await;

        Applied::Conversation {
            draft: None,
            model: None,
            messages,
            note: Some(note),
        }
    }

    /// Put this session on the paired phone, or bond a phone to this machine.
    async fn remote(&mut self, action: micro_commands::RemoteAction) -> Applied {
        if let micro_commands::RemoteAction::Pair = action {
            return match crate::remote::pair(&self.data_home) {
                Ok(lines) => Applied::note(lines.join("\n")),
                Err(error) => Applied::error(format!("Could not pair a phone: {error}")),
            };
        }

        if !crate::remote::is_paired(&self.data_home) {
            return Applied::warning(
                "No phone is paired with this machine yet. Run /remote pair to bond one.",
            );
        }
        if self.remote_started {
            return Applied::note("This session is already on your phone.");
        }
        let models = self
            .catalog
            .models()
            .iter()
            .map(|model| micro_remote::AvailableModel {
                id: model.qualified_id(),
                name: model.name.clone(),
                provider: model.provider.clone(),
            })
            .collect();

        if let Ok(session) = self.session.try_lock() {
            let title = session.meta().title.clone();
            if !title.is_empty() {
                self.snapshot.lock().await.session_name = title;
            }
        }

        let started = crate::remote::start(
            &self.seam,
            &self.mirror,
            Arc::clone(&self.session),
            Arc::clone(&self.snapshot),
            self.session_id.clone(),
            models,
            &self.data_home,
        )
        .await;

        match started {
            Ok(()) => {
                self.remote_started = true;
                Applied::note("This session is on your phone.")
            }
            Err(error) => {
                Applied::error(format!("Could not put this session on your phone: {error}"))
            }
        }
    }

    /// Publish the conversation as a secret gist and say where it went.
    async fn share(&self) -> Applied {
        let Some(token) = crate::share::token() else {
            return Applied::error(format!(
                "No GitHub token. Set {} to one with the `gist` scope.",
                crate::share::TOKEN_VARIABLES.join(" or ")
            ));
        };

        let loaded = match self.sessions.load(&self.session_id).await {
            Ok(loaded) => loaded,
            Err(micro_session::SessionError::NotFound(_)) => {
                return Applied::error("Nothing said yet.");
            }
            Err(error) => return Applied::error(format!("Cannot read the session: {error}")),
        };
        if loaded.messages.is_empty() {
            return Applied::error("Nothing said yet.");
        }

        let title = match loaded.session.meta().title.is_empty() {
            true => self.session_id.clone(),
            false => loaded.session.meta().title.clone(),
        };

        match crate::share::publish(&title, &loaded.messages, &token).await {
            Ok(url) => Applied::note(format!("Gist: {url}")),
            Err(error) => Applied::error(format!("Failed to create gist: {error}")),
        }
    }

    /// Write a bug report beside the workspace, or open the page an issue is filed on. Nothing is
    /// uploaded: the user attaches the archive themselves.
    async fn report_bug(&mut self, action: micro_commands::BugReportAction) -> Applied {
        let (transcript, description) = match action {
            micro_commands::BugReportAction::OpenIssue => {
                return match micro_auth::oauth::open_browser(micro_commands::ISSUES_URL) {
                    true => Applied::note(format!("Opened {}", micro_commands::ISSUES_URL)),
                    false => Applied::warning(format!(
                        "Could not open a browser. File the issue at {}",
                        micro_commands::ISSUES_URL
                    )),
                };
            }
            micro_commands::BugReportAction::Export {
                transcript,
                description,
            } => (transcript, description),
        };

        let loaded = match self.sessions.load(&self.session_id).await {
            Ok(loaded) => loaded,
            Err(error) => return Applied::error(format!("Cannot read the session: {error}")),
        };
        let log = match transcript {
            true => match self.sessions.raw_log(&self.session_id).await {
                Ok(log) => Some(log),
                Err(error) => {
                    return Applied::error(format!("Cannot read the session log: {error}"));
                }
            },
            false => None,
        };

        let home = std::env::var_os("HOME").map(PathBuf::from);
        let report = crate::bug_report::build(crate::bug_report::ReportInputs {
            description: description.as_deref(),
            session_id: &self.session_id,
            workspace: &self.workspace,
            model: &self.model,
            thinking: self.thinking,
            tool_names: &self.tool_names,
            extensions: self
                .extensions
                .as_deref()
                .map(micro_extensions::Host::loaded),
            messages: &loaded.messages,
            events: loaded.session.events(),
            global_settings: &self.config_home.join(micro_config::FILE_NAME),
            project_settings: &micro_config::ProjectConfig::path(&self.workspace),
            transcript: log,
            home: home.as_deref(),
            now: std::time::SystemTime::now(),
        });

        let path = match report.write_to(&self.workspace) {
            Ok(path) => path,
            Err(error) => {
                return Applied::error(format!("Failed to write the bug report: {error}"));
            }
        };
        let _ = self
            .session
            .lock()
            .await
            .append_custom(
                crate::bug_report::SESSION_ENTRY_TYPE,
                report.session_entry(&path),
            )
            .await;

        let mut note = format!(
            "Bug report written to {}\nReport ID: {}\nAttach it to an issue at {}, or run /bug --open-issue to open that page.",
            path.display(),
            report.id,
            micro_commands::ISSUES_URL
        );
        if report.transcript.is_some() {
            note.push_str(
                "\nThe archive includes the session transcript; review it before sharing.",
            );
        }
        Applied::note(note)
    }

    /// Read the instruction files and skills again, and tell the model what they say now.
    async fn reload(&mut self) -> Applied {
        let user_config =
            micro_config::Config::load_from(self.config_home.join(micro_config::FILE_NAME)).ok();
        if let Some(config) = &user_config {
            let configured = crate::runtime::configured_extension_paths(
                &self.workspace,
                &self.data_home,
                config.extensions.as_deref().unwrap_or_default(),
                self.project_trusted,
            );
            self.resources.scan_packages(&self.workspace, &configured);
        }
        let user_tools = user_config.and_then(|config| config.default_tools);
        let enabled = self.default_tools.reload(
            user_tools,
            &self.workspace,
            self.project_trusted,
            &self.offered_tools,
            &self.available_tools,
        );
        for name in &enabled {
            if !self.tool_names.contains(name) {
                self.tool_names.push(name.clone());
            }
        }

        let context = crate::runtime::load_context(
            &self.workspace,
            self.skills_enabled,
            self.project_trusted,
            &self.resources,
            self.extensions.as_deref(),
            &self.tool_names,
            self.mcp_section.as_deref(),
            "reload",
        )
        .await;

        let mut note = format!(
            "Reloaded {} and {}.",
            counted(context.instruction_files.len(), "context file"),
            counted(context.skills.len(), "skill")
        );
        if !enabled.is_empty() {
            note.push_str(&format!("\nEnabled tools: {}.", enabled.join(", ")));
        }
        for diagnostic in &context.diagnostics {
            note.push('\n');
            note.push_str(diagnostic);
        }

        self.prefix.change(
            context.system_prompt.clone(),
            context.prefix_spans,
            "reload",
        );
        self.skills = context.skills;
        self.prompts = crate::runtime::load_prompts(
            &self.workspace,
            self.project_trusted,
            &self.resources,
            &context.extra_prompt_paths,
        );

        Applied::SystemPrompt {
            prompt: context.system_prompt,
            note: Some(note),
        }
    }

    /// Run a command an extension registered, if this line names one.
    async fn extension_command(&mut self, line: &str) -> Option<CommandOutcome> {
        let (name, arguments) = command_parts(line)?;
        let host = self.extensions.clone()?;
        if !host.commands().iter().any(|command| command.name == name) {
            return None;
        }

        Some(match host.call_command(name, arguments).await {
            Ok(serde_json::Value::Null) => CommandOutcome::info(format!("/{name} ran.")),
            Ok(serde_json::Value::String(said)) => CommandOutcome::info(said),
            Ok(other) => CommandOutcome::info(other.to_string()),
            Err(error) => CommandOutcome::error(error),
        })
    }

    /// Remember what was decided about this project.
    async fn trust(&self, trusted: bool) -> Applied {
        let mut store = match micro_config::TrustStore::load_from(&self.config_home).await {
            Ok(store) => store,
            Err(error) => return Applied::error(format!("Cannot read the trust store: {error}")),
        };
        store.decide(&self.workspace, trusted);
        if let Err(error) = store.save_to(&self.config_home).await {
            return Applied::error(format!("Could not save the decision: {error}"));
        }

        crate::extensions::announce(
            self.extensions.as_ref(),
            "project_trust",
            serde_json::json!({
                "path": self.workspace.display().to_string(),
                "decision": match trusted { true => "yes", false => "no" },
            }),
        )
        .await;

        Applied::note(format!(
            "Saved trust decision: {}. Restart micro for this to take effect.",
            match trusted {
                true => "trusted",
                false => "untrusted",
            }
        ))
    }

    /// Give the session a title of its own, in place of the derived one.
    async fn rename(&mut self, title: &str) -> Applied {
        match self.session.lock().await.rename(title).await {
            Ok(()) => {
                crate::extensions::announce(
                    self.extensions.as_ref(),
                    "session_info_changed",
                    serde_json::json!({ "name": title }),
                )
                .await;
                Applied::note(format!("Session name set: {title}"))
            }
            Err(error) => Applied::error(format!("Could not rename the session: {error}")),
        }
    }

    /// Copy the conversation down to `leaf` into a session of its own, and carry on in the copy
    /// with `draft` in the editor.
    async fn fork(
        &mut self,
        session_id: &str,
        entry_id: &str,
        leaf: Option<&str>,
        draft: Option<String>,
        whole: bool,
    ) -> Applied {
        let position = match draft.is_some() {
            true => "before",
            false => "at",
        };
        if crate::extensions::cancelled(
            self.extensions.as_ref(),
            "session_before_fork",
            serde_json::json!({ "entryId": entry_id, "position": position }),
        )
        .await
        {
            return Applied::note("An extension stopped the fork");
        }

        let forked = match self.sessions.fork(session_id, leaf).await {
            Ok(forked) => forked,
            Err(error) => {
                return Applied::error(format!("Could not branch the conversation: {error}"));
            }
        };

        let messages = forked.branch();

        let previous_session_file = self.swap_session(forked).await;
        crate::extensions::announce(
            self.extensions.as_ref(),
            "session_start",
            serde_json::json!({ "reason": "fork", "previousSessionFile": previous_session_file }),
        )
        .await;

        Applied::Conversation {
            messages,
            note: Some(
                match whole {
                    true => "Cloned to new session",
                    false => "Forked to new session",
                }
                .to_string(),
            ),
            draft,
            model: None,
        }
    }
}

mod host_impl;
use host_impl::{
    command_parts, counted, ANTHROPIC_OAUTH_PREFIX, ANTHROPIC_SUBSCRIPTION_AUTH_WARNING,
};
#[cfg(test)]
mod tests;
