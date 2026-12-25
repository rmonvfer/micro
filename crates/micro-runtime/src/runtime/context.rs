use super::*;

pub struct LoadedContext {
    pub system_prompt: String,
    /// Where each stretch of the assembled prompt came from, in the order they were joined.
    pub prefix_spans: Vec<micro_types::PrefixSpan>,
    /// The instruction files that contributed, in the order they were read.
    pub instruction_files: Vec<PathBuf>,
    /// Every skill that loaded, for naming them on the first screen and counting them in the
    /// startup line.
    pub skills: Vec<micro_skills::Skill>,

    pub diagnostics: Vec<String>,
    /// Prompt template paths an extension added by answering `resources_discover`.
    pub extra_prompt_paths: Vec<PathBuf>,

    pub custom_prompt: Option<String>,

    pub appended_prompt: Option<String>,
    /// Every instruction file's own content, apart from the merged text they were folded into as
    /// `instructions.text`.
    pub context_files: Vec<(PathBuf, String)>,
}

/// What the first screen names as loaded.
pub(super) fn resources(
    context: &LoadedContext,
    prompts: &[micro_prompts::PromptTemplate],
    extensions: Option<&micro_extensions::Host>,
    roots: &[(PathBuf, String)],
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
    if let Some(host) = extensions {
        let loaded = &host.loaded().extensions;
        out.add(
            "Extensions",
            loaded
                .iter()
                .map(|extension| extension_name(&extension.path, roots))
                .collect(),
            loaded
                .iter()
                .map(|extension| shorten(&extension.path))
                .collect(),
        );
    }
    out
}

