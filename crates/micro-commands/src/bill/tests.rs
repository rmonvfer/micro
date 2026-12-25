use super::model::itemize;
use super::model::message_bytes;
use super::model::spoken_by;
use super::model::Requested;
use super::*;
use crate::testing::Harness;
use micro_models::Catalog;
use micro_models::ModelDef;
use micro_models::RequestCost;
use micro_session::Session;
use micro_types::AssistantMessage;
use micro_types::CompactionCost;
use micro_types::ContentBlock;
use micro_types::EventSource;
use micro_types::LedgerEvent;
use micro_types::Message;
use micro_types::ModelPricing;
use micro_types::PrefixSpan;
use micro_types::StopReason;
use micro_types::ToolDefinition;
use micro_types::Usage;
use std::collections::HashMap;

/// The rates the test model charges, in dollars per million tokens.
const INPUT: f64 = 3.0;
const OUTPUT: f64 = 15.0;
const CACHE_READ: f64 = 0.3;

/// A catalog holding one model, priced.
fn catalog() -> Catalog {
    let model: ModelDef = serde_json::from_value(serde_json::json!({
        "id": "test-model",
        "name": "Test Model",
        "provider": "openai",
        "api": "openai-completions",
        "base_url": "http://127.0.0.1/v1",
        "context_window": 200_000,
        "max_output_tokens": 4_096,
        "cost": { "input": INPUT, "output": OUTPUT, "cache_read": CACHE_READ },
    }))
    .expect("a model the catalog can price");
    Catalog::from_models(vec![model])
}

fn spent(usage: Usage) -> f64 {
    (usage.input as f64 * INPUT
        + usage.output as f64 * OUTPUT
        + usage.cache_read as f64 * CACHE_READ)
        / 1e6
}

fn usage(input: u64, output: u64, cache_read: u64) -> Usage {
    Usage {
        input,
        output,
        cache_read,
        cache_write: 0,
    }
}

/// Record one turn: what the request was built from, what came back, and what it cost.
async fn record_turn(session: &mut Session, turn: u64, reported: Usage) {
    record_turn_with_pricing(session, turn, reported, None).await;
}

async fn record_turn_with_pricing(
    session: &mut Session,
    turn: u64,
    reported: Usage,
    pricing: Option<ModelPricing>,
) {
    let defined = vec![ToolDefinition {
        name: "read".into(),
        description: "read a file".into(),
        parameters: serde_json::json!({}),
        constrained_sampling: None,
    }];
    let tools_blob = session
        .store_blob(&serde_json::to_vec(&defined).unwrap())
        .await
        .unwrap();

    session.append(&Message::user("hello")).await.unwrap();
    session
        .append_event(LedgerEvent::TurnRequest {
            turn,
            provider: "openai".into(),
            model: "test-model".into(),
            pricing,
            prefix_hash: "aa".into(),
            request_hash: "bb".into(),
            request_body_blob: None,
            system_prompt_blob: None,
            tools_blob,
            model_blob: "cc".into(),
            prefix_spans: vec![
                PrefixSpan {
                    source: EventSource::SystemPrompt,
                    bytes: 400,
                    hash: "dd".into(),
                },
                PrefixSpan {
                    source: EventSource::ProjectInstructions,
                    bytes: 100,
                    hash: "ee".into(),
                },
            ],

            message_entry_ids: Vec::new(),
            attempt: 1,
        })
        .await
        .unwrap();
    session
        .append_event(LedgerEvent::TurnUsage {
            charged: None,
            turn,
            usage: reported,
            stop_reason: StopReason::Stop,
            provider: "openai".into(),
            model: "test-model".into(),
        })
        .await
        .unwrap();
    session.append(&answered("done", reported)).await.unwrap();
}

fn answered(text: &str, reported: Usage) -> Message {
    Message::Assistant(AssistantMessage {
        charged: None,
        content: vec![ContentBlock::text(text)],
        provider: "openai".into(),
        model: "test-model".into(),
        usage: reported,
        stop_reason: StopReason::Stop,
        error: None,
        timestamp: 0,
    })
}

