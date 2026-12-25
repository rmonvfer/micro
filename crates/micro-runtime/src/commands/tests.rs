use super::*;
use micro_types::Message;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

/// A host rooted in this process's own scratch directory, so no test reads or writes a real
/// credential file or session log.
async fn host(label: &str) -> (CliCommands, PathBuf) {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "micro-cli-commands-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    let catalog = Catalog::bundled();
    let model = catalog
        .resolve("anthropic/claude-opus-5")
        .model()
        .expect("the bundled catalog carries this model")
        .clone();

    let sessions = SessionStore::new(root.join("sessions"));
    let session = sessions
        .create(&workspace, "anthropic/claude-opus-5")
        .await
        .unwrap();
    let session_id = session.id().to_string();

    let sandbox = micro_tools::Guard::for_workspace(&workspace);

    let auth = Arc::new(AuthStore::open_at(root.join("auth.json")).unwrap());
    let host = CliCommands::new(HostParts {
        models: micro_provider::ModelRuntime::new(catalog.clone(), Arc::clone(&auth)),
        catalog,
        auth,
        sessions,
        workspace,
        provider: "anthropic".to_string(),
        model,
        session: Arc::new(Mutex::new(session)),
        session_id,

        prefix: Default::default(),

        config_home: root.join("home"),
        data_home: root.join("home"),
        skills_enabled: true,
        scoped_models: Vec::new(),
        resources: Default::default(),
        tree_filter: Default::default(),
        cache_warming: Default::default(),
        collapse_changelog: false,
        thinking: micro_types::ThinkingLevel::Off,
        extensions: None,
        anthropic_extra_usage: true,
        prompts: Vec::new(),
        skills: Vec::new(),
        tool_names: Vec::new(),
        mcp: micro_mcp::Servers::new(Default::default(), &root),
        mcp_section: None,
        available_tools: Vec::new(),
        default_tools: crate::default_tools::DefaultTools::new(
            Vec::new(),
            None,
            &root,
            false,
            false,
        ),
        offered_tools: Default::default(),
        sandbox,

        project_trusted: false,
        sandbox_overridden: false,

        seam: crate::remote::Seam::build().0,
        mirror: Default::default(),
        snapshot: Default::default(),
    });
    (host, root)
}

fn state(message_count: usize) -> ConversationState {
    ConversationState {
        message_count,
        usage: micro_types::Usage::default(),
    }
}

fn note(applied: &Applied) -> &str {
    match applied {
        Applied::Note { text, .. } => text,
        other => panic!("expected a note, got {other:?}"),
    }
}

#[tokio::test]
async fn ordinary_text_is_left_for_the_model() {
    let (mut host, _root) = host("prompt").await;
    assert!(host.dispatch("explain this file", state(0)).await.is_none());
    assert!(host.dispatch("/usr/bin/env", state(0)).await.is_none());
}

#[tokio::test]
async fn help_answers_without_reaching_the_model() {
    let (mut host, _root) = host("help").await;
    let outcome = host.dispatch("/help", state(0)).await.expect("a command");

    let text = outcome.text().expect("help is a message");
    assert!(text.contains("/model"), "{text}");
    assert!(text.contains("/quit"), "{text}");
}

#[tokio::test]
async fn an_unknown_command_suggests_the_nearest_one() {
    let (mut host, _root) = host("unknown").await;
    let outcome = host.dispatch("/modl", state(0)).await.expect("a command");

    assert!(outcome.is_error());
    assert!(outcome.text().unwrap().contains("did you mean /model"));
}

#[tokio::test]
async fn a_skill_command_sends_its_instructions_and_request() {
    let (mut host, root) = host("skill-command").await;
    let path = root.join("review.md");
    std::fs::write(
        &path,
        "---\nname: review-changes\ndescription: Review changes.\n---\nReview the current changes.",
    )
    .expect("skill");
    host.skills.push(micro_skills::Skill {
        name: "review-changes".to_string(),
        description: "Review changes.".to_string(),
        path,
        base_dir: root,
        source: "test".to_string(),
        model_invocable: false,
    });

    let outcome = host
        .dispatch("/review-changes crates/micro-tui", state(0))
        .await
        .expect("a command");

    let CommandOutcome::Send { prompt } = outcome else {
        panic!("expected skill instructions to be sent");
    };
    assert_eq!(prompt, "Review the current changes.\n\ncrates/micro-tui");
}

