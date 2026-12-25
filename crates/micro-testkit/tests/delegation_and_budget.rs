//! Integration tests for delegation concurrency/lifecycle, async stream pacing, charged turns,
//! non-delegation tool cost budgeting, custom summarizer preservation, and nested tool termination.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use async_trait::async_trait;
use micro_agent::Agent;
use micro_agent::Budget;
use micro_agent::ChildReceipt;
use micro_agent::ChildSession;
use micro_agent::ChildSessionHost;
use micro_agent::Hooks;
use micro_agent::SubagentTool;
use micro_agent::ToolDecision;
use micro_context::CompactionConfig;
use micro_context::Summary;
use micro_models::ModelCost;
use micro_testkit::run_agent;
use micro_testkit::FakeProvider;
use micro_testkit::Turn;
use micro_tools::Tool;
use micro_tools::ToolContext;
use micro_tools::ToolOutput;
use micro_types::AgentEvent;
use micro_types::ChildAgentActivity;
use micro_types::ChildAgentStatus;
use micro_types::CompactionCost;
use micro_types::Message;
use micro_types::Model;
use micro_types::ModelPricing;
use micro_types::ThinkingLevel;
use micro_types::ToolDefinition;
use micro_types::Usage;
use serde_json::json;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

fn model() -> Model {
    Model {
        id: "test-model".into(),
        provider: "fake".into(),
        base_url: "https://example.invalid".into(),
        max_tokens: 1024,
        thinking: ThinkingLevel::Off,
        reasoning: Default::default(),
        compat: Default::default(),
        headers: Default::default(),
    }
}

fn zero_rates() -> ModelCost {
    ModelCost {
        input: 0.0,
        output: 0.0,
        cache_read: 0.0,
        cache_write: 0.0,
        tiers: Vec::new(),
    }
}

struct TestChildHost {
    events: Arc<Mutex<Vec<Vec<AgentEvent>>>>,
    initial_steering: Option<Message>,
}

impl TestChildHost {
    fn new() -> Self {
        Self {
            events: Arc::new(Mutex::new(Vec::new())),
            initial_steering: None,
        }
    }

    fn with_follow_up_input(mut self, message: Message) -> Self {
        self.initial_steering = Some(message);
        self
    }

    fn captured_events(&self) -> Vec<Vec<AgentEvent>> {
        self.events.lock().unwrap().clone()
    }
}

#[async_trait]
impl ChildSessionHost for TestChildHost {
    async fn open(
        &self,
        call_id: &str,
        task: &str,
        _model: &Model,
    ) -> Result<ChildSession, String> {
        let (rec_tx, mut rec_rx) = mpsc::unbounded_channel();
        let (evt_tx, mut evt_rx) = mpsc::unbounded_channel();
        let (_stop_tx, stop_rx) = oneshot::channel();
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        let (persisted_tx, persisted_rx) = oneshot::channel();

        if let Some(msg) = &self.initial_steering {
            let _ = input_tx.send(msg.clone());
        }
        drop(input_tx);

        let all_events = Arc::clone(&self.events);
        tokio::spawn(async move {
            let mut collected = Vec::new();
            while let Some(event) = evt_rx.recv().await {
                collected.push(event);
            }
            all_events.lock().unwrap().push(collected);
        });
        tokio::spawn(async move {
            while rec_rx.recv().await.is_some() {}
            let _ = persisted_tx.send(Ok(ChildReceipt {
                usage: Usage::default(),
                cost: None,
            }));
        });

        Ok(ChildSession {
            activity: ChildAgentActivity {
                session_id: format!("session-{call_id}"),
                parent_session_id: "parent-session".into(),
                tool_call_id: call_id.to_string(),
                task: task.to_string(),
                model: "test-model".into(),
                thinking: None,
                provider: "fake".into(),
                started_at: 0,
                finished_at: None,
                status: ChildAgentStatus::Running,
                error: None,
            },
            recorder: rec_tx,
            events: evt_tx,
            stop: stop_rx,
            input: input_rx,
            persisted: persisted_rx,
        })
    }
}

#[tokio::test]
async fn parallel_subagents_under_budget_run_concurrently() {
    // Two child turns paced at 40ms per event (Start + TextStart + TextDelta + TextEnd + Done = 5 events -> ~200ms each).
    // If serialized, 2 children would take >= 400ms; running concurrently they finish in ~200-260ms.
    let pacing = Duration::from_millis(40);
    let provider = FakeProvider::builder()
        .turn(
            Turn::new()
                .with_tool_call("c1", "subagent", json!({ "task": "task one" }))
                .with_tool_call("c2", "subagent", json!({ "task": "task two" })),
        )
        .turn(Turn::text("child one").with_pacing(pacing))
        .turn(Turn::text("child two").with_pacing(pacing))
        .turn(Turn::text("parent done"))
        .build();

    let host = Arc::new(TestChildHost::new());
    let mut agent = Agent::new(
        Arc::new(provider.clone()),
        vec![Arc::new(SubagentTool)],
        model(),
        "test-key",
    )
    .with_child_sessions(host)
    .with_budget(Budget::new(10.0, zero_rates()));

    let started = Instant::now();
    let (_, log) = run_agent(&mut agent, Message::user("delegate two")).await;
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_millis(360),
        "expected parallel subagents under budget to overlap, took {elapsed:?}"
    );
    assert_eq!(log.tool_ends().len(), 2);
}

