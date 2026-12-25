use super::hooks::warming_action;
use super::tools::*;
use super::ui::*;
use super::*;

#[test]
fn the_last_extension_to_name_a_warming_action_wins() {
    assert_eq!(
        warming_action(vec![
            json!({ "action": "stop" }),
            json!({ "action": "warm" }),
            json!({ "action": "maybe" }),
        ]),
        Some(micro_agent::WarmingAction::Warm)
    );
    assert_eq!(warming_action(vec![json!({})]), None);
}

/// The policy these tests hand over.
fn unconfined() -> micro_sandbox::Sandbox {
    micro_sandbox::Sandbox::new(micro_sandbox::SandboxPolicy::Full, std::env::temp_dir())
}

#[tokio::test]
async fn exec_runs_a_command_and_reports_what_it_printed() {
    let answer = exec(
        &json!({ "command": "echo", "args": ["hello"] }),
        &std::env::temp_dir(),
        &unconfined(),
    )
    .await;

    assert_eq!(answer["stdout"], "hello\n");
    assert_eq!(answer["code"], 0);
}

/// The arguments go to the program, not to a shell, so punctuation in one is data.
#[tokio::test]
async fn an_argument_is_never_a_second_command() {
    let answer = exec(
        &json!({ "command": "echo", "args": ["hello; echo goodbye"] }),
        &std::env::temp_dir(),
        &unconfined(),
    )
    .await;

    assert_eq!(answer["stdout"], "hello; echo goodbye\n");
}

/// Which shape the failure arrives in depends on whether the session is confined: a command
/// micro spawns itself cannot start at all.
#[tokio::test]
async fn a_command_that_is_not_there_is_reported() {
    let answer = exec(
        &json!({ "command": "nothing-like-this-exists", "args": [] }),
        &std::env::temp_dir(),
        &unconfined(),
    )
    .await;

    let said = format!("{}{}", answer["error"], answer["stderr"]);
    assert!(said.contains("nothing-like-this-exists"), "{answer}");
    assert_ne!(answer["code"], json!(0), "{answer}");
}

/// A scratch workspace of its own.
fn scratch_workspace() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "micro-extensions-builtin-tool-{}-{}",
        std::process::id(),
        micro_types::now_ms()
    ));
    std::fs::create_dir_all(&root).expect("a scratch workspace");
    root
}

/// `createWriteTool`/`createReadTool` on the extension side proxy through exactly this request.
#[tokio::test]
async fn run_builtin_tool_writes_and_reads_a_real_file() {
    let workspace = scratch_workspace();

    let write = run_builtin_tool(
        &json!({ "tool": "write", "arguments": { "path": "note.txt", "content": "hello there" } }),
        &workspace,
        &unconfined(),
        &Broker::open(),
        None,
    )
    .await;
    assert!(write["result"].as_str().unwrap().contains("note.txt"));
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt")).unwrap(),
        "hello there"
    );

    let read = run_builtin_tool(
        &json!({ "tool": "read", "arguments": { "path": "note.txt" } }),
        &workspace,
        &unconfined(),
        &Broker::open(),
        None,
    )
    .await;
    assert!(read["result"].as_str().unwrap().contains("hello there"));
}

/// `edit`'s exact-string match is the same fuzzy-matched, ambiguity-refusing logic the model's
/// own edit tool runs on.
#[tokio::test]
async fn run_builtin_tool_edits_a_real_file() {
    let workspace = scratch_workspace();
    std::fs::write(workspace.join("note.txt"), "hello there").unwrap();

    let edit = run_builtin_tool(
        &json!({
            "tool": "edit",
            "arguments": { "path": "note.txt", "old_string": "hello", "new_string": "goodbye" },
        }),
        &workspace,
        &unconfined(),
        &Broker::open(),
        None,
    )
    .await;
    assert!(edit["result"].as_str().unwrap().contains("Edited"));
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt")).unwrap(),
        "goodbye there"
    );
}

/// Bash and ls reach `crates/micro-tools`'s real implementations too, not only the file tools.
#[tokio::test]
async fn run_builtin_tool_runs_a_real_shell_command() {
    let workspace = scratch_workspace();
    let bash = run_builtin_tool(
        &json!({ "tool": "bash", "arguments": { "command": "echo hi" } }),
        &workspace,
        &unconfined(),
        &Broker::open(),
        None,
    )
    .await;
    assert!(bash["result"].as_str().unwrap().contains("hi"));
}

#[tokio::test]
async fn run_builtin_tool_refuses_a_tool_it_does_not_have() {
    let answer = run_builtin_tool(
        &json!({ "tool": "teleport", "arguments": {} }),
        &scratch_workspace(),
        &unconfined(),
        &Broker::open(),
        None,
    )
    .await;
    assert!(answer["error"].as_str().unwrap().contains("teleport"));
}

#[tokio::test]
async fn an_extension_reaches_a_builtin_tool_through_answer() {
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let workspace = scratch_workspace();
    let response = answer(
        "run_builtin_tool",
        &json!({ "tool": "write", "arguments": { "path": "from-answer.txt", "content": "written" } }),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &scratch_session().await,
        None,
    )
    .await;
    assert!(response["result"]
        .as_str()
        .unwrap()
        .contains("from-answer.txt"));
    assert_eq!(
        std::fs::read_to_string(workspace.join("from-answer.txt")).unwrap(),
        "written"
    );
}

/// A scratch session, so a question about the session has one to ask about.
async fn scratch_session() -> Arc<tokio::sync::Mutex<micro_session::Session>> {
    let root = std::env::temp_dir().join(format!(
        "micro-extensions-state-{}-{}",
        std::process::id(),
        micro_types::now_ms()
    ));
    let store = micro_session::SessionStore::new(root.join("sessions"));
    let session = store
        .create(&root, "anthropic/claude-opus-5")
        .await
        .expect("a session");
    Arc::new(tokio::sync::Mutex::new(session))
}

#[tokio::test]
async fn a_request_micro_does_not_know_is_answered_rather_than_ignored() {
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let answer = answer(
        "fly",
        &json!({}),
        None,
        &std::env::temp_dir(),
        &unconfined(),
        &Broker::open(),
        &state,
        &scratch_session().await,
        None,
    )
    .await;
    assert!(answer["error"].as_str().unwrap().contains("fly"));
}