/// The list offers what can actually answer, and marks what is running.
#[tokio::test]
async fn the_model_picker_offers_what_is_signed_in_and_marks_the_model_in_use() {
    let (mut host, _root) = host("model-picker").await;
    host.auth.store_api_key("anthropic", "sk-ant-test").unwrap();

    let outcome = host.dispatch("/model", state(0)).await.expect("a command");

    let CommandOutcome::Choose(picker) = outcome else {
        panic!("expected a picker");
    };
    let current: Vec<&str> = picker
        .items
        .iter()
        .filter(|item| item.current)
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(current, vec!["claude-opus-5"]);

    for item in &picker.items {
        let provider = item.detail.trim_matches(['[', ']']);
        assert!(
            host.auth.status_of(provider).is_authenticated(),
            "{} is offered without a credential",
            item.label
        );
    }
    assert!(
        picker.hint.is_some(),
        "the list should say what it leaves out"
    );
}

/// Choosing a model changes this session; saving it as the default is what the next run starts
/// on.
#[tokio::test]
async fn switching_model_is_saved_for_next_time_only_when_asked() {
    let (mut host, root) = host("remember-model").await;
    host.auth.store_api_key("anthropic", "sk-ant-test").unwrap();
    let settings = root.join("home").join(micro_config::FILE_NAME);

    let outcome = host
        .dispatch("/model anthropic/claude-opus-5", state(0))
        .await
        .expect("a command");
    let applied = host.apply(outcome).await;
    assert!(!applied.is_error(), "{applied:?}");
    let unsaved = micro_config::Config::load_from(&settings).expect("readable settings");
    assert_eq!(unsaved.model, None, "a switch is for this session");
    assert_eq!(
        host.session.lock().await.meta().model_id,
        "anthropic/claude-opus-5"
    );

    let outcome = host
        .dispatch("/model --default anthropic/claude-sonnet-5", state(0))
        .await
        .expect("a command");
    let applied = host.apply(outcome).await;
    assert!(!applied.is_error(), "{applied:?}");

    let saved = micro_config::Config::load_from(&settings).expect("the settings were written");
    assert_eq!(saved.model.as_deref(), Some("anthropic/claude-sonnet-5"));
    assert_eq!(saved.provider.as_deref(), Some("anthropic"));
    assert_eq!(
        host.session.lock().await.meta().model_id,
        "anthropic/claude-sonnet-5"
    );
}

/// Without a credential the swap cannot be built, and the report says which provider to sign in
/// to.
#[tokio::test]
async fn switching_model_without_a_credential_says_how_to_sign_in() {
    let (mut host, _root) = host("set-model").await;
    let outcome = host
        .dispatch("/model anthropic/claude-opus-5", state(0))
        .await
        .expect("a command");

    let applied = host.apply(outcome).await;
    assert!(applied.is_error(), "{applied:?}");
    assert!(note(&applied).contains("anthropic"), "{}", note(&applied));
    assert!(!note(&applied).contains("Restart"), "{}", note(&applied));
}

#[tokio::test]
async fn switching_model_with_a_credential_hands_back_a_swap() {
    let (mut host, _root) = host("set-model-ok").await;
    host.auth
        .set("anthropic", micro_auth::Credential::api_key("sk-test"))
        .expect("stored");

    let outcome = host
        .dispatch("/model anthropic/claude-opus-5", state(0))
        .await
        .expect("a command");

    match host.apply(outcome).await {
        Applied::Model { swap, note } => {
            assert_eq!(swap.model.id, "claude-opus-5");
            assert_eq!(swap.provider.name(), "anthropic");
            assert!(swap.context_window > 0);
            assert!(note.unwrap_or_default().contains("claude-opus-5"));
        }
        other => panic!("expected a model swap, got {other:?}"),
    }
}