#[tokio::test]
async fn delegated_session_emits_single_agent_start_and_end_cycle() {
    let provider = FakeProvider::builder()
        .turn(Turn::new().with_tool_call("c1", "subagent", json!({ "task": "initial" })))
        .turn(Turn::text("child first"))
        .turn(Turn::text("child second"))
        .turn(Turn::text("parent done"))
        .build();

    let host = Arc::new(TestChildHost::new().with_follow_up_input(Message::user("steer child")));
    let mut agent = Agent::new(
        Arc::new(provider),
        vec![Arc::new(SubagentTool)],
        model(),
        "test-key",
    )
    .with_child_sessions(Arc::clone(&host) as Arc<dyn ChildSessionHost>);

    let _ = run_agent(&mut agent, Message::user("go")).await;
    // Allow background event collector task to drain.
    tokio::time::sleep(Duration::from_millis(30)).await;

    let captured = host.captured_events();
    assert_eq!(captured.len(), 1);
    let starts = captured[0]
        .iter()
        .filter(|e| matches!(e, AgentEvent::AgentStart))
        .count();
    let ends = captured[0]
        .iter()
        .filter(|e| matches!(e, AgentEvent::AgentEnd { .. }))
        .count();
    assert_eq!(starts, 1, "delegated child must emit AgentStart once");
    assert_eq!(ends, 1, "delegated child must emit AgentEnd once");
}

#[tokio::test]
async fn charged_turn_stops_budget_and_emits_say_stopped_before_turn_end() {
    let provider = FakeProvider::builder()
        .turn(Turn::text("expensive").with_charged(0.25))
        .turn(Turn::text("should not run"))
        .build();

    let mut agent = Agent::new(Arc::new(provider.clone()), vec![], model(), "test-key")
        .with_budget(Budget::new(0.10, zero_rates()));

    let (_, log) = run_agent(&mut agent, Message::user("hello")).await;

    assert_eq!(provider.call_count(), 1);
    let names = log.names();
    let turn_end_idx = names
        .iter()
        .position(|n| *n == "TurnEnd")
        .expect("TurnEnd emitted");
    // The budget-stop assistant message must be emitted before TurnEnd.
    let stop_msg_end_idx = log
        .events()
        .iter()
        .rposition(|event| match event {
            AgentEvent::MessageEnd {
                message: Message::Assistant(assistant),
            } => assistant
                .error
                .as_deref()
                .is_some_and(|e| e.contains("budget")),
            _ => false,
        })
        .expect("budget stop message emitted");
    assert!(
        stop_msg_end_idx < turn_end_idx,
        "say_stopped must be emitted before TurnEnd: {names:?}"
    );
}

struct CostlyTool;

#[async_trait]
impl Tool for CostlyTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "costly".into(),
            description: "charges money".into(),
            parameters: json!({ "type": "object" }),
            constrained_sampling: None,
        }
    }

    async fn execute(&self, _: &Value) -> Result<String, String> {
        Ok("ok".into())
    }

    async fn call(&self, _: &Value, _: &ToolContext<'_>) -> ToolOutput {
        ToolOutput {
            cost: Some(0.50),
            ..ToolOutput::text("billed")
        }
    }
}

#[tokio::test]
async fn non_delegation_tool_cost_is_charged_to_budget() {
    let provider = FakeProvider::builder()
        .turn(Turn::new().with_tool_call("t1", "costly", json!({})))
        .turn(Turn::text("should not run after tool exceeded budget"))
        .build();

    let mut agent = Agent::new(
        Arc::new(provider.clone()),
        vec![Arc::new(CostlyTool)],
        model(),
        "test-key",
    )
    .with_budget(Budget::new(0.10, zero_rates()));

    let (_, log) = run_agent(&mut agent, Message::user("run costly tool")).await;
    assert_eq!(
        provider.call_count(),
        1,
        "stopped after costly tool blew budget"
    );
    let has_stop = log.assistant_message_ends().iter().any(|a| {
        a.error
            .as_deref()
            .is_some_and(|e| e.contains("$0.5000 of its $0.1000 budget"))
    });
    assert!(has_stop, "expected budget stop message");
}

struct CountingSummarizer {
    calls: Arc<AtomicUsize>,
    pricing: ModelPricing,
}