#[tokio::test]
async fn a_bill_of_a_recorded_session_adds_up_to_what_was_reported() {
    let harness = Harness::new("bill-adds-up");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let first = usage(1_000, 200, 0);
    let second = usage(500, 100, 1_000);
    record_turn(&mut session, 1, first).await;
    record_turn(&mut session, 2, second).await;
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();

    assert!(billed.from_ledger);
    assert_eq!(billed.turns.len(), 2);
    assert!(billed.unpriced.is_empty(), "{:?}", billed.unpriced);
    assert!((billed.total - (spent(first) + spent(second))).abs() < 1e-12);

    for turn in &billed.turns {
        let shared: f64 = turn.lines.iter().map(|line| line.amount).sum();
        assert!(
            (shared - turn.total()).abs() < 1e-12,
            "turn {} shares add up to {shared}, not {}",
            turn.turn,
            turn.total()
        );
    }
}

#[tokio::test]
async fn keeping_a_cache_warm_is_part_of_the_bill() {
    let harness = Harness::new("bill-cache-warm");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let turn = usage(1_000, 200, 0);
    let warm = usage(0, 1, 1_000);
    record_turn(&mut session, 1, turn).await;
    session
        .append_event(LedgerEvent::CacheWarm {
            charged: None,
            turn: 1,
            usage: warm,
            provider: "openai".into(),
            model: "test-model".into(),
        })
        .await
        .unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    assert!((billed.total - (spent(turn) + spent(warm))).abs() < 1e-12);
}

/// A router bills at the rates of whichever service answered, so what it said it charged is
/// what the request cost, whatever the listed rates make of the usage.
#[tokio::test]
async fn what_the_provider_charged_is_what_a_request_cost() {
    let harness = Harness::new("bill-charged");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let turn = usage(1_000, 200, 0);
    record_turn(&mut session, 1, turn).await;
    session
        .append_event(LedgerEvent::TurnUsage {
            charged: Some(0.75),
            turn: 2,
            usage: usage(2_000, 300, 50_000),
            stop_reason: StopReason::Stop,
            provider: "openai".into(),
            model: "test-model".into(),
        })
        .await
        .unwrap();
    session
        .append_event(LedgerEvent::CacheWarm {
            charged: Some(0.25),
            turn: 2,
            usage: usage(0, 1, 50_000),
            provider: "openai".into(),
            model: "test-model".into(),
        })
        .await
        .unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    assert!((billed.total - (spent(turn) + 0.75 + 0.25)).abs() < 1e-12);
}

#[tokio::test]
async fn recorded_prices_survive_catalog_changes() {
    let harness = Harness::new("bill-recorded-prices");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let pricing = ModelPricing {
        input: 1.25,
        output: 4.5,
        cache_read: 0.25,
        cache_write: 0.0,
        tiers: Vec::new(),
    };
    let turn = usage(1_000, 200, 300);
    record_turn_with_pricing(&mut session, 1, turn, Some(pricing.clone())).await;
    let summary = usage(500, 100, 0);
    session
        .compacted(
            "summary",
            1,
            CompactionCost {
                charged: None,
                usage: summary,
                provider: "openai".into(),
                model: "test-model".into(),
                pricing: Some(pricing.clone()),
            },
        )
        .await
        .unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &Catalog::from_models(Vec::new()), &id)
        .await
        .unwrap();
    let expected = |usage: Usage| {
        (usage.input as f64 * pricing.input
            + usage.output as f64 * pricing.output
            + usage.cache_read as f64 * pricing.cache_read)
            / 1e6
    };
    assert!((billed.total - (expected(turn) + expected(summary))).abs() < 1e-12);
    assert!(billed.unpriced.is_empty());
}

