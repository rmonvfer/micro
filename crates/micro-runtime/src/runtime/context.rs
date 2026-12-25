use super::*;

pub(crate) struct LoadedContext {
    pub system_prompt: String,
    /// Where each stretch of the assembled prompt came from, in the order they were joined.
    pub prefix_spans: Vec<micro_types::PrefixSpan>,
    /// The instruction files that contributed, in the order they were read.
    pub instruction_files: Vec<PathBuf>,
    /// Every skill that loaded, for naming them on the first screen and counting them in the
    /// startup line.
    pub skills: Vec<micro_skills::Skill>,

    pub diagnostics: Vec<String>,
}

/// What the first screen names as loaded.
pub(super) fn resources(
    context: &LoadedContext,
    prompts: &[micro_prompts::PromptTemplate],
) -> LoadedResources {
    let mut out = LoadedResources::default();

    out.add(
        "Context",
        context
            .instruction_files
            .iter()
            .map(|path| shorten(&path.display().to_string()))
            .collect(),
        context
            .instruction_files
            .iter()
            .map(|path| shorten(&path.display().to_string()))
            .collect(),
    );
    out.add(
        "Skills",
        context
            .skills
            .iter()
            .map(|skill| skill.name.clone())
            .collect(),
        context
            .skills
            .iter()
            .map(|skill| shorten(&skill.path.display().to_string()))
            .collect(),
    );
    out.add(
        "Prompts",
        prompts
            .iter()
            .map(|prompt| format!("/{}", prompt.name))
            .collect(),
        prompts
            .iter()
            .map(|prompt| shorten(&prompt.path.display().to_string()))
            .collect(),
    );
    out
}

/// A path with the home directory written the way a reader writes it.
pub(super) fn shorten(path: &str) -> String {
    let Some(home) = std::env::var_os("HOME") else {
        return path.to_string();
    };
    let home = home.to_string_lossy();
    match path.strip_prefix(home.as_ref()) {
        Some(rest) => format!("~{rest}"),
        None => path.to_string(),
    }
}

/// What this session may spend, and what it has spent already.
pub(super) async fn spending_limit(
    settings: &micro_config::Settings,
    sessions: &SessionStore,
    catalog: &Catalog,
    session_id: &str,
    model: &micro_models::ModelDef,
) -> Option<micro_agent::Budget> {
    if settings.budget <= 0.0 {
        return None;
    }

    let spent = micro_commands::bill(sessions, catalog, session_id)
        .await
        .map(|billed| billed.total)
        .unwrap_or_default();
    Some(micro_agent::Budget::new(settings.budget, model.cost.clone()).already_spent(spent))
}

/// The stretch of the prompt appended since the last one was measured, attributed to whoever
/// supplied it.
pub(super) fn span(
    prompt: &str,
    from: &mut usize,
    source: micro_types::EventSource,
) -> micro_types::PrefixSpan {
    let text = &prompt[*from..];
    let span = micro_types::PrefixSpan {
        source,
        bytes: text.len() as u64,
        hash: micro_types::content_hash(text.as_bytes()),
    };
    *from = prompt.len();
    span
}

/// A prompt file the project or the user supplies, if there is one.
pub(super) async fn read_prompt_file(
    root: &Path,
    home: &Path,
    name: &str,
    trusted: bool,
) -> Option<String> {
    let mut candidates = Vec::new();
    if trusted {
        candidates.push(root.join(micro_config::PROJECT_DIR).join(name));
    }
    candidates.push(home.join(name));

    for path in candidates {
        if let Ok(text) = tokio::fs::read_to_string(&path).await
            && !text.trim().is_empty()
        {
            return Some(text.trim_end().to_string());
        }
    }
    None
}

