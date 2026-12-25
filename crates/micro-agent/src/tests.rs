use super::*;
use crate::retry::backoff_ms;
use crate::retry::MAX_RETRY_DELAY_MS;
use micro_types::ToolDefinition;

#[derive(Clone)]
struct RecordingProvider {
    name: &'static str,
    calls: Arc<std::sync::Mutex<Vec<(Model, String)>>>,
}

impl RecordingProvider {
    fn new(name: &'static str) -> Self {
        RecordingProvider {
            name,
            calls: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    fn calls(&self) -> Vec<(Model, String)> {
        self.calls.lock().expect("calls lock").clone()
    }
}

impl Provider for RecordingProvider {
    fn name(&self) -> &str {
        self.name
    }

    fn stream(
        &self,
        model: Model,
        _context: Context,
        api_key: String,
    ) -> tokio::sync::mpsc::UnboundedReceiver<StreamEvent> {
        self.calls
            .lock()
            .expect("calls lock")
            .push((model.clone(), api_key));
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let _ = sender.send(StreamEvent::Done {
            message: AssistantMessage {
                charged: None,
                content: vec![ContentBlock::text("earlier work")],
                provider: self.name.to_string(),
                model: model.id,
                usage: Usage::default(),
                stop_reason: StopReason::Stop,
                error: None,
                timestamp: 0,
            },
        });
        receiver
    }

    fn payload(&self, _model: &Model, _context: &Context) -> Value {
        Value::Null
    }
}

fn assistant_calling(calls: &[(&str, &str)]) -> Message {
    Message::Assistant(AssistantMessage {
        charged: None,
        content: calls
            .iter()
            .map(|(id, name)| ContentBlock::ToolCall {
                id: (*id).into(),
                name: (*name).into(),
                arguments: serde_json::Value::Null,

                signature: None,
            })
            .collect(),
        provider: "test".into(),
        model: "test".into(),
        usage: Usage::default(),
        stop_reason: StopReason::ToolUse,
        error: None,
        timestamp: 0,
    })
}

fn assistant_text(text: &str) -> Message {
    Message::Assistant(AssistantMessage {
        charged: None,
        content: vec![ContentBlock::text(text)],
        provider: "old".into(),
        model: "old-model".into(),
        usage: Usage::default(),
        stop_reason: StopReason::Stop,
        error: None,
        timestamp: 0,
    })
}

fn answered_ids(messages: &[Message]) -> Vec<&str> {
    messages
        .iter()
        .filter_map(|message| match message {
            Message::ToolResult { tool_call_id, .. } => Some(tool_call_id.as_str()),
            _ => None,
        })
        .collect()
}

struct NamedTool(&'static str);

#[async_trait::async_trait]
impl Tool for NamedTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.0.to_string(),
            description: String::new(),
            parameters: serde_json::json!({ "type": "object" }),
            constrained_sampling: Default::default(),
        }
    }

    fn namespace(&self) -> Option<micro_types::ToolNamespace> {
        self.0
            .rsplit_once("__")
            .map(|(name, _)| micro_types::ToolNamespace {
                name: name.to_string(),
                description: None,
                instructions: None,
            })
    }

    async fn execute(&self, _arguments: &serde_json::Value) -> Result<String, String> {
        Ok(String::new())
    }
}

/// A tool the conversation found before it was resumed is called once its server is back,
/// whatever narrowed the agent's own tools.
#[tokio::test]
async fn a_call_waits_for_the_server_its_tool_comes_from() {
    let arrivals = micro_tools::Arrivals::default();
    let expected = arrivals.expect("mcp__docs");
    let agent = Agent::new(
        Arc::new(NoProvider),
        vec![Arc::new(NamedTool("read"))],
        Model::anthropic("test-model"),
        "test-key",
    )
    .with_offered_tools(Arc::new(std::sync::RwLock::new(Some(vec![
        "read".to_string()
    ]))))
    .with_arrivals(arrivals.clone());

    let delivering = arrivals.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        delivering.add(vec![Arc::new(NamedTool("mcp__docs__look"))]);
        drop(expected);
    });

    assert!(agent.find_tool("mcp__docs__look").is_none());
    assert!(agent.resolve_tool("mcp__docs__look").await.is_some());
    assert!(agent.resolve_tool("mcp__other__look").await.is_none());
}