/// A virtual model names itself in the request, priced at nothing, and a physical model
/// answers: the turn is billed at the physical model's rates, to that model.
#[tokio::test]
async fn a_routed_turn_is_billed_to_the_model_that_answered() {
    let harness = Harness::new("bill-routed");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "router/auto")
        .await
        .unwrap();
    let tools_blob = session.store_blob(b"[]").await.unwrap();
    let reported = usage(1_000, 200, 0);
    session.append(&Message::user("route this")).await.unwrap();
    session
        .append_event(LedgerEvent::TurnRequest {
            turn: 1,
            provider: "router".into(),
            model: "auto".into(),
            pricing: Some(ModelPricing::default()),
            prefix_hash: "aa".into(),
            request_hash: "bb".into(),
            request_body_blob: None,
            system_prompt_blob: None,
            tools_blob,
            model_blob: "cc".into(),
            prefix_spans: Vec::new(),
            message_entry_ids: Vec::new(),
            attempt: 1,
        })
        .await
        .unwrap();
    session
        .append_event(LedgerEvent::TurnUsage {
            charged: None,
            turn: 1,
            usage: reported,
            stop_reason: StopReason::Stop,
            provider: "openai".into(),
            model: "test-model".into(),
        })
        .await
        .unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    assert!((billed.total - spent(reported)).abs() < 1e-12);
    assert!(billed.unmetered.is_empty(), "{:?}", billed.unmetered);
    assert_eq!(
        billed.by_model(),
        vec![("openai/test-model".to_string(), spent(reported))]
    );
}

/// What an extension spent on an image or classifier model is part of what the session cost.
#[tokio::test]
async fn model_calls_count_toward_the_session() {
    let harness = Harness::new("bill-model-calls");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let turn = usage(1_000, 200, 0);
    record_turn(&mut session, 1, turn).await;
    session
        .append_event(LedgerEvent::ModelCall {
            operation: "generate_images".into(),
            requested_by: "painter".into(),
            provider: "openrouter".into(),
            model: "acme/painter".into(),
            usage: usage(10, 1_000, 0),
            pricing: Some(ModelPricing {
                input: 0.3,
                output: 30.0,
                ..ModelPricing::default()
            }),
        })
        .await
        .unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    let painted = (10.0 * 0.3 + 1_000.0 * 30.0) / 1e6;
    assert_eq!(billed.model_calls.len(), 1);
    assert!((billed.total - (spent(turn) + painted)).abs() < 1e-12);
    assert!((billed.current_branch_total - billed.total).abs() < 1e-12);
    assert_eq!(billed.by_model()[0].0, "openrouter/acme/painter");
    assert!(billed
        .report()
        .contains("generate_images openrouter/acme/painter (painter)"));
}

/// What a tool said it spent on models, such as a script's classifier calls or a nested
/// extension tool's, counts toward the session.
#[tokio::test]
async fn tool_costs_count_toward_the_session() {
    let harness = Harness::new("bill-tool-costs");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let turn = usage(1_000, 200, 0);
    record_turn(&mut session, 1, turn).await;
    session
        .append_event(LedgerEvent::ToolCost {
            tool_call_id: "call_1".into(),
            tool: "codemode".into(),
            usage: usage(40, 0, 0),
            cost: 0.25,
        })
        .await
        .unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    assert!((billed.total - (spent(turn) + 0.25)).abs() < 1e-12);
    assert_eq!(billed.by_model()[0], ("codemode tool".to_string(), 0.25));
    assert!(billed.report().contains("codemode (call_1)"));
}

#[tokio::test]
async fn abandoned_branch_spend_stays_in_the_total() {
    let harness = Harness::new("bill-branches");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let common = usage(1_000, 100, 0);
    let abandoned = usage(2_000, 100, 0);
    let current = usage(500, 100, 0);
    record_turn(&mut session, 1, common).await;
    let fork = session.tree().entries().last().unwrap().id.clone();
    record_turn(&mut session, 2, abandoned).await;
    session.branch_from(&fork).await.unwrap();
    record_turn(&mut session, 3, current).await;
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    assert!((billed.total - (spent(common) + spent(abandoned) + spent(current))).abs() < 1e-12);
    assert!((billed.current_branch_total - (spent(common) + spent(current))).abs() < 1e-12);
    assert!(!billed.turns[1].on_current_branch);
}