#[tokio::test]
async fn switching_provider_runs_one_of_its_models() {
    let (mut host, _root) = host("set-provider").await;
    host.auth
        .set("openrouter", micro_auth::Credential::api_key("sk-test"))
        .expect("stored");

    let outcome = host
        .dispatch("/provider openrouter", state(0))
        .await
        .expect("a command");

    match host.apply(outcome).await {
        Applied::Model { swap, .. } => assert_eq!(swap.provider.name(), "openrouter"),
        other => panic!("expected a model swap, got {other:?}"),
    }
}

#[tokio::test]
async fn a_thinking_level_is_saved_only_when_asked() {
    let (mut host, root) = host("remember-thinking").await;
    let settings = root.join("home").join(micro_config::FILE_NAME);

    host.thinking_changed(micro_types::ThinkingLevel::Low, false)
        .await;
    let unsaved = micro_config::Config::load_from(&settings).expect("readable settings");
    assert_eq!(unsaved.thinking, None, "cycling is for this session");

    host.thinking_changed(micro_types::ThinkingLevel::High, true)
        .await;
    let saved = micro_config::Config::load_from(&settings).expect("the settings were written");
    assert_eq!(saved.thinking, Some(micro_config::Thinking::High));
}

/// Starting over leaves the old conversation on disk under its own id and opens a session with
/// nothing in it.
#[tokio::test]
async fn clearing_opens_a_new_session() {
    let (mut host, _root) = host("clear").await;
    let first = host.session_id.clone();
    host.session
        .lock()
        .await
        .append(&Message::user("before"))
        .await
        .unwrap();

    match host.apply(CommandOutcome::Clear).await {
        Applied::Conversation { messages, note, .. } => {
            assert!(messages.is_empty());
            assert_eq!(note.as_deref(), Some("New session started"));
        }
        other => panic!("expected a conversation, got {other:?}"),
    }

    assert_ne!(host.session_id, first, "a different session is open");
    assert_eq!(host.session.lock().await.id(), host.session_id);

    let kept = host.sessions.load(&first).await.unwrap();
    assert_eq!(kept.messages.len(), 1);
}

/// Resuming swaps the open session, so the conversation the model sees and the log being
/// written are the same one.
#[tokio::test]
async fn resuming_opens_the_chosen_session() {
    let (mut host, _root) = host("resume").await;
    let mut other = host
        .sessions
        .create(&host.workspace, "anthropic/claude-opus-5")
        .await
        .unwrap();
    other.append(&Message::user("said earlier")).await.unwrap();
    let other_id = other.id().to_string();
    drop(other);

    match host
        .apply(CommandOutcome::Resume {
            session_id: other_id.clone(),
        })
        .await
    {
        Applied::Conversation { messages, note, .. } => {
            assert_eq!(messages.len(), 1);
            assert_eq!(note.as_deref(), Some("Resumed session"));
        }
        other => panic!("expected a conversation, got {other:?}"),
    }

    assert_eq!(host.session_id, other_id);
    assert_eq!(host.session.lock().await.id(), other_id);
}

#[tokio::test]
async fn resuming_something_that_is_not_there_says_so() {
    let (mut host, _root) = host("resume-missing").await;
    let applied = host
        .apply(CommandOutcome::Resume {
            session_id: "20240101-000000-abcd".into(),
        })
        .await;
    assert!(applied.is_error(), "{applied:?}");
}

#[tokio::test]
async fn branching_continues_from_an_earlier_entry() {
    let (mut host, _root) = host("branch").await;
    {
        let mut session = host.session.lock().await;
        session.append(&Message::user("question")).await.unwrap();
        session.append(&Message::user("answer one")).await.unwrap();
    }

    match host
        .apply(CommandOutcome::Branch {
            entry_id: "1".into(),
        })
        .await
    {
        Applied::Conversation { messages, note, .. } => {
            assert_eq!(messages.len(), 1, "back to just the question");
            assert_eq!(note.as_deref(), Some("Navigated to selected point"));
        }
        other => panic!("expected a conversation, got {other:?}"),
    }

    host.session
        .lock()
        .await
        .append(&Message::user("answer two"))
        .await
        .unwrap();
    let session = host.session.lock().await;
    assert_eq!(session.branch().len(), 2);
    assert_eq!(session.tree().entries().len(), 3);
}