#[test]
fn updated_direct_tools_replace_initial_definitions_and_calls() {
    let arrivals = micro_tools::Arrivals::default();
    let agent = Agent::new(
        Arc::new(NoProvider),
        vec![Arc::new(NamedTool("mcp__docs__old"))],
        Model::anthropic("test-model"),
        "test-key",
    )
    .with_arrivals(arrivals.clone());

    assert!(agent.find_tool("mcp__docs__old").is_some());
    arrivals.replace_namespace(
        "mcp__docs".into(),
        vec![Arc::new(NamedTool("mcp__docs__new"))],
    );
    assert!(agent.find_tool("mcp__docs__old").is_none());
    assert!(agent.find_tool("mcp__docs__new").is_some());
    assert_eq!(
        agent
            .tool_definitions()
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>(),
        ["mcp__docs__new"]
    );

    arrivals.replace_namespace("mcp__docs".into(), Vec::new());
    assert!(agent.find_tool("mcp__docs__new").is_none());
    assert!(agent.tool_definitions().is_empty());
}

/// A tool whose provider is gone is gone: the model stops being told about it, and it can no
/// longer be found by name either.
#[test]
fn a_removed_tool_is_neither_offered_nor_findable() {
    let mut agent = Agent::new(
        Arc::new(NoProvider),
        vec![
            Arc::new(NamedTool("read")),
            Arc::new(NamedTool("from-an-extension")),
        ],
        Model::anthropic("test-model"),
        "test-key",
    );
    assert_eq!(agent.tool_definitions().len(), 2);

    agent.remove_tools(&["from-an-extension".to_string()]);

    let offered: Vec<String> = agent
        .tool_definitions()
        .into_iter()
        .map(|definition| definition.name)
        .collect();
    assert_eq!(offered, vec!["read".to_string()]);
    assert!(agent.find_tool("from-an-extension").is_none());
    assert!(agent.find_tool("read").is_some());
}

struct NoProvider;

impl Provider for NoProvider {
    fn name(&self) -> &str {
        "none"
    }

    fn stream(
        &self,
        _model: Model,
        _context: Context,
        _api_key: String,
    ) -> tokio::sync::mpsc::UnboundedReceiver<micro_types::StreamEvent> {
        unreachable!("this test never issues a request")
    }

    fn payload(&self, _model: &Model, _context: &Context) -> serde_json::Value {
        serde_json::Value::Null
    }
}

#[test]
fn an_abandoned_call_is_answered_so_the_conversation_stays_valid() {
    let mut messages = vec![Message::user("go"), assistant_calling(&[("a", "bash")])];

    let repairs = answer_abandoned_calls(&mut messages);

    assert_eq!(repairs.len(), 1);
    assert_eq!(answered_ids(&messages), vec!["a"]);
    assert!(matches!(
        messages.last(),
        Some(Message::ToolResult { is_error: true, .. })
    ));
}

#[test]
fn a_partly_answered_turn_only_gains_the_missing_results() {
    let mut messages = vec![
        Message::user("go"),
        assistant_calling(&[("a", "read"), ("b", "bash")]),
        Message::tool_result("a", "read", "contents", false),
    ];

    let repairs = answer_abandoned_calls(&mut messages);

    assert_eq!(repairs.len(), 1);
    assert_eq!(answered_ids(&messages), vec!["a", "b"]);
}

#[test]
fn a_fully_answered_conversation_is_left_alone() {
    let mut messages = vec![
        Message::user("go"),
        assistant_calling(&[("a", "read")]),
        Message::tool_result("a", "read", "contents", false),
    ];
    let before = messages.clone();

    assert!(answer_abandoned_calls(&mut messages).is_empty());
    assert_eq!(messages, before);
}