/// Every source that put bytes into a turn earns a line of its own, including the tool the turn
/// was merely offered.
#[tokio::test]
async fn a_bill_names_every_source_that_contributed() {
    let harness = Harness::new("bill-sources");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    record_turn(&mut session, 1, usage(1_000, 200, 0)).await;
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    let named = |wanted: EventSource| {
        billed.turns[0]
            .lines
            .iter()
            .any(|line| line.source == wanted)
    };

    assert!(named(EventSource::SystemPrompt));
    assert!(named(EventSource::ProjectInstructions));
    assert!(named(EventSource::Tool("read".into())));
    assert!(named(EventSource::User));
    assert!(billed.turns[0]
        .lines
        .iter()
        .any(|line| line.side == Side::Answer));

    let report = billed.report();
    assert!(report.contains("project_instructions"), "{report}");
    assert!(report.contains("tool:read"), "{report}");
    assert!(report.contains("always add up to the turn"), "{report}");
}

#[tokio::test]
async fn a_summary_is_billed_on_a_line_of_its_own() {
    let harness = Harness::new("bill-compaction");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let turn = usage(1_000, 200, 0);
    record_turn(&mut session, 1, turn).await;
    let summary = usage(900, 120, 0);
    session
        .compacted(
            "what was said so far",
            1,
            CompactionCost {
                charged: None,
                usage: summary,
                provider: "openai".into(),
                model: "test-model".into(),
                pricing: None,
            },
        )
        .await
        .unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();

    assert_eq!(billed.compactions.len(), 1);
    assert_eq!(billed.compactions[0].after_turn, 1);
    assert!((billed.compactions[0].cost.total() - spent(summary)).abs() < 1e-12);
    assert!((billed.total - (spent(turn) + spent(summary))).abs() < 1e-12);
    assert!(
        billed.report().contains("compaction after turn 1"),
        "{}",
        billed.report()
    );
}

#[tokio::test]
async fn an_abandoned_branch_compaction_stays_out_of_the_current_branch_total() {
    let harness = Harness::new("bill-compaction-branches");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let turn = usage(1_000, 200, 0);
    let summary = usage(900, 120, 0);
    record_turn(&mut session, 1, turn).await;
    let fork = session.tree().entries().last().unwrap().id.clone();
    session.append(&Message::user("abandoned")).await.unwrap();
    session
        .compacted(
            "abandoned summary",
            1,
            CompactionCost {
                charged: None,
                usage: summary,
                provider: "openai".into(),
                model: "test-model".into(),
                pricing: None,
            },
        )
        .await
        .unwrap();
    session.branch_from(&fork).await.unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    assert!(!billed.compactions[0].on_current_branch);
    assert!((billed.total - (spent(turn) + spent(summary))).abs() < 1e-12);
    assert!((billed.current_branch_total - spent(turn)).abs() < 1e-12);
}

/// A session written before the ledger existed still has a bill, read out of the answers
/// themselves.
#[tokio::test]
async fn a_session_recorded_before_the_ledger_is_billed_turn_by_turn() {
    let harness = Harness::new("bill-legacy");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let first = usage(1_000, 200, 0);
    let second = usage(400, 50, 0);
    session.append(&Message::user("hello")).await.unwrap();
    session.append(&answered("one", first)).await.unwrap();
    session.append(&Message::user("again")).await.unwrap();
    session.append(&answered("two", second)).await.unwrap();
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();

    assert!(!billed.from_ledger);
    assert_eq!(billed.turns.len(), 2);
    assert!(billed.turns.iter().all(|turn| !turn.itemized()));
    assert!((billed.total - (spent(first) + spent(second))).abs() < 1e-12);

    let report = billed.report();
    assert!(
        report.contains("recorded before the ledger existed"),
        "{report}"
    );
    assert!(report.contains("there is nothing to split"), "{report}");
}