#[tokio::test]
async fn branching_from_an_entry_that_is_not_there_says_so() {
    let (mut host, _root) = host("branch-missing").await;
    let applied = host
        .apply(CommandOutcome::Branch {
            entry_id: "17".into(),
        })
        .await;
    assert!(applied.is_error(), "{applied:?}");
}

#[tokio::test]
async fn naming_the_session_sticks() {
    let (mut host, _root) = host("name").await;
    host.session
        .lock()
        .await
        .append(&Message::user("a question that would become the title"))
        .await
        .unwrap();

    let outcome = host
        .dispatch("/name the good one", state(1))
        .await
        .expect("a command");
    let applied = host.apply(outcome).await;
    assert_eq!(note(&applied), "Session name set: the good one");

    let meta = host.sessions.meta(&host.session_id).await.unwrap();
    assert_eq!(meta.title, "the good one");

    let outcome = host.dispatch("/name", state(1)).await.expect("a command");
    assert_eq!(outcome.text(), Some("Session name: the good one"));
}

#[tokio::test]
async fn forking_carries_on_in_a_copy_and_leaves_the_original() {
    let (mut host, _root) = host("fork").await;
    let original = host.session_id.clone();
    {
        let mut session = host.session.lock().await;
        session.append(&Message::user("first")).await.unwrap();
        session.append(&Message::user("second")).await.unwrap();
    }

    let outcome = host.dispatch("/fork 2", state(2)).await.expect("a command");
    match host.apply(outcome).await {
        Applied::Conversation {
            messages, draft, ..
        } => {
            assert_eq!(messages.len(), 1);
            assert_eq!(
                draft.as_deref(),
                Some("second"),
                "the prompt goes back in the editor"
            );
        }
        other => panic!("expected a conversation, got {other:?}"),
    }

    assert_ne!(host.session_id, original);
    assert_eq!(host.sessions.list().await.unwrap().len(), 2);
    assert_eq!(
        host.sessions.load(&original).await.unwrap().messages.len(),
        2,
        "the session it came from is untouched"
    );
}

#[tokio::test]
async fn a_bare_fork_offers_the_recorded_prompts() {
    let (mut host, _root) = host("fork-points").await;
    {
        let mut session = host.session.lock().await;
        session.append(&Message::user("first")).await.unwrap();
        session.append(&Message::user("second")).await.unwrap();
    }

    let outcome = host.dispatch("/fork", state(10)).await.expect("a command");
    let CommandOutcome::ChooseForkPoint { points } = outcome else {
        panic!("expected the prompts to choose from, got {outcome:?}");
    };
    assert_eq!(points.len(), 2);
}

/// message.
#[tokio::test]
async fn cloning_copies_the_conversation_as_it_stands() {
    let (mut host, _root) = host("clone").await;
    let original = host.session_id.clone();
    {
        let mut session = host.session.lock().await;
        session.append(&Message::user("first")).await.unwrap();
        session.append(&Message::user("second")).await.unwrap();
    }

    let outcome = host.dispatch("/clone", state(2)).await.expect("a command");
    match host.apply(outcome).await {
        Applied::Conversation { messages, .. } => assert_eq!(messages.len(), 2),
        other => panic!("expected a conversation, got {other:?}"),
    }
    assert_ne!(host.session_id, original);
}