#[test]
fn results_are_inserted_next_to_the_call_they_answer() {
    let mut messages = vec![
        assistant_calling(&[("a", "bash")]),
        Message::user("never mind, do this instead"),
        assistant_calling(&[("b", "read")]),
        Message::tool_result("b", "read", "contents", false),
    ];

    answer_abandoned_calls(&mut messages);

    assert!(matches!(messages[1], Message::ToolResult { .. }));
    assert_eq!(answered_ids(&messages), vec!["a", "b"]);
}

#[test]
fn repairing_twice_changes_nothing_the_second_time() {
    let mut messages = vec![Message::user("go"), assistant_calling(&[("a", "bash")])];

    answer_abandoned_calls(&mut messages);
    let once = messages.clone();

    assert!(answer_abandoned_calls(&mut messages).is_empty());
    assert_eq!(messages, once);
}

#[test]
fn transient_statuses_are_retryable() {
    assert_eq!(
        retryable_status(&micro_provider::classify_error(
            "Anthropic returned 429: slow down"
        )),
        Some(429)
    );
    assert_eq!(
        retryable_status(&micro_provider::classify_error(
            "Anthropic returned 503: overloaded"
        )),
        Some(503)
    );
}

#[test]
fn client_errors_and_unparsed_failures_are_not_retryable() {
    assert_eq!(
        retryable_status(&micro_provider::classify_error(
            "Anthropic returned 400: bad request"
        )),
        None
    );
    assert_eq!(
        retryable_status(&micro_provider::classify_error(
            "Anthropic returned 401: no key"
        )),
        None
    );
    assert_eq!(
        retryable_status(&micro_provider::classify_error("connection reset")),
        None
    );
}

#[test]
fn backoff_doubles_and_is_capped() {
    assert_eq!(backoff_ms(1), 1_000);
    assert_eq!(backoff_ms(2), 2_000);
    assert_eq!(backoff_ms(3), 4_000);
    assert_eq!(backoff_ms(20), MAX_RETRY_DELAY_MS);
}

#[test]
fn a_requested_wait_replaces_the_backoff() {
    let asked = "Anthropic returned 429: slow down [retry after 7000ms]";
    assert_eq!(
        retry_delay_ms(1, &micro_provider::classify_error(asked)),
        Some(7_000)
    );
    assert_eq!(
        retry_delay_ms(
            3,
            &micro_provider::classify_error("Anthropic returned 429: slow down")
        ),
        Some(4_000)
    );
}

#[test]
fn a_wait_longer_than_is_worth_it_is_not_retried() {
    let asked = "Anthropic returned 429: slow down [retry after 600000ms]";
    assert_eq!(
        retry_delay_ms(1, &micro_provider::classify_error(asked)),
        None
    );
}

#[test]
fn a_recorded_message_joins_the_conversation_and_the_log() {
    let (recorder, mut written) = tokio::sync::mpsc::unbounded_channel();
    let mut agent = Agent::new(
        Arc::new(micro_provider::Anthropic::new()),
        Vec::new(),
        Model::anthropic("claude-opus-5"),
        "key",
    )
    .with_recorder(recorder);

    agent.record(Message::user("<bash command=\"ls\">a.txt</bash>"));

    assert_eq!(agent.messages().len(), 1);
    assert_eq!(
        written.try_recv().unwrap(),
        Record::Message(agent.messages()[0].clone())
    );
}

fn plain_model(provider: &str, id: &str) -> Model {
    Model {
        id: id.into(),
        provider: provider.into(),
        base_url: "https://example.invalid".into(),
        max_tokens: 1_000,
        thinking: ThinkingLevel::Off,
        reasoning: false,
        compat: Default::default(),
        headers: Default::default(),
    }
}

fn png(width: u32, height: u32) -> String {
    let pixels = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8])
    });
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(pixels)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
}