#[tokio::test]
async fn the_diff_of_a_turn_reports_what_it_added() {
    let harness = Harness::new("bill-diff");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    let first = usage(1_000, 200, 0);
    let second = usage(500, 100, 1_000);
    record_turn(&mut session, 1, first).await;
    record_turn(&mut session, 2, second).await;
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &catalog(), &id).await.unwrap();
    let report = billed.added_by(2).unwrap();

    assert!(
        report.starts_with(&format!("Turn 2 of session {id}")),
        "{report}"
    );

    assert!(report.contains("What it added"), "{report}");
    assert_eq!(
        report.matches("turn 2").count(),
        0,
        "the turn is named once, in the heading: {report}"
    );
    assert!(
        report.contains(&format!("${:.6}", spent(second))),
        "what this turn came to: {report}"
    );
    assert!(
        report.contains(&format!("${:.6}", spent(first))),
        "the running total before it: {report}"
    );
    assert!(
        report.contains(&format!("${:.6}", spent(first) + spent(second))),
        "and after it: {report}"
    );
    assert!(report.contains("came back out of cache"), "{report}");

    assert!(billed.added_by(9).is_err(), "a turn nobody billed");
}

/// A session on a plan costs nothing per request, and the bill says so.
#[tokio::test]
async fn a_session_billed_against_a_plan_says_so() {
    let harness = Harness::new("bill-plan");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    record_turn(&mut session, 1, usage(1_000, 200, 0)).await;
    let id = session.id().to_string();
    drop(session);

    let free: ModelDef = serde_json::from_value(serde_json::json!({
        "id": "test-model",
        "name": "Test Model",
        "provider": "openai",
        "api": "openai-completions",
        "base_url": "http://127.0.0.1/v1",
        "context_window": 200_000,
        "max_output_tokens": 4_096,
    }))
    .expect("a model with no price of its own");

    let billed = bill(&harness.sessions, &Catalog::from_models(vec![free]), &id)
        .await
        .unwrap();

    assert_eq!(billed.total, 0.0);
    assert_eq!(billed.unmetered, vec!["openai/test-model".to_string()]);
    assert!(billed.unpriced.is_empty(), "the model was found");

    let report = billed.report();
    assert!(report.contains("uses subscription billing"), "{report}");
    assert!(
        !report.contains("No catalog price for"),
        "subscription-backed models should not be reported as unpriced: {report}"
    );
}

#[tokio::test]
async fn a_model_the_catalog_cannot_price_is_named() {
    let harness = Harness::new("bill-unpriced");
    let mut session = harness
        .sessions
        .create(&harness.workspace, "openai/test-model")
        .await
        .unwrap();
    record_turn(&mut session, 1, usage(1_000, 200, 0)).await;
    let id = session.id().to_string();
    drop(session);

    let billed = bill(&harness.sessions, &Catalog::from_models(Vec::new()), &id)
        .await
        .unwrap();

    assert_eq!(billed.total, 0.0);
    assert_eq!(billed.unpriced, vec!["openai/test-model".to_string()]);
    assert!(
        billed.report().contains("No catalog price for"),
        "{}",
        billed.report()
    );
}

fn spans(pairs: &[(EventSource, u64)]) -> Requested {
    Requested {
        named: String::new(),
        pricing: None,
        tools_blob: String::new(),
        prefix_spans: pairs.to_vec(),
        message_entry_ids: Vec::new(),
    }
}

/// The one rule the estimate is held to: however the shares fall out, they add up to what the
/// provider billed.
#[test]
fn the_shares_of_a_turn_add_up_to_what_it_cost() {
    let cost = RequestCost {
        input: 0.031,
        output: 0.017,
        cache_read: 0.0031,
        cache_write: 0.0007,
    };
    let requested = spans(&[
        (EventSource::SystemPrompt, 1_111),
        (EventSource::ProjectInstructions, 907),
        (EventSource::Skill(String::new()), 3),
    ]);

    let lines = itemize(&cost, &requested, &[], &HashMap::new());

    let summed: f64 = lines.iter().map(|line| line.amount).sum();
    assert!(
        (summed - cost.total()).abs() < 1e-12,
        "{summed} is not {}",
        cost.total()
    );
}