pub(crate) async fn load_context(
    root: &Path,
    skills_enabled: bool,
    trusted: bool,
    resources: &Resources,
    mcp_section: Option<&str>,
) -> LoadedContext {
    let instructions = match resources.no_context_files {
        true => Default::default(),
        false => match InstructionLoader::from_env() {
            Ok(loader) => loader.load(root).await.unwrap_or_default(),
            Err(_) => Default::default(),
        },
    };

    let skills = load_skills(root, skills_enabled, trusted, resources).await;
    let home = micro_dirs::config_dir().unwrap_or_default();
    let mut system_prompt = read_prompt_file(root, &home, "SYSTEM.md", trusted)
        .await
        .unwrap_or_else(|| BASE_PROMPT.to_string());

    let mut prefix_spans = Vec::new();
    let mut spanned = 0;
    prefix_spans.push(span(
        &system_prompt,
        &mut spanned,
        micro_types::EventSource::SystemPrompt,
    ));

    if let Some(appended) = read_prompt_file(root, &home, "APPEND_SYSTEM.md", trusted).await {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&appended);
        prefix_spans.push(span(
            &system_prompt,
            &mut spanned,
            micro_types::EventSource::SystemPrompt,
        ));
    }
    if !instructions.text.trim().is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&instructions.text);
        prefix_spans.push(span(
            &system_prompt,
            &mut spanned,
            micro_types::EventSource::ProjectInstructions,
        ));
    }
    if let Some(section) = micro_skills::system_prompt_section(&skills.skills) {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&section);
        prefix_spans.push(span(
            &system_prompt,
            &mut spanned,
            micro_types::EventSource::Skill(String::new()),
        ));
    }
    if let Some(section) = mcp_section {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(section);
        prefix_spans.push(span(
            &system_prompt,
            &mut spanned,
            micro_types::EventSource::Tool(String::new()),
        ));
    }

    LoadedContext {
        system_prompt,
        prefix_spans,
        instruction_files: instructions.sources,
        skills: skills.skills,
        diagnostics: skills
            .diagnostics
            .iter()
            .map(|diagnostic| {
                format!(
                    "skill {} was not loaded: {}",
                    diagnostic.path.display(),
                    diagnostic.message
                )
            })
            .collect(),
    }
}

/// Add `tool_search` when some tools are only found by searching, or may still arrive from servers
/// that connect in the background.
pub(super) fn with_search(
    mut tools: Vec<Arc<dyn micro_tools::Tool>>,
    arrivals: &micro_tools::Arrivals,
) -> Vec<Arc<dyn micro_tools::Tool>> {
    let search = micro_tools::ToolSearch::new(&tools);
    let search = match arrivals.is_empty() {
        true => search,
        false => search.with_arrivals(arrivals.clone()),
    };
    if !search.is_empty() {
        tools.push(Arc::new(search));
    }
    tools
}

/// The MCP servers `mcp.json` describes, the global file and the project's once it is trusted.
pub(super) fn mcp_servers(
    root: &Path,
    trusted: bool,
    store: &Arc<AuthStore>,
    selection: &Selection,
) -> micro_mcp::Servers {
    let loaded = micro_mcp::config::load(root, trusted);
    let servers = micro_mcp::Servers::new(loaded, root)
        .with_providers(Arc::clone(store))
        .with_tool_filter(selection.tools.clone(), selection.exclude_tools.clone());
    let servers = match micro_mcp::ServerLog::in_data_dir() {
        Some(log) => servers.with_log(log),
        None => servers,
    };
    match micro_mcp::oauth::CredentialStore::open() {
        Some(credentials) => servers.with_credentials(credentials),
        None => servers,
    }
}

/// Connect the configured servers side by side. Servers whose tools are declared up front are
/// waited for, and their tools join `tools`; the rest connect in the background, so the first
/// prompt does not wait for them, and hidden ones are not connected at all. Says what went wrong.
pub(super) async fn connect_mcp(
    mcp: &micro_mcp::Servers,
    tools: &mut Vec<Arc<dyn micro_tools::Tool>>,
) -> Vec<String> {
    let mut notices: Vec<String> = mcp.errors().to_vec();
    let enabled: Vec<micro_mcp::ServerEntry> = mcp
        .entries()
        .into_iter()
        .filter(|entry| entry.config.enabled)
        .collect();

    let mut waited = Vec::new();
    for entry in &enabled {
        if !entry.config.is_reachable() {
            continue;
        }
        match entry.config.is_waited_for() {
            true => waited.push(entry.name.clone()),
            false => mcp.connect_in_background(&entry.name),
        }
    }
    let (found, problems) = mcp.connect_each(&waited).await;

    tools.extend(found);

    for problem in problems {
        if let micro_mcp::McpError::AuthRequired { server } = &problem {
            // A sign-in during the session brings these tools in through the search.
            mcp.arrivals().announce(micro_mcp::names::namespace(server));
        }
        notices.push(problem.to_string());
    }
    notices
}