#[tokio::test]
async fn an_attached_image_is_fitted_to_the_models_limits_as_it_joins() {
    let provider = RecordingProvider::new("acme");
    let small = micro_tools::images::ImageLimits {
        max_width: 50,
        max_height: 50,
        ..Default::default()
    };
    let mut agent = Agent::new(
        Arc::new(provider),
        Vec::new(),
        plain_model("acme", "vision"),
        "key",
    )
    .with_image_limits(ImageLimitTable {
        ordinary: Default::default(),
        models: [("acme/vision".to_string(), small)].into(),
    });

    let (events, _ignored) = tokio::sync::mpsc::unbounded_channel();
    agent
        .run(
            Message::User {
                content: vec![
                    ContentBlock::text("what is this"),
                    ContentBlock::Image {
                        data: png(200, 100),
                        mime_type: "image/png".into(),
                    },
                ],
                timestamp: 0,
            },
            &events,
        )
        .await;

    let Message::User { content, .. } = &agent.messages()[0] else {
        panic!("the prompt comes first");
    };
    let ContentBlock::Image { data, .. } = &content[1] else {
        panic!("the image is kept");
    };
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data).unwrap();
    let fitted = image::load_from_memory(&bytes).unwrap();
    assert_eq!((fitted.width(), fitted.height()), (50, 25));
    assert!(content[2].as_text().contains("original 200x100"));
}

fn warm_request(
    provider: &RecordingProvider,
    recorder: UnboundedSender<Record>,
) -> warming::WarmRequest {
    warming::WarmRequest {
        provider: Arc::new(provider.clone()),
        model: plain_model("anthropic", "claude"),
        context: Context::default(),
        api_key: "key".into(),
        turn: 3,
        usage: Usage {
            input: 200_000,
            ..Usage::default()
        },
        cost: ModelCost {
            input: 3.0,
            output: 15.0,
            cache_read: 0.3,
            cache_write: 3.75,
            ..ModelCost::default()
        },
        recorder: Some(recorder),
        hooks: None,
    }
}

fn short_lived(mode: CacheWarmingMode) -> CacheWarming {
    CacheWarming {
        mode,
        lifetimes: [("anthropic".to_string(), Duration::from_secs(11))].into(),
    }
}

#[tokio::test]
async fn a_cache_is_kept_warm_while_the_run_is_going_and_not_after() {
    let provider = RecordingProvider::new("anthropic");
    let (recorder, mut recorded) = tokio::sync::mpsc::unbounded_channel();
    let mut warmer = warming::Warmer::default();
    let running = warmer.run_started();
    warmer.start(
        &short_lived(CacheWarmingMode::Streaming),
        warm_request(&provider, recorder),
    );

    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let calls = provider.calls();
    assert_eq!(calls.len(), 1, "one refresh before the cache expired");
    assert_eq!(calls[0].0.max_tokens, 1);
    assert!(matches!(
        recorded.try_recv(),
        Ok(Record::Event {
            event: LedgerEvent::CacheWarm { turn: 3, .. },
            ..
        })
    ));

    drop(running);
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(
        provider.calls().len(),
        1,
        "nothing is warmed once the run is over"
    );
    assert!(!warmer.is_running());
}

#[tokio::test]
async fn warming_that_is_off_sends_nothing() {
    let provider = RecordingProvider::new("anthropic");
    let (recorder, _recorded) = tokio::sync::mpsc::unbounded_channel();
    let mut warmer = warming::Warmer::default();
    let _running = warmer.run_started();
    warmer.start(
        &short_lived(CacheWarmingMode::Off),
        warm_request(&provider, recorder),
    );
    assert!(!warmer.is_running());
}

/// What a user message says.
fn said(message: &Message) -> String {
    match message {
        Message::User { content, .. } => text_of(content),
        _ => String::new(),
    }
}

/// A section whose text the test sets.
struct Servers(Arc<std::sync::Mutex<Option<String>>>);