/// Importing copies a log written elsewhere into a session of micro's own, and carries on in
/// it.
#[tokio::test]
async fn importing_carries_on_from_the_imported_log() {
    let (mut host, root) = host("import").await;
    let original = host.session_id.clone();

    let source = root.join("elsewhere.jsonl");
    let written = format!(
        "{}\n{}\n",
        serde_json::to_string(&micro_session::Entry::new(
            "1",
            None,
            Message::user("said elsewhere")
        ))
        .unwrap(),
        "{ not a line }"
    );
    std::fs::write(&source, written).unwrap();

    let outcome = host
        .dispatch(&format!("/import {}", source.display()), state(0))
        .await
        .expect("a command");
    match host.apply(outcome).await {
        Applied::Conversation { messages, note, .. } => {
            assert_eq!(messages.len(), 1);
            let note = note.expect("a note");
            assert!(note.contains("1 line(s) could not be read"), "{note}");
        }
        other => panic!("expected a conversation, got {other:?}"),
    }

    assert_ne!(host.session_id, original);
    assert_eq!(host.session.lock().await.id(), host.session_id);
}

#[tokio::test]
async fn importing_something_unreadable_says_so() {
    let (mut host, _root) = host("import-missing").await;
    let applied = host
        .apply(CommandOutcome::Import {
            path: "not-here.jsonl".into(),
        })
        .await;
    assert!(applied.is_error(), "{applied:?}");
}

/// Reloading re-reads what the model was told and leaves the conversation alone.
#[tokio::test]
async fn reloading_replaces_the_standing_instructions() {
    let (mut host, _root) = host("reload").await;
    match host.apply(CommandOutcome::Reload).await {
        Applied::SystemPrompt { prompt, note } => {
            assert!(!prompt.trim().is_empty());
            let note = note.expect("a note");
            assert!(note.starts_with("Reloaded "), "{note}");
        }
        other => panic!("expected a system prompt, got {other:?}"),
    }
}

#[tokio::test]
async fn reload_keeps_run_only_project_trust() {
    let (mut host, root) = host("reload-run-trust").await;
    host.project_trusted = true;
    let prompt_dir = root.join("workspace/.micro");
    std::fs::create_dir_all(&prompt_dir).unwrap();
    std::fs::write(prompt_dir.join("SYSTEM.md"), "Run-only trusted prompt.").unwrap();

    match host.apply(CommandOutcome::Reload).await {
        Applied::SystemPrompt { prompt, .. } => {
            assert!(prompt.starts_with("Run-only trusted prompt."), "{prompt}");
        }
        other => panic!("expected a system prompt, got {other:?}"),
    }
    let trust = micro_config::TrustStore::load_from(root.join("home"))
        .await
        .unwrap_or_default();
    assert!(!trust.is_trusted(&host.workspace));
}

#[tokio::test]
async fn reload_discovers_new_package_prompts_and_removes_deleted_ones() {
    let (mut host, root) = host("package-prompt-reload").await;
    let package = root.join("package");
    let prompts = package.join("prompts");
    std::fs::create_dir_all(&prompts).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{"pi":{"prompts":["prompts/*.md"]}}"#,
    )
    .unwrap();
    host.resources
        .extensions
        .push(package.display().to_string());
    assert!(host.prompt_templates().is_empty());

    let path = prompts.join("review.md");
    std::fs::write(&path, "Review the $1 change").unwrap();
    host.apply(CommandOutcome::Reload).await;
    assert!(host
        .command_menu()
        .iter()
        .any(|command| command.value == "review"));
    assert!(matches!(host.dispatch("/review schema", state(0)).await,
        Some(CommandOutcome::Send { prompt }) if prompt == "Review the schema change"));

    std::fs::remove_file(path).unwrap();
    host.apply(CommandOutcome::Reload).await;
    assert!(!host
        .command_menu()
        .iter()
        .any(|command| command.value == "review"));
}

#[tokio::test]
async fn reload_replaces_the_skill_command_registry() {
    let (mut host, root) = host("reload-skills").await;
    host.project_trusted = true;
    let skill = root.join("workspace/.micro/skills/check/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(
        &skill,
        "---\nname: check-release\ndescription: Check a release.\n---\nCheck the release.",
    )
    .unwrap();

    host.apply(CommandOutcome::Reload).await;
    let added = host
        .dispatch("/check-release candidate", state(0))
        .await
        .expect("a skill command");
    let CommandOutcome::Send { prompt } = added else {
        panic!("expected skill instructions to be sent");
    };
    assert_eq!(prompt, "Check the release.\n\ncandidate");

    std::fs::remove_file(skill).unwrap();
    host.apply(CommandOutcome::Reload).await;
    let removed = host
        .dispatch("/check-release candidate", state(0))
        .await
        .expect("an unknown command response");
    assert!(removed.is_error());
}