#[test]
fn a_remainder_that_will_not_divide_lands_on_the_largest_line() {
    let cost = RequestCost {
        input: 1.0,
        output: 0.0,
        cache_read: 0.0,
        cache_write: 0.0,
    };
    let requested = spans(&[
        (EventSource::SystemPrompt, 1),
        (EventSource::ProjectInstructions, 1),
        (EventSource::Skill(String::new()), 1),
    ]);

    let lines = itemize(&cost, &requested, &[], &HashMap::new());

    let summed: f64 = lines.iter().map(|line| line.amount).sum();
    assert!((summed - 1.0).abs() < 1e-12, "{summed} is not 1.0");
}

#[test]
fn the_answer_is_billed_to_the_model_alone() {
    let cost = RequestCost {
        input: 0.5,
        output: 0.25,
        cache_read: 0.0,
        cache_write: 0.0,
    };
    let requested = spans(&[(EventSource::SystemPrompt, 100)]);

    let lines = itemize(&cost, &requested, &[], &HashMap::new());

    let answer: Vec<&BillLine> = lines
        .iter()
        .filter(|line| line.side == Side::Answer)
        .collect();
    assert_eq!(answer.len(), 1);
    assert_eq!(answer[0].source, EventSource::Model);
    assert_eq!(answer[0].amount, 0.25);
}

/// A source that supplied twice the bytes carries twice the share, which is the whole of what
/// the estimate claims.
#[test]
fn a_source_is_charged_in_proportion_to_what_it_supplied() {
    let cost = RequestCost {
        input: 0.3,
        output: 0.0,
        cache_read: 0.0,
        cache_write: 0.0,
    };
    let requested = spans(&[
        (EventSource::SystemPrompt, 200),
        (EventSource::ProjectInstructions, 100),
    ]);

    let lines = itemize(&cost, &requested, &[], &HashMap::new());

    let share = |wanted: EventSource| {
        lines
            .iter()
            .find(|line| line.source == wanted)
            .map(|line| line.amount)
            .unwrap_or_default()
    };
    assert!((share(EventSource::SystemPrompt) - 0.2).abs() < 1e-12);
    assert!((share(EventSource::ProjectInstructions) - 0.1).abs() < 1e-12);
}

#[test]
fn a_turn_with_nothing_recorded_about_it_has_no_lines() {
    let cost = RequestCost {
        input: 1.0,
        output: 1.0,
        cache_read: 0.0,
        cache_write: 0.0,
    };
    assert!(itemize(&cost, &spans(&[]), &[], &HashMap::new()).is_empty());
}

#[test]
fn a_message_is_measured_by_what_the_model_reads_of_it() {
    let said = Message::user("hello");
    assert_eq!(message_bytes(&said), 5);

    let answered = Message::Assistant(AssistantMessage {
        charged: None,
        content: vec![ContentBlock::text("hi")],
        provider: "openai".into(),
        model: "test-model".into(),
        usage: Usage::default(),
        stop_reason: StopReason::Stop,
        error: None,
        timestamp: 0,
    });
    assert_eq!(message_bytes(&answered), 2);

    let result = Message::tool_result("call_1", "read", "abc", false);
    assert_eq!(message_bytes(&result), "read".len() as u64 + 3);
}

/// The two halves of the conversation are told apart by who produced them.
#[test]
fn a_tool_result_is_billed_to_the_tool_that_produced_it() {
    let result = Message::tool_result("call_1", "bash", "output", false);
    assert_eq!(spoken_by(&result), EventSource::Tool("bash".into()));
    assert_eq!(spoken_by(&Message::user("hi")), EventSource::User);
}