/// An extension as a reader names it: the file it lives in, without the path or the suffix.
pub fn extension_name(path: &str, roots: &[(PathBuf, String)]) -> String {
    let file = Path::new(path);
    if let Some((_, named)) = roots.iter().find(|(root, _)| file.starts_with(root)) {
        return named.clone();
    }
    file.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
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

#[allow(clippy::too_many_arguments)]
pub async fn load_context(
    root: &Path,
    skills_enabled: bool,
    trusted: bool,
    resources: &Resources,
    extensions: Option<&micro_extensions::Host>,
    active_tools: &[String],
    mcp_section: Option<&str>,
    reason: &str,
) -> LoadedContext {
    let instructions = match resources.no_context_files {
        true => Default::default(),
        false => match InstructionLoader::from_env() {
            Ok(loader) => loader.load(root).await.unwrap_or_default(),
            Err(_) => Default::default(),
        },
    };

    let discovered = match extensions {
        Some(host) => host
            .ask_event(
                "resources_discover",
                serde_json::json!({ "cwd": root.display().to_string(), "reason": reason }),
            )
            .await
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let extra_paths = |field: &str| -> Vec<PathBuf> {
        discovered
            .iter()
            .filter_map(|answer| answer.get(field))
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect()
    };
    let extra_skill_paths = extra_paths("skillPaths");
    let extra_prompt_paths = extra_paths("promptPaths");

    let skills = load_skills(root, skills_enabled, trusted, resources, &extra_skill_paths).await;
    let home = micro_dirs::config_dir().unwrap_or_default();
    let replaces_base = read_prompt_file(root, &home, "SYSTEM.md", trusted).await;
    let mut system_prompt = match &replaces_base {
        Some(replacement) => replacement.clone(),
        None => BASE_PROMPT.to_string(),
    };

    let mut prefix_spans = Vec::new();
    let mut spanned = 0;
    prefix_spans.push(span(
        &system_prompt,
        &mut spanned,
        micro_types::EventSource::SystemPrompt,
    ));

    if replaces_base.is_none()
        && let Some(host) = extensions
        && let Some(section) = micro_extensions::prompt_section(&host.tools(), active_tools)
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&section);

        prefix_spans.push(span(
            &system_prompt,
            &mut spanned,
            micro_types::EventSource::Extension(String::new()),
        ));
    }
    let appended_prompt = read_prompt_file(root, &home, "APPEND_SYSTEM.md", trusted).await;
    if let Some(appended) = &appended_prompt {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(appended);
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

    let mut context_files = Vec::new();
    for path in &instructions.sources {
        if let Ok(content) = tokio::fs::read_to_string(path).await {
            context_files.push((path.clone(), content));
        }
    }

    LoadedContext {
        system_prompt,
        prefix_spans,
        instruction_files: instructions.sources,
        skills: skills.skills,
        custom_prompt: replaces_base,
        appended_prompt,
        context_files,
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
        extra_prompt_paths,
    }
}

/// Past `threshold` directly exposed tools beyond those `kept` in view, the rest are left for
/// `tool_search` to find; tools exposed any other way keep their exposure. The search also reaches
/// tools still arriving from servers that connect in the background.
pub(super) fn searchable_beyond(
    tools: Vec<Arc<dyn micro_tools::Tool>>,
    kept: &[String],
    threshold: usize,
    arrivals: &micro_tools::Arrivals,
) -> Vec<Arc<dyn micro_tools::Tool>> {
    let deferrable = |tool: &Arc<dyn micro_tools::Tool>| {
        tool.exposure() == micro_types::ToolExposure::Direct
            && !kept.contains(&tool.definition().name)
    };
    let extra = tools.iter().filter(|tool| deferrable(tool)).count();

    let mut tools: Vec<Arc<dyn micro_tools::Tool>> = match threshold == 0 || extra <= threshold {
        true => tools,
        false => tools
            .into_iter()
            .map(|tool| match !deferrable(&tool) {
                true => tool,
                false => Arc::new(micro_tools::Exposed::new(
                    tool,
                    micro_types::ToolExposure::Deferred,
                )) as Arc<dyn micro_tools::Tool>,
            })
            .collect(),
    };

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

/// The MCP servers `mcp.json` describes, the global file and the project's once it is trusted,
/// and those the extensions registered while they loaded.
pub(super) fn mcp_servers(
    root: &Path,
    trusted: bool,
    store: &Arc<AuthStore>,
    selection: &Selection,
    extensions: Option<&micro_extensions::Host>,
) -> micro_mcp::Servers {
    let mut loaded = micro_mcp::config::load(root, trusted);
    for (extension, server) in extensions
        .map(micro_extensions::Host::mcp_servers)
        .unwrap_or_default()
    {
        match micro_mcp::config::registered(
            &server.name,
            &server.config,
            Path::new(&extension),
            root,
        ) {
            Ok(entry) => loaded.add_registered(entry),
            Err(error) => loaded.errors.push(error),
        }
    }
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
/// prompt does not wait for them, and hidden ones are not connected at all. Says which tools must
/// stay declared whatever the threshold, and what went wrong.
pub(super) async fn connect_mcp(
    mcp: &micro_mcp::Servers,
    tools: &mut Vec<Arc<dyn micro_tools::Tool>>,
) -> (Vec<String>, Vec<String>) {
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

    let kept = found
        .iter()
        .filter(|tool| tool.exposure() == micro_types::ToolExposure::Direct)
        .map(|tool| tool.definition().name)
        .collect();
    tools.extend(found);

    for problem in problems {
        if let micro_mcp::McpError::AuthRequired { server } = &problem {
            // A sign-in during the session brings these tools in through the search.
            mcp.arrivals().announce(micro_mcp::names::namespace(server));
        }
        notices.push(problem.to_string());
    }
    (kept, notices)
}

/// The servers whose tools the model is not told about up front: those connecting in the
/// background, and those whose tools the threshold left for the search. Hidden servers are not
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

pub fn configured_extension_paths(
    root: &Path,
    home: &Path,
    configured: &[String],
    trusted: bool,
) -> Vec<String> {
    let project = micro_config::ProjectConfig::load(root, trusted).unwrap_or_default();
    configured
        .iter()
        .map(|source| (source, false))
        .chain(project.extensions.iter().map(|source| (source, true)))
        .map(
            |(source, local)| match micro_extensions::Source::parse(source) {
                Ok(parsed) => parsed.install_path(home, root, local).display().to_string(),
                Err(_) => source.clone(),
            },
        )
        .collect()
}

/// Find the file-backed composer commands without running extensions or opening a session.
pub async fn discover_file_commands(
    root: &Path,
    settings: &micro_config::Settings,
    trusted: bool,
) -> (Vec<micro_skills::Skill>, Vec<micro_prompts::PromptTemplate>) {
    let home = micro_dirs::data_dir().unwrap_or_default();
    let configured = configured_extension_paths(root, &home, &settings.extensions, trusted);
    let mut resources = Resources::default();
    resources.scan_packages(root, &configured);
    let skills = load_skills(root, settings.skill_commands, trusted, &resources, &[]).await;
    let prompts = load_prompts(root, trusted, &resources, &[]);
    (skills.skills, prompts)
}

pub(super) async fn load_skills(
    root: &Path,
    skills_enabled: bool,
    trusted: bool,
    resources: &Resources,
    extra: &[PathBuf],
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
    for path in resources
        .skills
        .iter()
        .chain(extra)
        .chain(&resources.package_skill_paths)
    {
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
    extra: &[PathBuf],
) -> Vec<micro_prompts::PromptTemplate> {
    let mut prompts = Vec::new();
    if !resources.no_prompt_templates {
        prompts =
            micro_prompts::discover(root, &micro_dirs::config_dir().unwrap_or_default(), trusted);
    }
    let package_paths = resources
        .package_prompt_paths
        .iter()
        .filter(|_| !resources.no_prompt_templates);
    for path in resources
        .prompt_templates
        .iter()
        .chain(extra)
        .chain(package_paths)
    {
        for found in micro_prompts::load_from_path(path) {
            if !prompts.iter().any(|kept| kept.name == found.name) {
                prompts.push(found);
            }
        }
    }
    prompts
}

/// Where the extensions of a run are, in the order they load.
pub fn extension_paths(
    root: &Path,
    home: &Path,
    configured: &[String],
    named: &[String],
    trusted: bool,
    mode: &str,
    roots: &mut Vec<(PathBuf, String)>,
) -> Vec<PathBuf> {
    roots.extend(configured.iter().filter_map(|source| {
        let directory = PathBuf::from(source);
        let named = micro_extensions::package_name(&directory)?;
        Some((directory, named))
    }));
    let mut paths = micro_extensions::discover_for(root, home, configured, trusted, mode);

    paths.extend(
        micro_extensions::configured_entries_for(root, named, mode)
            .into_iter()
            .map(|path| path.canonicalize().unwrap_or(path)),
    );
    let mut seen = std::collections::HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    paths
}

/// Start a host for these extensions and settle what each may do.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn start_extension_host(
    home: &Path,
    paths: &[PathBuf],
    workspace: &Path,
    has_ui: bool,
    trusted: bool,
    mode: &str,
    settings: &micro_config::Settings,
    roots: &[(PathBuf, String)],
) -> Option<(
    micro_extensions::Host,
    micro_extensions::Grants,
    Vec<String>,
)> {
    match micro_extensions::Host::start(home, paths, workspace, has_ui, trusted, mode).await {
        Ok(mut host) => {
            if settings.quiet_startup.lists_resources() {
                for failure in &host.loaded().errors {
                    eprintln!("note: {} was not loaded: {}", failure.path, failure.error);
                }
            }

            let resolved =
                crate::capabilities::resolve(host.loaded(), roots, trusted, has_ui).await;
            let mut notices = resolved.notices;
            notices.extend(host.retain_granted(&resolved.grants));
            Some((host, resolved.grants, notices))
        }
        Err(error) => {
            if settings.quiet_startup.lists_resources() {
                eprintln!("note: extensions were not loaded: {error}");
            }
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn load_extensions(
    root: &Path,
    settings: &micro_config::Settings,
    trusted: bool,
    has_ui: bool,
    mode: &str,
    resources: &Resources,
    configured: &[String],
    roots: &mut Vec<(PathBuf, String)>,
    pool: Option<&Arc<crate::host_pool::HostPool>>,
) -> (
    Option<Arc<micro_extensions::Host>>,
    micro_extensions::Grants,
    Vec<String>,
) {
    if resources.no_extensions {
        return (None, micro_extensions::Grants::default(), Vec::new());
    }
    let named = &resources.extensions;

    let home = micro_dirs::data_dir().unwrap_or_default();

    let paths = extension_paths(root, &home, configured, named, trusted, mode, roots);
    if let Some(pool) = pool {
        // What every project shares, found without anything the project adds.
        let untrusted = configured_extension_paths(root, &home, &settings.extensions, false);
        let global = extension_paths(root, &home, &untrusted, named, false, mode, &mut Vec::new());
        return match pool
            .attach(root, paths, global, trusted, has_ui, settings, roots)
            .await
        {
            Some(attachment) => (
                Some(attachment.host),
                (*attachment.grants).clone(),
                attachment.notices,
            ),
            None => (None, micro_extensions::Grants::default(), Vec::new()),
        };
    }
    if paths.is_empty() {
        return (None, micro_extensions::Grants::default(), Vec::new());
    }

    match start_extension_host(&home, &paths, root, has_ui, trusted, mode, settings, roots).await {
        Some((host, grants, notices)) => (Some(Arc::new(host)), grants, notices),
        None => (None, micro_extensions::Grants::default(), Vec::new()),
    }
}

pub(super) async fn forward_events(
    mut watched: tokio::sync::mpsc::UnboundedReceiver<micro_types::AgentEvent>,
    host: Option<Arc<micro_extensions::Host>>,
    mirror: crate::remote::Mirror,
    session_id: String,
    project_root: String,
) {
    let mut translator = micro_extensions::Translator::new();
    while let Some(event) = watched.recv().await {
        let Some(name) = micro_extensions::name_of(&event) else {
            continue;
        };
        let payload = translator.payload_of(&event);

        // Plugins that watch every thread hear this one too.
        if crate::harness::thread_events_wanted() {
            crate::harness::publish_thread_event(crate::harness::ThreadEvent {
                session_id: session_id.clone(),
                project_root: project_root.clone(),
                event: serde_json::json!({ "event": name, "payload": payload }),
            });
        }

        if let Some(sender) = mirror.lock().await.as_ref() {
            let mut named = payload.clone();

            if let Some(object) = named.as_object_mut() {
                object.insert("type".into(), serde_json::Value::String(name.to_string()));
            }
            let _ = sender.send(named);
        }

        if let Some(host) = host.as_ref()
            && host.notify(name, payload).await.is_err()
        {
            return;
        }
    }
}

/// How long starting up waits on a llama.cpp router that is slow to answer.
pub(super) const LLAMA_CPP_LISTING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// List the models of the llama.cpp router micro is pointed at, when it is pointed at one, and
/// remember the context windows its loaded models run with.
pub async fn merge_llama_cpp(catalog: &mut Catalog, store: &AuthStore) {
    use micro_provider::llama_cpp;

    let config_home = micro_dirs::config_dir().unwrap_or_default();
    let data_home = micro_dirs::data_dir().unwrap_or_default();
    let Some(url) = llama_cpp::configured_url(&config_home) else {
        return;
    };
    let Ok(client) = llama_cpp::LlamaClient::new(&url, llama_cpp::api_key(store)) else {
        return;
    };
    let listed = async {
        let running = client.list(false).await?;
        let _ = llama_cpp::remember_context_windows(&data_home, &running);
        client
            .catalog_models(&llama_cpp::remembered_context_windows(&data_home))
            .await
    };
    match tokio::time::timeout(LLAMA_CPP_LISTING_TIMEOUT, listed).await {
        Ok(Ok(models)) => {
            catalog.remove_provider(llama_cpp::PROVIDER);
            catalog.merge_listing(models);
        }
        Ok(Err(error)) => eprintln!("note: the llama.cpp router at {url} was not listed: {error}"),
        Err(_) => eprintln!("note: the llama.cpp router at {url} did not answer in time"),
    }
}

/// Hand every parsed provider event to the extensions that listen for it, in the order they
/// arrive.
pub(super) fn forward_provider_events(host: Arc<micro_extensions::Host>) {
    let (watcher, mut watched) = tokio::sync::mpsc::unbounded_channel();
    micro_provider::watch_provider_events(Some(watcher));
    tokio::spawn(async move {
        while let Some(event) = watched.recv().await {
            let payload = serde_json::json!({
                "type": "provider_stream_event",
                "provider": event.provider,
                "api": event.api,
                "model": event.model,
                "data": event.data,
            });
            if host.notify("provider_stream_event", payload).await.is_err() {
                micro_provider::watch_provider_events(None);
                return;
            }
        }
    });
}

/// Merge every provider the extensions declared into the catalog, and collect the credentials they
/// brought with them.
pub(super) fn apply_declared_providers(
    catalog: &mut Catalog,
    extensions: Option<&micro_extensions::Host>,
    settings: &micro_config::Settings,
) -> std::collections::BTreeMap<String, String> {
    let mut keys = std::collections::BTreeMap::new();
    let Some(host) = extensions else {
        return keys;
    };

    for registered in host.providers() {
        let declared = match micro_extensions::declare(&registered.name, &registered.config) {
            Ok(declared) => declared,
            Err(error) => {
                if settings.quiet_startup.lists_resources() {
                    eprintln!("note: {error}");
                }
                continue;
            }
        };

        if let Err(error) = catalog.apply_overrides(&declared.catalog.to_string()) {
            if settings.quiet_startup.lists_resources() {
                eprintln!("note: {} was not applied: {error}", declared.name);
            }
            continue;
        }
        if let Some(key) = declared.api_key {
            keys.insert(declared.name, key);
        }
    }
    keys
}