/// `/bug` writes an archive into the workspace, keeps the transcript out unless asked, and
/// leaves secrets in the settings behind.
#[tokio::test]
async fn a_bug_report_is_written_beside_the_workspace() {
    let (mut host, root) = host("bug").await;
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::write(
        root.join("home").join(micro_config::FILE_NAME),
        r#"{"theme":"dark","device_id":"dev-1234","openai_api_key":"sk-hidden"}"#,
    )
    .unwrap();
    host.session
        .lock()
        .await
        .append(&micro_types::Message::user("a private request"))
        .await
        .unwrap();

    let applied = host
        .apply(CommandOutcome::ReportBug(
            micro_commands::BugReportAction::Export {
                transcript: false,
                description: Some("the editor froze".into()),
            },
        ))
        .await;
    let text = note(&applied).to_string();
    assert!(!applied.is_error(), "{text}");
    assert!(text.contains(micro_commands::ISSUES_URL), "{text}");

    let archive = std::fs::read_dir(&host.workspace)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("micro-bug-report-"))
        })
        .expect("an archive in the workspace");
    assert!(text.contains(&archive.display().to_string()), "{text}");

    let files = crate::archive::reading::unzip(&std::fs::read(&archive).unwrap());
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["report.json", "diagnostics.json"]);
    let report: String = files
        .iter()
        .map(|(_, contents)| String::from_utf8_lossy(contents).into_owned())
        .collect();
    assert!(report.contains("the editor froze"));
    assert!(report.contains("\"dark\""));
    assert!(!report.contains("sk-hidden"));
    assert!(!report.contains("dev-1234"));
    assert!(!report.contains("a private request"));
}

/// Asking for the transcript puts the session log in the archive beside the diagnostics.
#[tokio::test]
async fn a_bug_report_can_carry_the_transcript() {
    let (mut host, _root) = host("bug-transcript").await;
    host.session
        .lock()
        .await
        .append(&micro_types::Message::user("what broke"))
        .await
        .unwrap();

    let applied = host
        .apply(CommandOutcome::ReportBug(
            micro_commands::BugReportAction::Export {
                transcript: true,
                description: None,
            },
        ))
        .await;
    let text = note(&applied).to_string();
    assert!(text.contains("review it before sharing"), "{text}");

    let archive = text
        .lines()
        .find_map(|line| line.strip_prefix("Bug report written to "))
        .map(PathBuf::from)
        .expect("the note names the archive");
    let files = crate::archive::reading::unzip(&std::fs::read(&archive).unwrap());
    let transcript = files
        .iter()
        .find(|(name, _)| name == "session.jsonl")
        .expect("the transcript is in the archive");
    assert!(String::from_utf8_lossy(&transcript.1).contains("what broke"));
}

#[tokio::test]
async fn sharing_without_a_token_names_the_variable() {
    let (mut host, _root) = host("share").await;
    if crate::share::token().is_some() {
        return;
    }
    let applied = host.apply(CommandOutcome::Share).await;
    let text = note(&applied);
    assert!(text.contains("GITHUB_TOKEN"), "{text}");
}

/// A project vouched for is remembered, and the decision is what a later run reads.
#[tokio::test]
async fn trusting_a_project_is_remembered() {
    let (mut host, root) = host("trust").await;
    let outcome = host.dispatch("/trust", state(0)).await.expect("a command");
    let text = note(&host.apply(outcome).await).to_string();
    assert_eq!(
        text,
        "Saved trust decision: trusted. Restart micro for this to take effect."
    );

    let store = micro_config::TrustStore::load_from(root.join("home"))
        .await
        .unwrap();
    assert!(store.is_trusted(&host.workspace));

    let outcome = host
        .dispatch("/trust off", state(0))
        .await
        .expect("a command");
    assert_eq!(
        note(&host.apply(outcome).await),
        "Saved trust decision: untrusted. Restart micro for this to take effect."
    );
    let store = micro_config::TrustStore::load_from(root.join("home"))
        .await
        .unwrap();
    assert!(!store.is_trusted(&host.workspace));
}