/// The servers whose tools the model is not told about up front: those connecting in the
/// background, and those whose tools are left for the search. Hidden servers are not
/// reachable at all, so they are not among them.
pub(super) fn undeclared_servers(
    mcp: &micro_mcp::Servers,
    tools: &[Arc<dyn micro_tools::Tool>],
) -> Vec<String> {
    mcp.entries()
        .into_iter()
        .filter(|entry| entry.config.enabled)
        .filter(|entry| {
            let prefix = format!("{}__", micro_mcp::names::namespace(&entry.name));
            entry.config.has_undeclared_tools()
                || tools.iter().any(|tool| {
                    tool.exposure().is_searchable() && tool.definition().name.starts_with(&prefix)
                })
        })
        .map(|entry| entry.name)
        .collect()
}

/// An allowlist, when there is one, is the whole of what is offered; a denylist takes away from
/// whatever is left.
pub(super) fn offered(
    tools: Vec<Arc<dyn micro_tools::Tool>>,
    allowed: &[String],
    excluded: &[String],
) -> Vec<Arc<dyn micro_tools::Tool>> {
    tools
        .into_iter()
        .filter(|tool| {
            let name = tool.definition().name;
            let listed = allowed.is_empty() || allowed.contains(&name);
            listed && !excluded.contains(&name)
        })
        .collect()
}

/// Find the file-backed composer commands without opening a session.
pub async fn discover_file_commands(
    root: &Path,
    settings: &micro_config::Settings,
    trusted: bool,
) -> (Vec<micro_skills::Skill>, Vec<micro_prompts::PromptTemplate>) {
    let resources = Resources::default();
    let skills = load_skills(root, settings.skill_commands, trusted, &resources).await;
    let prompts = load_prompts(root, trusted, &resources);
    (skills.skills, prompts)
}

pub(super) async fn load_skills(
    root: &Path,
    skills_enabled: bool,
    trusted: bool,
    resources: &Resources,
) -> micro_skills::Loaded {
    if resources.no_skills {
        return Default::default();
    }
    let home = micro_dirs::config_dir().unwrap_or_default();
    let mut skills = if skills_enabled {
        micro_skills::discover(root, &home, micro_skills::user_agents_dir(), trusted).await
    } else {
        Default::default()
    };
    for path in &resources.skills {
        let found = micro_skills::load_from_path(path, "path").await;
        for skill in found.skills {
            if !skills.skills.iter().any(|kept| kept.name == skill.name) {
                skills.skills.push(skill);
            }
        }
        skills.diagnostics.extend(found.diagnostics);
    }
    skills
        .skills
        .sort_by(|left, right| left.name.cmp(&right.name));
    skills
}

pub(crate) fn load_prompts(
    root: &Path,
    trusted: bool,
    resources: &Resources,
) -> Vec<micro_prompts::PromptTemplate> {
    let mut prompts = Vec::new();
    if !resources.no_prompt_templates {
        prompts =
            micro_prompts::discover(root, &micro_dirs::config_dir().unwrap_or_default(), trusted);
    }
    for path in &resources.prompt_templates {
        for found in micro_prompts::load_from_path(path) {
            if !prompts.iter().any(|kept| kept.name == found.name) {
                prompts.push(found);
            }
        }
    }
    prompts
}

pub(super) async fn forward_events(
    mut watched: tokio::sync::mpsc::UnboundedReceiver<micro_types::AgentEvent>,
    mirror: crate::remote::Mirror,
) {
    let mut translator = crate::remote::events::Translator::new();
    while let Some(event) = watched.recv().await {
        let Some(name) = crate::remote::events::name_of(&event) else {
            continue;
        };
        let payload = translator.payload_of(&event);

        if let Some(sender) = mirror.lock().await.as_ref() {
            let mut named = payload;

            if let Some(object) = named.as_object_mut() {
                object.insert("type".into(), serde_json::Value::String(name.to_string()));
            }
            let _ = sender.send(named);
        }
    }
}