impl LiveSection for Servers {
    fn name(&self) -> &str {
        "mcp_servers"
    }

    fn render(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn a_changed_section_joins_the_conversation_and_the_system_prompt_stays() {
    let now = Arc::new(std::sync::Mutex::new(Some("- mcp__docs".to_string())));
    let mut agent = Agent::new(
        Arc::new(RecordingProvider::new("anthropic")),
        Vec::new(),
        plain_model("anthropic", "claude"),
        "key",
    )
    .with_system_prompt("prompt\n\n- mcp__docs")
    .with_live_section(
        Arc::new(Servers(Arc::clone(&now))),
        Some("- mcp__docs".to_string()),
    );
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();

    agent.run(Message::user("first"), &events).await;
    assert_eq!(agent.messages().len(), 2, "nothing changed yet");

    *now.lock().unwrap() = Some("- mcp__docs: Search the docs".to_string());
    agent.run(Message::user("second"), &events).await;
    let update = said(&agent.messages()[2]);
    assert_eq!(
        micro_types::read_section_update(&update).and_then(|update| update.body),
        Some("- mcp__docs: Search the docs".to_string())
    );
    assert_eq!(said(&agent.messages()[3]), "second");
    assert_eq!(
        agent.prefix().system_prompt(),
        Some("prompt\n\n- mcp__docs")
    );

    agent.run(Message::user("third"), &events).await;
    assert_eq!(agent.messages().len(), 7, "the update is said once");

    *now.lock().unwrap() = None;
    agent.run(Message::user("fourth"), &events).await;
    let update = said(&agent.messages()[7]);
    assert_eq!(
        micro_types::read_section_update(&update).map(|update| update.body),
        Some(None)
    );
}

struct Refusing;

#[async_trait::async_trait]
impl Hooks for Refusing {
    async fn cache_warming_decision(&self, decision: &WarmingDecision) -> Option<WarmingAction> {
        assert!(decision.warm, "micro would have warmed: {decision:?}");
        Some(WarmingAction::Stop)
    }
}

#[tokio::test]
async fn a_refresh_is_announced_and_the_status_follows_it() {
    let provider = RecordingProvider::new("anthropic");
    let (recorder, _recorded) = tokio::sync::mpsc::unbounded_channel();
    let mut warmer = warming::Warmer::default();
    let watch = warmer.watch();
    let notices = Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = Arc::clone(&notices);
    watch.on_warmed(move |notice| heard.lock().unwrap().push(notice));
    let _running = warmer.run_started();
    warmer.start(
        &short_lived(CacheWarmingMode::Streaming),
        warm_request(&provider, recorder),
    );

    tokio::time::sleep(Duration::from_millis(100)).await;
    let status = watch.status();
    assert_eq!(status.state, WarmingState::Scheduled);
    let line = format_warming_status(&status, std::time::SystemTime::now());
    assert!(line.starts_with("Decision in 1s ("), "{line}");
    assert!(line.ends_with("-> warm)"), "{line}");

    tokio::time::sleep(Duration::from_millis(1_400)).await;
    let notices = notices.lock().unwrap().clone();
    assert_eq!(notices.len(), 1);
    assert!(!notices[0].extension_override);

    warmer.stop("model changed");
    assert_eq!(
        format_warming_status(&watch.status(), std::time::SystemTime::now()),
        "Inactive (model changed)"
    );
}

#[tokio::test]
async fn an_extension_can_stop_a_refresh_micro_would_send() {
    let provider = RecordingProvider::new("anthropic");
    let (recorder, _recorded) = tokio::sync::mpsc::unbounded_channel();
    let mut warmer = warming::Warmer::default();
    let _running = warmer.run_started();
    let mut request = warm_request(&provider, recorder);
    request.hooks = Some(Arc::new(Refusing));
    warmer.start(&short_lived(CacheWarmingMode::Streaming), request);

    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(provider.calls().is_empty(), "the extension stopped it");
    let status = warmer.watch().status();
    assert_eq!(status.state, WarmingState::Inactive);
    assert!(status.extension_override);
    let line = format_warming_status(&status, std::time::SystemTime::now());
    assert!(
        line.starts_with("Stopped (extension override, 100% continuation"),
        "{line}"
    );
}

#[test]
fn warming_that_is_off_says_so() {
    let mut warmer = warming::Warmer::default();
    warmer.set_mode(CacheWarmingMode::Off);
    warmer.stop("a request is in flight");
    assert_eq!(
        format_warming_status(&warmer.watch().status(), std::time::SystemTime::now()),
        "Inactive (cache warming disabled)"
    );
}

#[test]
fn compaction_budgets_follow_the_current_model() {
    let agent = Agent::new(
        Arc::new(NoProvider),
        Vec::new(),
        plain_model("acme", "big-model"),
        "key",
    )
    .with_compaction_budgets(CompactionBudgets {
        ordinary: micro_context::CompactionBudget {
            reserve_tokens: Some(16_384),
            keep_recent_tokens: Some(20_000),
        },
        models: [(
            "acme/big-model".to_string(),
            micro_context::CompactionBudget {
                reserve_tokens: Some(400_000),
                keep_recent_tokens: None,
            },
        )]
        .into(),
    });

    let config = agent.compaction_for_model(CompactionConfig::default());
    assert_eq!(config.trigger_tokens(1_000_000), 600_000);
    assert_eq!(config.keep_recent_tokens(1_000_000), 20_000);
}

#[tokio::test]
async fn setting_the_model_or_reasoning_level_tells_the_selection_watch() {
    let reasoning_model = Model {
        reasoning: true,
        ..Model::anthropic("thinker").with_thinking(ThinkingLevel::High)
    };
    let plain_model = Model {
        reasoning: false,
        ..Model::anthropic("plain").with_thinking(ThinkingLevel::High)
    };
    let (watch, mut watched) = tokio::sync::mpsc::unbounded_channel();
    let mut agent = Agent::new(
        Arc::new(RecordingProvider::new("anthropic")),
        Vec::new(),
        reasoning_model.clone(),
        "key",
    )
    .with_selection_watch(watch);

    agent.set_thinking(ThinkingLevel::Low);
    assert_eq!(
        watched.try_recv().unwrap(),
        SelectionChange::Thinking {
            level: ThinkingLevel::Low
        }
    );

    agent.set_model(ModelSwap {
        provider: Arc::new(RecordingProvider::new("anthropic")),
        model: plain_model.clone(),
        api_key: "key".into(),
        context_window: 32_000,
        cost: ModelCost::default(),
        name: "Plain".into(),
        source: ModelSource::Cycle,
    });
    assert_eq!(
        watched.try_recv().unwrap(),
        SelectionChange::Model {
            model: plain_model.with_thinking(ThinkingLevel::Off),
            name: "Plain".into(),
            context_window: 32_000,
            source: ModelSource::Cycle,
        }
    );
    assert_eq!(agent.model().thinking, ThinkingLevel::Off);

    agent.set_thinking(ThinkingLevel::High);
    assert_eq!(
        watched.try_recv().unwrap(),
        SelectionChange::Thinking {
            level: ThinkingLevel::Off
        }
    );
    assert!(watched.try_recv().is_err());
}

#[tokio::test]
async fn a_model_swap_replaces_every_model_dependent_part() {
    let old_provider = RecordingProvider::new("old");
    let new_provider = RecordingProvider::new("new");
    let old_cost = ModelCost {
        input: 1.0,
        ..Default::default()
    };
    let new_cost = ModelCost {
        input: 9.0,
        output: 3.0,
        ..Default::default()
    };
    let old_model = Model {
        id: "old-model".into(),
        provider: "old".into(),
        base_url: "https://old.invalid".into(),
        max_tokens: 1_000,
        thinking: ThinkingLevel::Low,
        reasoning: false,
        compat: Default::default(),
        headers: Default::default(),
    };
    let new_model = Model {
        id: "new-model".into(),
        provider: "new".into(),
        base_url: "https://new.invalid".into(),
        max_tokens: 8_000,
        thinking: ThinkingLevel::High,
        reasoning: true,
        compat: Default::default(),
        headers: Default::default(),
    };
    let mut history = Vec::new();
    for index in 0..4 {
        history.push(Message::user(format!("question {index}")));
        history.push(assistant_text(&format!("answer {index}")));
    }

    let (recorder, mut recorded) = tokio::sync::mpsc::unbounded_channel();
    let mut agent = Agent::new(
        Arc::new(old_provider.clone()),
        Vec::new(),
        old_model,
        "old-key",
    )
    .with_history(history)
    .with_context_window(1_000)
    .with_budget(Budget::new(100.0, old_cost))
    .with_recorder(recorder);

    agent.set_model(ModelSwap {
        provider: Arc::new(new_provider.clone()),
        model: new_model.clone(),
        api_key: "new-key".into(),
        context_window: 64_000,
        cost: new_cost.clone(),
        name: "New Model".into(),
        source: ModelSource::Set,
    });

    assert_eq!(agent.provider.name(), "new");
    assert_eq!(agent.model, new_model);
    assert_eq!(agent.api_key.as_str(), "new-key");
    assert_eq!(agent.context_window, 64_000);
    assert_eq!(
        agent.active_budget().map(|budget| budget.cost.clone()),
        Some(new_cost.clone())
    );

    agent.compact_now().await.expect("the new summarizer runs");
    assert!(old_provider.calls().is_empty());
    let calls = new_provider.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0.id, "new-model");
    assert_eq!(calls[0].1, "new-key");
    let compaction = std::iter::from_fn(|| recorded.try_recv().ok())
        .find_map(|record| match record {
            Record::Compacted { cost, .. } => Some(cost),
            _ => None,
        })
        .expect("the compaction was recorded");
    assert_eq!(compaction.pricing, Some(new_cost));
}

#[tokio::test]
async fn a_request_records_the_rates_in_force_when_it_was_sent() {
    let provider = RecordingProvider::new("priced");
    let cost = ModelCost {
        input: 4.0,
        output: 12.0,
        ..Default::default()
    };
    let model = Model {
        id: "priced-model".into(),
        provider: "priced".into(),
        base_url: "https://priced.invalid".into(),
        max_tokens: 1_000,
        thinking: ThinkingLevel::Off,
        reasoning: false,
        compat: Default::default(),
        headers: Default::default(),
    };
    let (recorder, mut recorded) = tokio::sync::mpsc::unbounded_channel();
    let mut agent = Agent::new(Arc::new(provider), Vec::new(), model, "key")
        .with_model_cost(cost.clone())
        .with_recorder(recorder);
    let (events, _received) = tokio::sync::mpsc::unbounded_channel();

    agent.run(Message::user("hello"), &events).await;

    let pricing = std::iter::from_fn(|| recorded.try_recv().ok()).find_map(|record| {
        let Record::Event {
            event: LedgerEvent::TurnRequest { pricing, .. },
            ..
        } = record
        else {
            return None;
        };
        Some(pricing)
    });
    assert_eq!(pricing, Some(Some(cost)));
}

#[test]
fn partial_response_accumulates_deltas_in_order() {
    let mut partial = PartialResponse::default();
    partial.apply(&StreamEvent::TextDelta {
        index: 0,
        delta: "he".into(),
    });
    partial.apply(&StreamEvent::TextDelta {
        index: 0,
        delta: "llo".into(),
    });
    partial.apply(&StreamEvent::ToolCallStart {
        index: 1,
        id: "a".into(),
        name: "read".into(),
    });

    assert_eq!(partial.text, "hello");
    assert_eq!(partial.tool_calls, vec![("a".into(), "read".into())]);
}