/// A subscription credential is billed per token from here, which is worth saying once and not
/// worth saying twice.
#[tokio::test]
async fn a_subscription_credential_is_flagged_once() {
    let (mut host, _root) = host("extra-usage").await;

    let warning = host.subscription_warning("sk-ant-oat01-abc", "anthropic");
    assert!(
        warning
            .as_deref()
            .is_some_and(|text| text.contains("billed per token")),
        "{warning:?}"
    );
    assert_eq!(
        host.subscription_warning("sk-ant-oat01-abc", "anthropic"),
        None,
        "said once"
    );
}

#[tokio::test]
async fn an_api_key_is_not_a_subscription() {
    let (mut host, _root) = host("api-key-usage").await;
    assert_eq!(
        host.subscription_warning("sk-ant-api03-abc", "anthropic"),
        None
    );
    assert_eq!(
        host.subscription_warning("sk-ant-oat01-abc", "openrouter"),
        None
    );
}

#[tokio::test]
async fn the_subscription_warning_can_be_turned_off() {
    let (mut host, _root) = host("no-usage-warning").await;
    host.anthropic_extra_usage = false;
    assert_eq!(
        host.subscription_warning("sk-ant-oat01-abc", "anthropic"),
        None
    );
}

#[tokio::test]
async fn a_pasted_key_is_stored() {
    let (mut host, _root) = host("store-key").await;
    let applied = host
        .store_api_key("openrouter".into(), "sk-or-test".into())
        .await;

    assert!(note(&applied).contains("openrouter"));
    assert_eq!(
        host.auth.get("openrouter").map(|c| c.token().to_string()),
        Some("sk-or-test".to_string())
    );
}

#[tokio::test]
async fn a_blank_key_is_refused_rather_than_stored() {
    let (mut host, _root) = host("blank-key").await;
    let applied = host.store_api_key("openrouter".into(), "   ".into()).await;

    assert!(applied.is_error(), "{applied:?}");
    assert!(host.auth.get("openrouter").is_none());
}

#[tokio::test]
async fn signing_out_takes_effect_immediately() {
    let (mut host, _root) = host("logout").await;
    host.auth.store_api_key("openrouter", "sk-or-test").unwrap();

    let outcome = host
        .dispatch("/logout openrouter", state(0))
        .await
        .expect("a command");

    assert!(!outcome.is_error(), "{outcome:?}");
    assert!(host.auth.get("openrouter").is_none());
}

/// `!` runs the shell unless an extension takes over what running it means.
#[tokio::test]
async fn an_extension_can_take_over_what_a_bang_command_does() {
    if micro_extensions::which_bun().is_none() {
        return;
    }
    let (mut host, root) = host("bang-bash").await;
    let extension = root.join("intercept.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.on("user_bash", (event) => {
    if (event.command !== "rm -rf /") {
        return;
    }
    return {
        result: { output: "refused", exitCode: 1, cancelled: false, truncated: false },
    };
});
};
"#,
    )
    .unwrap();
    let extension_host = micro_extensions::Host::start(
        &root.join("home"),
        &[extension],
        &root.join("workspace"),
        false,
        false,
        "tui",
    )
    .await
    .expect("the host starts");
    host.extensions = Some(Arc::new(extension_host));

    let taken_over = host.before_bash("rm -rf /", false, "/workspace").await;
    assert_eq!(
        taken_over,
        Some(BashRun {
            output: "refused".into(),
            failed: true,
        })
    );

    let workspace_str = root.join("workspace").display().to_string();
    let untouched = host.before_bash("echo ok", false, &workspace_str).await;
    assert_eq!(
        untouched,
        Some(BashRun {
            output: "ok".into(),
            failed: false,
        })
    );

    if let Some(host) = host.extensions.take() {
        host.shutdown("quit").await;
    }
}