#[async_trait]
impl micro_context::Summarizer for CountingSummarizer {
    async fn summarize(
        &self,
        _messages: &[Message],
        _instructions: Option<&str>,
    ) -> micro_context::Result<Summary> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(Summary {
            text: "compact summary".into(),
            cost: CompactionCost {
                provider: "custom".into(),
                model: "cheap".into(),
                pricing: Some(self.pricing.clone()),
                usage: Usage {
                    input: 1_000_000,
                    output: 0,
                    cache_read: 0,
                    cache_write: 0,
                },
                charged: None,
            },
        })
    }
}

#[tokio::test]
async fn custom_summarizer_survives_builder_order_and_compaction_uses_its_pricing() {
    let calls = Arc::new(AtomicUsize::new(0));
    let summarizer = Arc::new(CountingSummarizer {
        calls: Arc::clone(&calls),
        pricing: ModelPricing {
            input: 2.0,
            output: 0.0,
            cache_read: 0.0,
            cache_write: 0.0,
            tiers: Vec::new(),
        },
    });

    let provider = FakeProvider::builder()
        .turn(Turn::text("after compaction"))
        .build();

    // Intentionally install `.with_summarizer(...)` BEFORE other builder setters!
    let mut agent = Agent::new(Arc::new(provider), vec![], model(), "test-key")
        .with_summarizer(summarizer)
        .with_context_window(8_192)
        .with_model_cost(zero_rates())
        .with_budget(Budget::new(1.0, zero_rates()))
        .with_cache_key("conv-1")
        .with_compaction(CompactionConfig::default())
        .with_history(vec![
            Message::user("first ".repeat(200)),
            Message::user("second ".repeat(200)),
            Message::user("third ".repeat(200)),
        ]);

    let summary = agent.compact_now().await.expect("compaction succeeds");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "custom summarizer was preserved"
    );
    assert!(matches!(summary, Message::User { .. }));

    // Compaction cost at summarizer's pricing ($2.0/M * 1M input = $2.0) exceeded $1.0 budget,
    // even though primary model's `budget.cost` is $0.0!
    let (_, log) = run_agent(&mut agent, Message::user("next")).await;
    let has_stop = log.assistant_message_ends().iter().any(|a| {
        a.error
            .as_deref()
            .is_some_and(|e| e.contains("$2.0000 of its $1.0000 budget"))
    });
    assert!(
        has_stop,
        "compaction should be billed at compacted.cost.pricing"
    );
}

struct CallerTool;

#[async_trait]
impl Tool for CallerTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "caller".into(),
            description: "calls inner".into(),
            parameters: json!({ "type": "object" }),
            constrained_sampling: None,
        }
    }

    async fn execute(&self, _: &Value) -> Result<String, String> {
        Ok("ok".into())
    }

    async fn call(&self, _: &Value, ctx: &ToolContext<'_>) -> ToolOutput {
        let outcome = ctx.tools().unwrap().call("inner", json!({})).await;
        outcome.output
    }
}

struct InnerTool {
    ran: Arc<AtomicBool>,
}

#[async_trait]
impl Tool for InnerTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "inner".into(),
            description: "must not run when terminated".into(),
            parameters: json!({ "type": "object" }),
            constrained_sampling: None,
        }
    }

    async fn execute(&self, _: &Value) -> Result<String, String> {
        self.ran.store(true, Ordering::SeqCst);
        Ok("should not execute".into())
    }
}

struct TerminateInnerHooks;

#[async_trait]
impl Hooks for TerminateInnerHooks {
    async fn before_tool(&self, _id: &str, name: &str, _arguments: &Value) -> ToolDecision {
        if name == "inner" {
            ToolDecision::Terminate("blocked by policy".into())
        } else {
            ToolDecision::Proceed
        }
    }
}

#[tokio::test]
async fn nested_tool_call_does_not_execute_on_terminate_decision() {
    let ran = Arc::new(AtomicBool::new(false));
    let provider = FakeProvider::builder()
        .turn(Turn::new().with_tool_call("c1", "caller", json!({})))
        .turn(Turn::text("done"))
        .build();

    let mut agent = Agent::new(
        Arc::new(provider),
        vec![
            Arc::new(CallerTool),
            Arc::new(InnerTool {
                ran: Arc::clone(&ran),
            }),
        ],
        model(),
        "test-key",
    )
    .with_hooks(Arc::new(TerminateInnerHooks));

    let (_, log) = run_agent(&mut agent, Message::user("invoke caller")).await;
    assert!(
        !ran.load(Ordering::SeqCst),
        "NestedScope must NOT execute tool on ToolDecision::Terminate"
    );
    assert!(
        log.tool_ends()
            .iter()
            .any(|(_, name, output, is_error)| *name == "caller"
                && *is_error
                && output.contains("blocked by policy")),
        "expected caller to receive policy termination error"
    );
}