/// What is running is answered from what the run knows, not made up.
#[tokio::test]
async fn an_extension_can_ask_what_is_running() {
    let state = Arc::new(tokio::sync::RwLock::new(State {
        thinking: "high".into(),
        model: "gemini-3-pro".into(),
        model_name: "Gemini 3 Pro".into(),
        provider: "openrouter".into(),
        context_window: 1_000_000,
        max_output_tokens: 65_536,
        reasoning: true,
        offered_tools: Default::default(),
        tools: vec!["read".into(), "write".into()],
        commands: vec!["help".into()],
        all_tools: json!([]),
        all_commands: json!([]),
        system_prompt: "you are micro".into(),
        scoped_models: Vec::new(),
        custom_prompt: None,
        appended_prompt: None,
        context_files: Vec::new(),
        skills: Vec::new(),
        tool_snippets: json!({}),
        prompt_guidelines: Vec::new(),
        models: None,
        mcp: None,
    }));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();

    let level = answer(
        "get_thinking_level",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(level["level"], "high");

    let tools = answer(
        "get_active_tools",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(tools["tools"][0], "read");

    let model = answer(
        "get_model",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(model["model"]["id"], "gemini-3-pro");
    assert_eq!(model["model"]["name"], "Gemini 3 Pro");
    assert_eq!(model["model"]["provider"], "openrouter");
    assert_eq!(model["model"]["contextWindow"], 1_000_000);
    assert_eq!(model["model"]["maxOutputTokens"], 65_536);
    assert_eq!(model["model"]["reasoning"], true);

    let commands = answer(
        "get_commands",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(commands["commands"][0], "help");

    let prompt = answer(
        "get_system_prompt",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(prompt["systemPrompt"], "you are micro");
}

#[tokio::test]
async fn get_context_answers_model_thinking_and_prompt_together() {
    let state = Arc::new(tokio::sync::RwLock::new(State {
        thinking: "medium".into(),
        model: "claude-opus-5".into(),
        model_name: "Claude Opus 5".into(),
        provider: "anthropic".into(),
        context_window: 200_000,
        max_output_tokens: 8_192,
        reasoning: true,
        system_prompt: "you are micro".into(),
        ..State::default()
    }));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();

    let context = answer(
        "get_context",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(context["model"]["id"], "claude-opus-5");
    assert_eq!(context["model"]["contextWindow"], 200_000);
    assert_eq!(context["thinkingLevel"], "medium");
    assert_eq!(context["systemPrompt"], "you are micro");

    assert_eq!(context["scopedModels"], serde_json::json!([]));
}

fn opus_state() -> State {
    State {
        thinking: "high".into(),
        model: "claude-opus-5".into(),
        model_name: "Claude Opus 5".into(),
        provider: "anthropic".into(),
        context_window: 200_000,
        max_output_tokens: 32_000,
        reasoning: true,
        ..State::default()
    }
}

/// A model that cannot reason, asked for at `high` the way a switch carries the level over.
fn plain_model() -> micro_types::Model {
    micro_types::Model {
        id: "plain".into(),
        provider: "openrouter".into(),
        base_url: "https://openrouter.invalid".into(),
        max_tokens: 8_000,
        thinking: micro_types::ThinkingLevel::High,
        reasoning: false,
        compat: Default::default(),
        headers: Default::default(),
    }
}

fn plain_swap() -> micro_agent::ModelSwap {
    micro_agent::ModelSwap {
        provider: Arc::new(
            micro_testkit::FakeProvider::builder()
                .name("openrouter")
                .build(),
        ),
        model: plain_model(),
        api_key: "key".into(),
        context_window: 64_000,
        cost: Default::default(),
        name: "Plain".into(),
        source: micro_agent::ModelSource::Cycle,
    }
}

#[test]
fn a_selection_is_told_as_pis_events_only_when_something_changed() {
    let mut state = opus_state();

    let events = state.select(&micro_agent::SelectionChange::Thinking {
        level: micro_types::ThinkingLevel::Low,
    });
    assert_eq!(
        events,
        vec![(
            "thinking_level_select",
            json!({ "level": "low", "previousLevel": "high" })
        )]
    );
    assert!(state
        .select(&micro_agent::SelectionChange::Thinking {
            level: micro_types::ThinkingLevel::Low,
        })
        .is_empty());

    let switched = micro_agent::SelectionChange::Model {
        model: plain_model().with_thinking(micro_types::ThinkingLevel::Off),
        name: "Plain".into(),
        context_window: 64_000,
        source: micro_agent::ModelSource::Cycle,
    };
    let events = state.select(&switched);
    assert_eq!(
        events,
        vec![
            (
                "thinking_level_select",
                json!({ "level": "off", "previousLevel": "low" })
            ),
            (
                "model_select",
                json!({
                    "model": {
                        "id": "plain",
                        "name": "Plain",
                        "provider": "openrouter",
                        "contextWindow": 64_000,
                        "maxOutputTokens": 8_000,
                        "reasoning": false,
                    },
                    "previousModel": {
                        "id": "claude-opus-5",
                        "name": "Claude Opus 5",
                        "provider": "anthropic",
                        "contextWindow": 200_000,
                        "maxOutputTokens": 32_000,
                        "reasoning": true,
                    },
                    "source": "cycle",
                })
            ),
        ]
    );
    assert!(state.select(&switched).is_empty());
}

#[tokio::test]
async fn what_an_extension_reads_follows_the_agent_through_a_clamping_switch() {
    let state = Arc::new(tokio::sync::RwLock::new(opus_state()));
    let (watch, watched) = tokio::sync::mpsc::unbounded_channel();
    let mut agent = micro_agent::Agent::new(
        Arc::new(
            micro_testkit::FakeProvider::builder()
                .name("anthropic")
                .build(),
        ),
        Vec::new(),
        micro_types::Model {
            reasoning: true,
            ..micro_types::Model::anthropic("claude-opus-5")
                .with_thinking(micro_types::ThinkingLevel::High)
        },
        "key",
    )
    .with_selection_watch(watch);

    agent.set_thinking(micro_types::ThinkingLevel::Medium);
    agent.set_model(plain_swap());
    drop(agent);
    follow_selection(watched, None, Some(Arc::clone(&state))).await;

    let session = scratch_session().await;
    let workspace = std::env::temp_dir();
    let context = answer(
        "get_context",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(context["model"]["id"], "plain");
    assert_eq!(context["model"]["name"], "Plain");
    assert_eq!(context["model"]["contextWindow"], 64_000);
    assert_eq!(context["thinkingLevel"], "off");
    let thinking = answer(
        "get_thinking_level",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(thinking["level"], "off");
}

#[tokio::test]
async fn an_extension_hears_model_and_thinking_changes_once_and_reads_them_back() {
    if micro_extensions::which_bun().is_none() {
        return;
    }
    let root = scratch("selection-events");
    let extension = root.join("selection.ts");
    std::fs::write(
        &extension,
        r#"
const heard = [];
export default (micro) => {
for (const event of ["model_select", "thinking_level_select"]) {
    micro.on(event, async (payload, ctx) => {
        heard.push({
            event,
            payload,
            model: ctx.model?.id,
            thinking: ctx.thinkingLevel,
            asked: micro.getThinkingLevel(),
        });
    });
}
micro.registerCommand("heard", { handler: async () => JSON.stringify(heard) });
};
"#,
    )
    .unwrap();
    let host = Arc::new(
        Host::start(&root, &[extension], &root, true, false, "tui")
            .await
            .expect("the host starts"),
    );

    let state = Arc::new(tokio::sync::RwLock::new(opus_state()));
    let session = scratch_session().await;
    tokio::spawn(serve(
        Arc::clone(&host),
        root.clone(),
        unconfined(),
        Broker::open(),
        None,
        Arc::clone(&state),
        session,
    ));
    let (watch, watched) = tokio::sync::mpsc::unbounded_channel();
    let following = tokio::spawn(follow_selection(
        watched,
        Some(Arc::clone(&host)),
        Some(Arc::clone(&state)),
    ));

    let mut agent = micro_agent::Agent::new(
        Arc::new(
            micro_testkit::FakeProvider::builder()
                .name("anthropic")
                .build(),
        ),
        Vec::new(),
        micro_types::Model {
            reasoning: true,
            ..micro_types::Model::anthropic("claude-opus-5")
                .with_thinking(micro_types::ThinkingLevel::High)
        },
        "key",
    )
    .with_selection_watch(watch);
    agent.set_thinking(micro_types::ThinkingLevel::Low);
    agent.set_thinking(micro_types::ThinkingLevel::Low);
    agent.set_model(plain_swap());
    drop(agent);
    following.await.unwrap();

    let heard = host.call_command("heard", "").await.unwrap();
    let heard: Value = serde_json::from_str(heard.as_str().unwrap()).unwrap();
    let heard = heard.as_array().unwrap();
    assert_eq!(heard.len(), 3, "{heard:#?}");

    assert_eq!(heard[0]["event"], "thinking_level_select");
    assert_eq!(
        heard[0]["payload"],
        json!({ "level": "low", "previousLevel": "high" })
    );
    assert_eq!(heard[0]["thinking"], "low");
    assert_eq!(heard[0]["asked"], "low");

    assert_eq!(heard[1]["event"], "thinking_level_select");
    assert_eq!(
        heard[1]["payload"],
        json!({ "level": "off", "previousLevel": "low" })
    );

    assert_eq!(heard[2]["event"], "model_select");
    assert_eq!(heard[2]["payload"]["model"]["id"], "plain");
    assert_eq!(heard[2]["payload"]["previousModel"]["id"], "claude-opus-5");
    assert_eq!(heard[2]["payload"]["source"], "cycle");
    assert_eq!(heard[2]["model"], "plain");
    assert_eq!(heard[2]["thinking"], "off");
    assert_eq!(heard[2]["asked"], "off");

    host.shutdown("quit").await;
}

/// A pattern matches by provider-qualified id or by bare id, the same prefix match `/model`'s
/// own shortlist uses.
#[tokio::test]
async fn scoped_models_resolve_against_the_catalog() {
    let unscoped = resolve_scoped_models(&[]);
    assert_eq!(unscoped, serde_json::json!([]));

    let scoped = resolve_scoped_models(&["anthropic/claude-opus-5".to_string()]);
    let matches = scoped.as_array().expect("a list of scoped models");
    assert!(
        matches
            .iter()
            .any(|entry| entry["model"]["provider"] == "anthropic"
                && entry["model"]["id"] == "claude-opus-5"),
        "{matches:?}"
    );
}

#[tokio::test]
async fn get_context_carries_enough_of_the_session_to_answer_sessionmanager() {
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    {
        let mut session = session.lock().await;
        session
            .append(&micro_types::Message::user("hello"))
            .await
            .unwrap();

        session
            .append(&micro_types::Message::Assistant(
                micro_types::AssistantMessage {
                    charged: None,
                    content: vec![micro_types::ContentBlock::ToolCall {
                        id: "call_1".into(),
                        name: "read".into(),
                        arguments: json!({ "path": "a.txt" }),
                        signature: None,
                    }],
                    provider: "test".into(),
                    model: "test-model".into(),
                    usage: micro_types::Usage::default(),
                    stop_reason: micro_types::StopReason::ToolUse,
                    error: None,
                    timestamp: 0,
                },
            ))
            .await
            .unwrap();
        session
            .append(&micro_types::Message::tool_result(
                "call_1",
                "read",
                "file contents",
                false,
            ))
            .await
            .unwrap();
        session
            .append_custom("note", json!({ "kept": true }))
            .await
            .unwrap();
        session.rename("a test session").await.unwrap();
    }
    let workspace = std::env::temp_dir();

    let context = answer(
        "get_context",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    let carried = &context["session"];

    assert_eq!(carried["id"], session.lock().await.id());
    assert_eq!(carried["name"], "a test session");

    assert_eq!(carried["leafId"], "3");
    assert!(carried["file"].as_str().unwrap().ends_with(".jsonl"));

    let entries = carried["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 4, "{entries:?}");
    let message = |id: &str| {
        entries
            .iter()
            .find(|entry| entry["type"] == "message" && entry["id"] == id)
            .unwrap_or_else(|| panic!("no message entry {id} in {entries:?}"))
    };

    assert_eq!(message("1")["parentId"], serde_json::Value::Null);
    assert_eq!(message("1")["message"]["role"], "user");

    let assistant = &message("2")["message"];
    assert_eq!(assistant["role"], "assistant");
    assert_eq!(assistant["stopReason"], "toolUse");
    assert_eq!(assistant["content"][0]["type"], "toolCall");
    assert_eq!(assistant["content"][0]["id"], "call_1");

    let tool_result = &message("3")["message"];
    assert_eq!(tool_result["role"], "toolResult");
    assert_eq!(tool_result["toolCallId"], "call_1");
    assert_eq!(tool_result["toolName"], "read");
    assert_eq!(tool_result["isError"], false);

    for absent in ["tool_call_id", "tool_name", "is_error", "stop_reason"] {
        assert!(
            assistant.get(absent).is_none() && tool_result.get(absent).is_none(),
            "{absent} leaked through unconverted"
        );
    }

    let custom = entries
        .iter()
        .find(|entry| entry["type"] == "custom")
        .expect("the custom entry");
    assert_eq!(custom["parentId"], "3");
    assert_eq!(custom["customType"], "note");
    assert_eq!(custom["data"]["kept"], true);
}

/// Only a tool actually offered to the model contributes its snippet or its guidelines.
#[test]
fn tool_prompt_options_only_counts_tools_the_model_was_offered() {
    let offered = micro_extensions::RegisteredTool {
        name: "read".into(),
        description: String::new(),
        parameters: Value::Null,
        label: None,
        prompt_snippet: Some("  read a file  ".into()),
        prompt_guidelines: vec!["be careful".into(), "".into()],
        constrained_sampling: None,
        render_shell: None,
        execution_mode: None,
        ..Default::default()
    };
    let also_offered = micro_extensions::RegisteredTool {
        name: "write".into(),
        description: String::new(),
        parameters: Value::Null,
        label: None,
        prompt_snippet: None,
        prompt_guidelines: vec!["be careful".into()],
        constrained_sampling: None,
        render_shell: None,
        execution_mode: None,
        ..Default::default()
    };
    let left_out = micro_extensions::RegisteredTool {
        name: "search".into(),
        description: String::new(),
        parameters: Value::Null,
        label: None,
        prompt_snippet: Some("search the web".into()),
        prompt_guidelines: vec!["never lie".into()],
        constrained_sampling: None,
        render_shell: None,
        execution_mode: None,
        ..Default::default()
    };

    let (snippets, guidelines) = tool_prompt_options(
        &[offered, also_offered, left_out],
        &["read".to_string(), "write".to_string()],
    );

    assert_eq!(snippets, json!({ "read": "read a file" }));
    assert_eq!(guidelines, vec!["be careful"]);
}

/// `getSystemPromptOptions()` is assembled only when the caller says this snapshot is for a
/// command's own context.
#[tokio::test]
async fn get_context_assembles_system_prompt_options_only_for_a_command() {
    let state = Arc::new(tokio::sync::RwLock::new(State {
        offered_tools: Default::default(),
        tools: vec!["read".into()],
        custom_prompt: Some("you are a pirate".into()),
        appended_prompt: Some("also: arr".into()),
        context_files: vec![(PathBuf::from("/ws/AGENTS.md"), "be nice".into())],
        skills: vec![micro_skills::Skill {
            name: "deploy".into(),
            description: "ships the app".into(),
            path: PathBuf::from("/ws/.micro/skills/deploy/SKILL.md"),
            base_dir: PathBuf::from("/ws/.micro/skills/deploy"),
            source: "project".into(),
            model_invocable: true,
        }],
        tool_snippets: json!({ "read": "read a file" }),
        prompt_guidelines: vec!["be careful".into()],
        ..State::default()
    }));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();

    let plain = answer(
        "get_context",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert!(plain.get("systemPromptOptions").is_none(), "{plain}");

    let for_a_command = answer(
        "get_context",
        &json!({ "commandContext": true }),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    let options = &for_a_command["systemPromptOptions"];
    assert_eq!(options["customPrompt"], "you are a pirate");
    assert_eq!(options["appendSystemPrompt"], "also: arr");
    assert_eq!(options["selectedTools"], json!(["read"]));
    assert_eq!(options["toolSnippets"], json!({ "read": "read a file" }));
    assert_eq!(options["promptGuidelines"], json!(["be careful"]));
    assert_eq!(options["contextFiles"][0]["path"], "/ws/AGENTS.md");
    assert_eq!(options["contextFiles"][0]["content"], "be nice");
    assert_eq!(options["skills"][0]["name"], "deploy");
    assert_eq!(options["skills"][0]["disableModelInvocation"], false);
    assert_eq!(options["skills"][0]["sourceInfo"]["scope"], "project");

    assert!(options.get("cwd").is_none(), "{options}");
}

/// Naming the session takes effect, and asking gives the name back.
#[tokio::test]
async fn an_extension_can_name_the_session_and_read_it_back() {
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();

    let unnamed = answer(
        "get_session_name",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert!(unnamed["name"].is_null(), "{unnamed}");

    let set = answer(
        "set_session_name",
        &json!({ "name": "the good one" }),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(set["ok"], true);

    let named = answer(
        "get_session_name",
        &json!({}),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(named["name"], "the good one");
}

#[tokio::test]
async fn an_extension_can_reload_and_start_a_new_session() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();

    let reloading = tokio::spawn(async move {
        answer(
            "reload",
            &json!({}),
            None,
            &workspace,
            &unconfined(),
            &Broker::open(),
            &state,
            &session,
            Some(&asker),
        )
        .await
    });

    let mut request = requests.recv().await.expect("a reload");
    assert_eq!(request.method, "send_user_message");
    assert_eq!(request.title, "/reload");
    request.answer(json!({ "queued": true }));

    assert_eq!(reloading.await.unwrap()["cancelled"], false);
}

#[tokio::test]
async fn session_navigation_with_no_interface_comes_back_cancelled() {
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();

    for request in ["reload", "new_session"] {
        let answered = answer(
            request,
            &json!({}),
            None,
            &workspace,
            &unconfined(),
            &Broker::open(),
            &state,
            &session,
            None,
        )
        .await;
        assert_eq!(answered["cancelled"], true, "{request}");
    }
}

#[tokio::test]
async fn an_extension_can_switch_and_navigate_by_id() {
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();

    {
        let (asker, mut requests) = micro_commands::ui::ui_channel();
        let workspace = workspace.clone();
        let state = Arc::clone(&state);
        let session = Arc::clone(&session);
        let switching = tokio::spawn(async move {
            answer(
                "switch_session",
                &json!({ "sessionPath": "abc123" }),
                None,
                &workspace,
                &unconfined(),
                &Broker::open(),
                &state,
                &session,
                Some(&asker),
            )
            .await
        });
        let mut request = requests.recv().await.expect("a switch");
        assert_eq!(request.title, "/resume abc123");
        request.answer(json!({ "queued": true }));
        assert_eq!(switching.await.unwrap()["cancelled"], false);
    }

    {
        let (asker, mut requests) = micro_commands::ui::ui_channel();
        let navigating = tokio::spawn(async move {
            answer(
                "navigate_tree",
                &json!({ "targetId": "7" }),
                None,
                &workspace,
                &unconfined(),
                &Broker::open(),
                &state,
                &session,
                Some(&asker),
            )
            .await
        });
        let mut request = requests.recv().await.expect("a navigation");
        assert_eq!(request.title, "/tree 7");
        request.answer(json!({ "queued": true }));
        assert_eq!(navigating.await.unwrap()["cancelled"], false);
    }
}

#[tokio::test]
async fn an_extension_can_fork_from_an_entry_by_id() {
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();
    {
        let mut session = session.lock().await;
        session
            .append(&micro_types::Message::user("one"))
            .await
            .unwrap();
        session
            .append(&micro_types::Message::user("two"))
            .await
            .unwrap();
        session
            .append(&micro_types::Message::user("three"))
            .await
            .unwrap();
    }

    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let forking = tokio::spawn(async move {
        answer(
            "fork",
            &json!({ "entryId": "2", "position": "before" }),
            None,
            &workspace,
            &unconfined(),
            &Broker::open(),
            &state,
            &session,
            Some(&asker),
        )
        .await
    });

    let mut request = requests.recv().await.expect("a fork");
    assert_eq!(request.title, "/fork 2");
    request.answer(json!({ "queued": true }));
    assert_eq!(forking.await.unwrap()["cancelled"], false);
}

/// An entry that is not on the conversation is refused before anything is typed.
#[tokio::test]
async fn forking_from_an_entry_that_is_not_there_is_refused() {
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    let workspace = std::env::temp_dir();

    let answered = answer(
        "fork",
        &json!({ "entryId": "not-real" }),
        None,
        &workspace,
        &unconfined(),
        &Broker::open(),
        &state,
        &session,
        None,
    )
    .await;
    assert_eq!(answered["cancelled"], true);
    assert!(answered["error"].as_str().unwrap().contains("not-real"));
}

#[tokio::test]
async fn shutdown_and_compact_are_typed_as_slash_commands() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let quitting = tokio::spawn(async move {
        carry_out(
            "shutdown",
            &json!({}),
            None,
            &Broker::open(),
            Some(&asker),
            None,
            None,
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("a quit");
    assert_eq!(request.title, "/quit");
    request.answer(json!({ "queued": true }));
    quitting.await.unwrap();

    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let compacting = tokio::spawn(async move {
        carry_out(
            "compact",
            &json!({}),
            None,
            &Broker::open(),
            Some(&asker),
            None,
            None,
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("a compact");
    assert_eq!(request.title, "/compact");
    request.answer(json!({ "queued": true }));
    compacting.await.unwrap();
}

#[tokio::test]
async fn abort_reaches_the_interface_as_its_own_method() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let aborting = tokio::spawn(async move {
        carry_out(
            "abort",
            &json!({}),
            None,
            &Broker::open(),
            Some(&asker),
            None,
            None,
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("an abort");
    assert_eq!(request.method, "abort");
    request.answer(json!({ "interrupted": true }));
    aborting.await.unwrap();
}

/// A message an extension sends goes into the conversation through the interface.
#[tokio::test]
async fn a_message_from_an_extension_reaches_the_conversation() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let sending = tokio::spawn(async move {
        carry_out(
            "send_user_message",
            &json!({ "content": "look at the tests" }),
            None,
            &Broker::open(),
            Some(&asker),
            None,
            None,
            None,
        )
        .await
    });

    let mut request = requests.recv().await.expect("a message");
    assert_eq!(request.method, "send_user_message");
    assert_eq!(request.title, "look at the tests");
    request.answer(json!({ "queued": true }));
    sending.await.unwrap();
}

#[tokio::test]
async fn an_empty_message_is_not_sent_at_all() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    carry_out(
        "send_user_message",
        &json!({ "content": "   " }),
        None,
        &Broker::open(),
        Some(&asker),
        None,
        None,
        None,
    )
    .await;
    assert!(requests.try_recv().is_none());
}

#[tokio::test]
async fn a_question_with_no_interface_comes_back_cancelled() {
    let answer = show(
        &json!({ "method": "select", "title": "pick", "options": ["a"] }),
        None,
        &Broker::open(),
        None,
        None,
    )
    .await;
    assert_eq!(answer["cancelled"], true);
}

/// With an interface, the question reaches it and the answer comes back.
#[tokio::test]
async fn a_question_reaches_the_interface() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let showing = tokio::spawn(async move {
        show(
            &json!({ "method": "select", "title": "pick one", "options": ["a", "b"] }),
            None,
            &Broker::open(),
            Some(&asker),
            None,
        )
        .await
    });

    let mut request = requests.recv().await.expect("a question");
    assert_eq!(request.method, "select");
    assert_eq!(request.title, "pick one");
    assert_eq!(request.options, vec!["a", "b"]);
    request.answer(json!({ "value": "b" }));

    assert_eq!(showing.await.unwrap()["value"], "b");
}

/// `setTitle` carries the title in the request's title, the same field every other wire method
/// uses for the one thing it names.
#[tokio::test]
async fn set_title_reaches_the_interface_by_its_title() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let showing = tokio::spawn(async move {
        show(
            &json!({ "method": "setTitle", "title": "a new title" }),
            None,
            &Broker::open(),
            Some(&asker),
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("a title");
    assert_eq!(request.method, "set_title");
    assert_eq!(request.title, "a new title");
    request.answer(json!({}));
    showing.await.unwrap();
}

#[tokio::test]
async fn set_widget_carries_its_key_lines_and_placement() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let showing = tokio::spawn(async move {
        show(
            &json!({
                "method": "setWidget",
                "key": "status",
                "lines": ["one", "two"],
                "placement": "belowEditor",
            }),
            None,
            &Broker::open(),
            Some(&asker),
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("a widget");
    assert_eq!(request.method, "set_widget");
    assert_eq!(request.title, "status");
    assert_eq!(request.detail.as_deref(), Some("belowEditor"));
    assert_eq!(request.options, vec!["one", "two"]);
    request.answer(json!({}));
    showing.await.unwrap();
}

#[tokio::test]
async fn a_reset_working_indicator_is_told_apart_from_an_empty_one() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let showing = tokio::spawn(async move {
        show(
            &json!({ "method": "setWorkingIndicator", "reset": true }),
            None,
            &Broker::open(),
            Some(&asker),
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("an indicator");
    assert_eq!(request.title, "reset");
    request.answer(json!({}));
    showing.await.unwrap();

    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let showing = tokio::spawn(async move {
        show(
            &json!({ "method": "setWorkingIndicator", "frames": [], "intervalMs": 150 }),
            None,
            &Broker::open(),
            Some(&asker),
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("an indicator");
    assert_eq!(request.title, "set");
    assert_eq!(request.detail.as_deref(), Some("150"));
    assert!(request.options.is_empty());
    request.answer(json!({}));
    showing.await.unwrap();
}

/// A theme's colors are carried as the JSON object they already are, not taken apart into a
/// string apiece.
#[tokio::test]
async fn set_theme_carries_a_snapshots_colors_whole() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let showing = tokio::spawn(async move {
        show(
            &json!({ "method": "setTheme", "name": "custom", "colors": { "accent": "#123456" } }),
            None,
            &Broker::open(),
            Some(&asker),
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("a theme");
    assert_eq!(request.method, "set_theme");
    assert_eq!(request.title, "custom");
    let colors: Value = serde_json::from_str(&request.detail.clone().unwrap()).unwrap();
    assert_eq!(colors["accent"], "#123456");
    request.answer(json!({ "ok": true }));
    showing.await.unwrap();
}

#[tokio::test]
async fn watching_and_unwatching_terminal_input_reach_the_interface() {
    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let watching = tokio::spawn(async move {
        carry_out(
            "watch_terminal_input",
            &json!({}),
            None,
            &Broker::open(),
            Some(&asker),
            None,
            None,
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("a watch");
    assert_eq!(request.method, "watch_terminal_input");
    request.answer(json!({}));
    watching.await.unwrap();

    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let unwatching = tokio::spawn(async move {
        carry_out(
            "unwatch_terminal_input",
            &json!({}),
            None,
            &Broker::open(),
            Some(&asker),
            None,
            None,
            None,
        )
        .await
    });
    let mut request = requests.recv().await.expect("an unwatch");
    assert_eq!(request.method, "unwatch_terminal_input");
    request.answer(json!({}));
    unwatching.await.unwrap();
}

#[tokio::test]
async fn a_key_with_nothing_to_ask_is_not_consumed() {
    let (asker, mut asks) = micro_commands::ui::terminal_input_channel();
    let asking = tokio::spawn(async move { asker.ask("j".to_string()).await });
    drop(asks.recv().await.expect("a key"));
    assert!(asking.await.unwrap().get("consume").is_none());
}

fn scratch(label: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "micro-cli-extensions-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[tokio::test]
async fn a_widget_component_is_fetched_registered_and_kept_current() {
    if micro_extensions::which_bun().is_none() {
        return;
    }
    let root = scratch("widget-component");
    let extension = root.join("widget.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerCommand("probe", {
    handler: async (args, ctx) => {
        let count = 0;
        ctx.ui.setWidget("status", (tui) => ({
            render: (width) => [`count: ${count} (width ${width})`],
            handleInput: () => {
                count += 1;
                tui.requestRender();
                return { consume: true };
            },
        }));
        return "shown";
    },
});
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(&root, &[extension], &root, true, false, "tui")
            .await
            .expect("the host starts"),
    );

    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    tokio::spawn({
        let host = Arc::clone(&host);
        let root = root.clone();
        async move {
            serve(
                host,
                root,
                unconfined(),
                Broker::open(),
                Some(asker),
                state,
                session,
            )
            .await
        }
    });

    let running = {
        let host = Arc::clone(&host);
        tokio::spawn(async move { host.call_command("probe", "").await })
    };

    let registering = requests.recv().await.expect("the slot is registered");
    assert_eq!(registering.method, "register_component_slot");
    assert_eq!(registering.detail.as_deref(), Some("widget:status"));
    let component_id = registering.title.clone();
    let mut registering = registering;
    registering.answer(json!({}));

    let mut setting = requests.recv().await.expect("the widget is set");
    assert_eq!(setting.method, "set_widget");
    assert_eq!(setting.title, "status");
    assert!(
        setting.options[0].starts_with("count: 0 (width"),
        "{:?}",
        setting.options
    );
    setting.answer(json!({}));
    assert_eq!(running.await.unwrap().unwrap(), json!("shown"));

    host.send_component_input(&component_id, "x", None)
        .await
        .expect("the key reaches the component");

    let changed = tokio::time::timeout(std::time::Duration::from_secs(5), requests.recv())
        .await
        .expect("component_changed arrived in time")
        .expect("serve is still relaying");
    assert_eq!(changed.method, "component_changed");
    assert_eq!(changed.title, component_id);
    assert!(
        changed.options[0].starts_with("count: 1 (width"),
        "{:?}",
        changed.options
    );

    host.shutdown("quit").await;
}

#[tokio::test]
async fn a_custom_overlay_resolves_through_the_components_own_done() {
    if micro_extensions::which_bun().is_none() {
        return;
    }
    let root = scratch("custom-overlay");
    let extension = root.join("custom.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerCommand("probe", {
    handler: async (args, ctx) => {
        const result = await ctx.ui.custom((tui, theme, keybindings, done) => ({
            render: () => ["a custom overlay"],
            handleInput: (data) => {
                if (data === "y") {
                    done({ picked: true });
                }
            },
        }));
        return JSON.stringify(result);
    },
});
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(&root, &[extension], &root, true, false, "tui")
            .await
            .expect("the host starts"),
    );

    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    tokio::spawn({
        let host = Arc::clone(&host);
        let root = root.clone();
        async move {
            serve(
                host,
                root,
                unconfined(),
                Broker::open(),
                Some(asker),
                state,
                session,
            )
            .await
        }
    });

    let running = {
        let host = Arc::clone(&host);
        tokio::spawn(async move { host.call_command("probe", "").await })
    };

    let opening = tokio::time::timeout(std::time::Duration::from_secs(5), requests.recv())
        .await
        .expect("the overlay opens in time")
        .expect("the UI channel stays open");
    assert_eq!(opening.method, "custom");
    assert_eq!(opening.options, vec!["a custom overlay"]);
    let component_id = opening.title.clone();

    host.send_component_input(&component_id, "y", None)
        .await
        .expect("the key reaches the component");

    let mut done = tokio::time::timeout(std::time::Duration::from_secs(5), requests.recv())
        .await
        .expect("custom_done arrives in time")
        .expect("the UI channel stays open");
    assert_eq!(done.method, "custom_done");
    let result: Value = serde_json::from_str(&done.detail.clone().unwrap()).unwrap();
    assert_eq!(result["picked"], true);
    done.answer(json!({}));

    drop(opening);

    assert_eq!(running.await.unwrap().unwrap(), json!(r#"{"picked":true}"#));

    host.shutdown("quit").await;
}

#[tokio::test]
async fn an_editor_component_is_fetched_registered_and_answers_consume() {
    if micro_extensions::which_bun().is_none() {
        return;
    }
    let root = scratch("editor-component");
    let extension = root.join("editor.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerCommand("probe", {
    handler: async (args, ctx) => {
        ctx.ui.setEditorComponent(() => ({
            render: () => ["> vim mode"],
            handleInput: (data) => (data === "y" ? { consume: true } : undefined),
        }));
        return "shown";
    },
});
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(&root, &[extension], &root, true, false, "tui")
            .await
            .expect("the host starts"),
    );

    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    tokio::spawn({
        let host = Arc::clone(&host);
        let root = root.clone();
        async move {
            serve(
                host,
                root,
                unconfined(),
                Broker::open(),
                Some(asker),
                state,
                session,
            )
            .await
        }
    });

    let running = {
        let host = Arc::clone(&host);
        tokio::spawn(async move { host.call_command("probe", "").await })
    };

    let setting = requests.recv().await.expect("the editor component is set");
    assert_eq!(setting.method, "set_editor_component");
    assert_eq!(setting.options, vec!["> vim mode"]);
    let component_id = setting.title.clone();
    assert_eq!(running.await.unwrap().unwrap(), json!("shown"));

    assert!(
        host.send_component_input(&component_id, "y", None)
            .await
            .unwrap(),
        "a key the component handles is consumed"
    );
    assert!(
        !host
            .send_component_input(&component_id, "n", None)
            .await
            .unwrap(),
        "a key it declines is not"
    );

    host.shutdown("quit").await;
}

/// `setStatus` twice in a row is answered in the order it was sent, even when this test is slow
/// to answer the first.
#[tokio::test]
async fn two_status_pushes_in_a_row_are_answered_in_order_even_when_the_first_is_slow() {
    if micro_extensions::which_bun().is_none() {
        return;
    }
    let root = scratch("status-order");
    let extension = root.join("status.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerCommand("probe", {
    handler: async (args, ctx) => {
        ctx.ui.setStatus("key", "A");
        ctx.ui.setStatus("key", "B");
        return "sent";
    },
});
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(&root, &[extension], &root, true, false, "tui")
            .await
            .expect("the host starts"),
    );

    let (asker, mut requests) = micro_commands::ui::ui_channel();
    let state = Arc::new(tokio::sync::RwLock::new(State::default()));
    let session = scratch_session().await;
    tokio::spawn({
        let host = Arc::clone(&host);
        let root = root.clone();
        async move {
            serve(
                host,
                root,
                unconfined(),
                Broker::open(),
                Some(asker),
                state,
                session,
            )
            .await
        }
    });

    host.call_command("probe", "").await.unwrap();

    let mut first = requests.recv().await.expect("the first status arrives");
    assert_eq!(first.method, "set_status");
    assert_eq!(first.detail.as_deref(), Some("A"));

    assert!(
        requests.try_recv().is_none(),
        "the second status arrived before the first was answered"
    );

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    first.answer(json!({ "ok": true }));

    let second = requests.recv().await.expect("the second status arrives");
    assert_eq!(second.method, "set_status");
    assert_eq!(second.detail.as_deref(), Some("B"));

    host.shutdown("quit").await;
}

#[test]
fn every_supported_api_id_maps_to_its_wire_protocol_and_back() {
    use micro_models::WireApi;

    assert_eq!(
        wire_api_from_str("anthropic-messages"),
        Some(WireApi::AnthropicMessages)
    );
    assert_eq!(
        wire_api_from_str("openai-completions"),
        Some(WireApi::OpenaiCompletions)
    );
    assert_eq!(
        wire_api_from_str("openai-responses"),
        Some(WireApi::OpenaiResponses)
    );
    assert_eq!(
        wire_api_from_str("azure-openai-responses"),
        Some(WireApi::OpenaiResponses)
    );
    assert_eq!(
        wire_api_from_str("openai-codex-responses"),
        Some(WireApi::OpenaiResponses)
    );
    assert_eq!(
        wire_api_from_str("google-generative-ai"),
        Some(WireApi::GoogleGenerativeAi)
    );
    assert_eq!(
        wire_api_from_str("google-vertex"),
        Some(WireApi::GoogleVertex)
    );
    assert_eq!(
        wire_api_from_str("bedrock-converse-stream"),
        Some(WireApi::BedrockConverseStream)
    );

    assert_eq!(wire_api_from_str("mistral-conversations"), None);
    assert_eq!(wire_api_from_str("pi-messages"), None);
    assert_eq!(wire_api_from_str("something-nobody-wrote"), None);

    for api in [
        WireApi::AnthropicMessages,
        WireApi::OpenaiCompletions,
        WireApi::OpenaiResponses,
        WireApi::GoogleGenerativeAi,
        WireApi::GoogleVertex,
        WireApi::BedrockConverseStream,
    ] {
        assert_eq!(
            wire_api_from_str(micro_models::wire_api_name(api)),
            Some(api),
            "{api:?} does not round-trip"
        );
    }
}

#[test]
fn a_model_is_read_from_what_the_extension_itself_registered() {
    let model = model_from_json(&json!({
        "id": "claude-sonnet-4-5",
        "provider": "custom-anthropic",
        "baseUrl": "https://api.anthropic.com",
        "maxTokens": 64000,
        "reasoning": true,
        "thinkingLevel": "high",
        "headers": { "anthropic-beta": "fine-grained-tool-streaming-2025-05-14" },
    }));

    assert_eq!(model.id, "claude-sonnet-4-5");
    assert_eq!(model.provider, "custom-anthropic");
    assert_eq!(model.base_url, "https://api.anthropic.com");
    assert_eq!(model.max_tokens, 64000);
    assert!(model.reasoning);
    assert_eq!(model.thinking, micro_types::ThinkingLevel::High);
    assert_eq!(
        model.headers.get("anthropic-beta").map(String::as_str),
        Some("fine-grained-tool-streaming-2025-05-14")
    );

    let bare =
        model_from_json(&json!({ "id": "m", "provider": "p", "baseUrl": "https://example.test" }));
    assert_eq!(bare.thinking, micro_types::ThinkingLevel::Off);
    assert!(!bare.reasoning);
    assert_eq!(
        bare.max_tokens, 4096,
        "a sane default when the extension left it out"
    );
}

#[test]
fn a_context_carries_its_messages_and_tools_through_intact() {
    let context = context_from_json(&json!({
        "systemPrompt": "be brief",
        "messages": [
            { "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 },
            {
                "role": "toolResult",
                "toolCallId": "call_1",
                "toolName": "read",
                "content": [{ "type": "text", "text": "contents" }],
                "isError": false,
                "timestamp": 2,
            },
        ],
        "tools": [
            { "name": "read", "description": "read a file", "parameters": { "type": "object" } },
        ],
        "cacheKey": "conversation-1",
    }));

    assert_eq!(context.system_prompt.as_deref(), Some("be brief"));
    assert_eq!(context.messages.len(), 2);
    assert!(matches!(
        context.messages[0],
        micro_types::Message::User { .. }
    ));
    assert!(matches!(
        context.messages[1],
        micro_types::Message::ToolResult { .. }
    ));
    assert_eq!(context.tools.len(), 1);
    assert_eq!(context.tools[0].name, "read");
    assert_eq!(context.cache_key.as_deref(), Some("conversation-1"));
}

/// [`drain_provider_stream`] turns micro's own `StreamEvent`s into pi-ai's
/// `AssistantMessageEvent` shape.
#[tokio::test]
async fn provider_events_translate_into_pi_ais_assistant_message_event_shape() {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(micro_types::StreamEvent::Start).unwrap();
    sender
        .send(micro_types::StreamEvent::TextStart { index: 0 })
        .unwrap();
    sender
        .send(micro_types::StreamEvent::TextDelta {
            index: 0,
            delta: "Hi".into(),
        })
        .unwrap();
    sender
        .send(micro_types::StreamEvent::TextEnd {
            index: 0,
            text: "Hi there".into(),
        })
        .unwrap();
    sender
        .send(micro_types::StreamEvent::Done {
            message: micro_types::AssistantMessage {
                charged: None,
                content: vec![micro_types::ContentBlock::text("Hi there")],
                provider: "custom-anthropic".into(),
                model: "claude-sonnet-4-5".into(),
                usage: micro_types::Usage {
                    input: 10,
                    output: 4,
                    cache_read: 0,
                    cache_write: 0,
                },
                stop_reason: micro_types::StopReason::Stop,
                error: None,
                timestamp: 12345,
            },
        })
        .unwrap();
    drop(sender);

    let events = drain_provider_stream(receiver).await;

    assert_eq!(events.len(), 5);
    assert_eq!(events[0]["type"], "start");
    assert_eq!(events[1]["type"], "text_start");
    assert_eq!(events[1]["contentIndex"], 0);
    assert_eq!(events[2]["type"], "text_delta");
    assert_eq!(events[2]["delta"], "Hi");
    assert_eq!(
        events[2]["partial"]["content"][0]["text"], "Hi",
        "accumulated so far, not just this delta"
    );
    assert_eq!(events[3]["type"], "text_end");
    assert_eq!(events[3]["content"], "Hi there");
    assert_eq!(events[4]["type"], "done");
    assert_eq!(events[4]["message"]["content"][0]["text"], "Hi there");
    assert_eq!(events[4]["message"]["stopReason"], "stop");
    assert_eq!(events[4]["message"]["usage"]["input"], 10);
}

#[tokio::test]
async fn a_stream_error_is_translated_with_whatever_arrived_before_it() {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    sender.send(micro_types::StreamEvent::Start).unwrap();
    sender
        .send(micro_types::StreamEvent::TextStart { index: 0 })
        .unwrap();
    sender
        .send(micro_types::StreamEvent::TextDelta {
            index: 0,
            delta: "partial".into(),
        })
        .unwrap();
    sender
        .send(micro_types::StreamEvent::Error {
            message: "connection reset".into(),
        })
        .unwrap();
    drop(sender);

    let events = drain_provider_stream(receiver).await;

    let last = events.last().unwrap();
    assert_eq!(last["type"], "error");
    assert_eq!(last["error"]["errorMessage"], "connection reset");
    assert_eq!(
        last["error"]["content"][0]["text"], "partial",
        "what streamed in before the failure is kept"
    );
}

#[tokio::test]
async fn provider_stream_names_what_it_is_missing_rather_than_guessing() {
    let no_api = provider_stream(&json!({})).await;
    assert!(no_api["error"]
        .as_str()
        .unwrap()
        .contains("needs an api id"));

    let unknown_api = provider_stream(&json!({ "api": "mistral-conversations" })).await;
    assert!(
        unknown_api["error"]
            .as_str()
            .unwrap()
            .contains("mistral-conversations"),
        "{unknown_api}"
    );

    let no_model = provider_stream(&json!({ "api": "anthropic-messages" })).await;
    assert!(no_model["error"]
        .as_str()
        .unwrap()
        .contains("needs a model"));

    let no_api_key = provider_stream(&json!({
        "api": "anthropic-messages",
        "model": { "id": "claude-sonnet-4-5", "provider": "custom-anthropic", "baseUrl": "https://api.anthropic.com" },
    }))
    .await;
    assert!(no_api_key["error"].as_str().unwrap().contains("apiKey"));
}

#[test]
fn model_catalog_answers_from_the_real_bundled_catalog() {
    let everything = model_catalog(&json!({}));
    let providers: Vec<&str> = everything["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(providers.contains(&"anthropic"), "{providers:?}");
    assert!(!everything["models"].as_array().unwrap().is_empty());

    let anthropic_only = model_catalog(&json!({ "provider": "anthropic" }));
    let models = anthropic_only["models"].as_array().unwrap();
    assert!(!models.is_empty());
    assert!(models.iter().all(|m| m["provider"] == "anthropic"));
    assert!(
        models.iter().any(|m| m["id"] == "claude-opus-5"),
        "{models:?}"
    );
    assert_eq!(models[0]["api"], "anthropic-messages");
    assert!(models[0]["cost"]["input"].as_f64().is_some());

    let unknown_provider = model_catalog(&json!({ "provider": "not-a-real-provider" }));
    assert!(unknown_provider["models"].as_array().unwrap().is_empty());
    assert!(
        unknown_provider["providers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "anthropic"),
        "providers list is unaffected by an unknown filter"
    );
}

/// A message survives being written out for an extension and read back from what it answers.
#[test]
fn a_message_round_trips_through_the_extension_json() {
    let messages = vec![
        micro_types::Message::User {
            content: vec![micro_types::ContentBlock::text("hello")],
            timestamp: 10,
        },
        micro_types::Message::Assistant(micro_types::AssistantMessage {
            charged: None,
            content: vec![
                micro_types::ContentBlock::text("thinking about it"),
                micro_types::ContentBlock::ToolCall {
                    id: "call_1".into(),
                    name: "read".into(),
                    arguments: json!({ "path": "a.txt" }),
                    signature: None,
                },
            ],
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
            usage: micro_types::Usage {
                input: 4,
                output: 2,
                cache_read: 0,
                cache_write: 0,
            },
            stop_reason: micro_types::StopReason::ToolUse,
            error: None,
            timestamp: 11,
        }),
        micro_types::Message::ToolResult {
            tool_call_id: "call_1".into(),
            tool_name: "read".into(),
            content: vec![micro_types::ContentBlock::text("contents of a.txt")],
            is_error: false,
            timestamp: 12,
            nested_calls: None,
            usage: None,
        },
    ];

    for message in &messages {
        let json = message_json(message);
        let parsed = message_from_json(&json).expect("a message an extension wrote back parses");
        assert_eq!(&parsed, message, "{json}");
    }
}

#[test]
fn redacted_thinking_round_trips_through_the_extension_json() {
    let block = micro_types::ContentBlock::RedactedThinking {
        data: "opaque-token".into(),
    };
    let json = crate::remote::events::content_json(&block);
    assert_eq!(json["redacted"], true);
    assert_eq!(micro_extensions::content_from_json(&json), Some(block));
}
