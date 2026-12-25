//! End-to-end tests of the compiled `micro` binary against a fake provider served from the test
//! process.

mod support;

use std::io::Write as _;

use serde_json::json;
use support::offered_tools;
use support::path_of;
use support::tool_results;
use support::transcript;
use support::FakeApi;
use support::Fixture;
use support::Output;
use support::Reply;

#[test]
fn json_mode_emits_only_jsonl_agent_events() {
    let api = FakeApi::start([Reply::text("json answer")]);
    let fixture = Fixture::new(&api);

    let output = Output::run(fixture.micro().args(["--json", "-m", "test", "say hello"]));
    output.expect_success("micro --json");
    let events: Vec<serde_json::Value> = output
        .stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("an agent event on each line"))
        .collect();
    assert_eq!(events[0]["type"], "agent_start");
    assert_eq!(events.last().unwrap()["type"], "agent_settled");
    assert!(events.iter().any(|event| {
        event["type"] == "message_delta" && event["event"]["delta"] == "json answer"
    }));
}

#[test]
fn no_session_keeps_transcript_and_ledger_off_disk() {
    let api = FakeApi::start([Reply::text("ephemeral answer")]);
    let fixture = Fixture::new(&api);

    let output = Output::run(fixture.micro().args([
        "--no-session",
        "--mode",
        "json",
        "-m",
        "test",
        "say hello",
    ]));
    output.expect_success("micro --no-session --mode json");
    assert!(output.stdout.contains("ephemeral answer"));
    assert!(fixture.session_logs().is_empty());
    assert!(!fixture.home().join("sessions").exists());
}

#[test]
fn custom_session_directory_can_be_continued() {
    let api = FakeApi::start([Reply::text("first answer"), Reply::text("second answer")]);
    let fixture = Fixture::new(&api);
    let directory = fixture.workspace().join("isolated-sessions");
    let store = directory.to_str().unwrap();

    Output::run(fixture.micro().args([
        "--session-dir",
        store,
        "-p",
        "-m",
        "test",
        "first question",
    ]))
    .expect_success("micro --session-dir");
    Output::run(fixture.micro().args([
        "--session-dir",
        store,
        "--continue",
        "-p",
        "-m",
        "test",
        "second question",
    ]))
    .expect_success("micro --session-dir --continue");
    assert!(fixture.session_logs().is_empty());
    assert!(transcript(&api.requests()[1]).contains("first question"));
    assert!(transcript(&api.requests()[1]).contains("first answer"));
}

#[test]
fn a_session_file_can_be_forked_and_exported() {
    let api = FakeApi::start([Reply::text("answer <script>"), Reply::text("fork answer")]);
    let fixture = Fixture::new(&api);
    fixture
        .print(&[
            "--session-id",
            "original",
            "-m",
            "test",
            "original question",
        ])
        .expect_success("start the source session");
    let source = fixture.home().join("sessions/original.jsonl");
    let source = source.to_str().unwrap();
    let fork = fixture.workspace().join("forks");
    fixture
        .print(&[
            "--session-dir",
            fork.to_str().unwrap(),
            "--fork",
            source,
            "-m",
            "test",
            "follow-up",
        ])
        .expect_success("fork a session file");
    assert!(transcript(&api.requests()[1]).contains("original question"));
    assert_eq!(fixture.session_logs().len(), 1);
    assert_eq!(micro_session_files(&fork), 1);

    Output::run(
        fixture
            .micro()
            .args(["--export", source, "conversation.html"]),
    )
    .expect_success("export HTML");
    let html = std::fs::read_to_string(fixture.workspace().join("conversation.html")).unwrap();
    assert!(html.contains("answer &lt;script&gt;"));
}

fn micro_session_files(directory: &std::path::Path) -> usize {
    std::fs::read_dir(directory)
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .count()
}

#[test]
fn file_and_stdin_content_reach_the_initial_prompt() {
    let api = FakeApi::start([Reply::text("read both")]);
    let fixture = Fixture::new(&api);
    std::fs::write(fixture.workspace().join("notes.md"), "attachment marker").unwrap();

    let mut child = fixture
        .micro()
        .args(["-p", "-m", "test", "@notes.md", "prompt marker"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"stdin marker")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let prompt = transcript(&api.requests()[0]);
    assert!(
        prompt.contains("stdin marker")
            && prompt.contains("attachment marker")
            && prompt.contains("prompt marker")
    );
}

#[test]
fn print_streams_the_answer_to_stdout() {
    let api = FakeApi::start([Reply::Sse(vec![
        support::text_delta("Hello, "),
        support::text_delta("world"),
        support::finish("stop"),
    ])]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-m", "test", "say hello"]);

    output.expect_success("micro --print");
    assert!(
        output.stdout.contains("Hello, world"),
        "stdout was {:?}",
        output.stdout
    );
}

#[test]
fn the_first_request_carries_the_prompt_the_model_and_the_tools() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);

    fixture
        .print(&["-m", "test", "count the files"])
        .expect_success("micro --print");

    let request = api.request(0);
    assert_eq!(request["model"], "test-model");
    assert_eq!(request["stream"], true);
    assert!(transcript(&request).contains("count the files"));

    let tools = offered_tools(&request);
    for expected in ["read", "write", "edit", "ls", "grep", "bash", "codemode"] {
        assert!(
            tools.contains(&expected.to_string()),
            "no {expected} in {tools:?}"
        );
    }
}

#[test]
fn every_request_carries_the_stored_credential() {
    let api = FakeApi::start([Reply::text("ok")]);
    let fixture = Fixture::new(&api);

    fixture
        .print(&["-m", "test", "say ok"])
        .expect_success("micro --print");

    let authorization = api
        .headers(0)
        .get("authorization")
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        authorization, "Bearer test-key",
        "the request went out without the credential the store holds"
    );
}

#[test]
fn a_tool_call_runs_and_its_result_returns_in_the_next_request() {
    let api = FakeApi::start([
        Reply::tool_call("call_1", "read", json!({ "path": "notes.txt" })),
        Reply::text("The note says: remember the milk"),
    ]);
    let fixture = Fixture::new(&api);
    fixture.write("notes.txt", "remember the milk");

    let output = fixture.print(&["-m", "test", "what is in notes.txt?"]);

    output.expect_success("micro --print with a tool call");
    assert!(output.stdout.contains("remember the milk"));

    assert_eq!(api.request_count(), 2);
    let second = api.request(1);
    let results = tool_results(&second);
    assert_eq!(results.len(), 1, "expected one tool result in {second}");
    assert_eq!(results[0]["tool_call_id"], "call_1");
    assert!(
        results[0]["content"]
            .as_str()
            .unwrap_or_default()
            .contains("remember the milk"),
        "the file contents should come back to the model, got {}",
        results[0]["content"]
    );
}

#[test]
fn a_tool_that_writes_really_changes_the_workspace() {
    let api = FakeApi::start([
        Reply::tool_call(
            "call_1",
            "write",
            json!({ "path": "created.txt", "content": "written by the agent" }),
        ),
        Reply::text("Created it."),
    ]);
    let fixture = Fixture::new(&api);

    fixture
        .print(&["-m", "test", "create created.txt"])
        .expect_success("micro --print with a write");

    assert!(fixture.exists("created.txt"), "the file was never written");
    let written = std::fs::read_to_string(fixture.workspace().join("created.txt")).unwrap();
    assert_eq!(written, "written by the agent");
}

#[test]
fn the_session_log_holds_the_conversation_and_sessions_list_shows_it() {
    let api = FakeApi::start([Reply::text("the answer")]);
    let fixture = Fixture::new(&api);

    fixture
        .print(&["-m", "test", "a memorable question"])
        .expect_success("micro --print");

    let logs = fixture.session_logs();
    assert_eq!(logs.len(), 1, "expected exactly one session log");
    assert!(
        logs[0].contains("a memorable question"),
        "the prompt is missing"
    );
    assert!(logs[0].contains("the answer"), "the response is missing");

    let listed = Output::run(fixture.micro().args(["sessions", "list"]));
    listed.expect_success("micro sessions list");
    assert!(
        listed.stdout.contains("test-model"),
        "the session should be listed, got {:?}",
        listed.stdout
    );
    assert!(listed.stdout.contains("a memorable question"));
}

#[test]
fn continue_resumes_the_conversation() {
    let api = FakeApi::start([
        Reply::text("Nice to meet you."),
        Reply::text("You said your name is Ramon."),
    ]);
    let fixture = Fixture::new(&api);

    fixture
        .print(&["-m", "test", "my name is Ramon"])
        .expect_success("the first run");
    fixture
        .print(&["-m", "test", "--continue", "what is my name?"])
        .expect_success("the resumed run");

    let resumed = api.request(1);
    let conversation = transcript(&resumed);
    assert!(
        conversation.contains("my name is Ramon"),
        "the prior prompt is missing"
    );
    assert!(
        conversation.contains("Nice to meet you"),
        "the prior reply is missing"
    );
    assert!(
        conversation.contains("what is my name?"),
        "the new prompt is missing"
    );

    assert_eq!(fixture.session_logs().len(), 1);
}

#[test]
fn a_tool_error_is_reported_to_the_model_and_the_run_continues() {
    let api = FakeApi::start([
        Reply::tool_call("call_1", "read", json!({ "path": "absent.txt" })),
        Reply::text("That file does not exist."),
    ]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-m", "test", "read absent.txt"]);

    output.expect_success("micro --print with a failing tool");
    assert!(output.stdout.contains("does not exist"));
    assert_eq!(tool_results(&api.request(1)).len(), 1);
}

#[test]
fn a_client_error_from_the_provider_fails_with_a_useful_message() {
    let api = FakeApi::start([Reply::Status(
        400,
        json!({ "error": { "message": "malformed request" } }).to_string(),
    )]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-m", "test", "hello"]);

    output.expect_failure("micro --print against a 400");
    assert!(
        output.stderr.contains("400"),
        "the status should be reported, got {:?}",
        output.stderr
    );
    assert!(
        output.stderr.contains("malformed request"),
        "the provider's explanation should survive, got {:?}",
        output.stderr
    );
    assert!(!output.stderr.contains("panicked"), "the binary panicked");
    assert_eq!(api.request_count(), 1, "a 400 must not be retried");
}

#[test]
fn a_server_error_is_retried_and_then_reported() {
    let api = FakeApi::start((0..5).map(|_| {
        Reply::Status(
            500,
            json!({ "error": { "message": "upstream is down" } }).to_string(),
        )
    }));
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-m", "test", "hello"]);

    output.expect_failure("micro --print against a 500");
    assert!(!output.stderr.contains("panicked"), "the binary panicked");
    assert!(
        output.stderr.contains("500") && output.stderr.contains("upstream is down"),
        "the failure should say what happened, got {:?}",
        output.stderr
    );
    assert_eq!(
        api.request_count(),
        5,
        "a 500 should be retried to the attempt cap"
    );
    assert!(
        output.stderr.contains("retry"),
        "the retries should be visible, got {:?}",
        output.stderr
    );
}

#[test]
fn an_unresolvable_model_reports_the_candidates() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-m", "definitely-not-a-model", "hello"]);

    output.expect_failure("micro --print with an unknown model");
    assert!(
        output.stderr.contains("definitely-not-a-model"),
        "the query should be echoed, got {:?}",
        output.stderr
    );
    assert_eq!(api.request_count(), 0, "no request should go out");
}

/// `-c key=value` writes into the config as it is read, so the setting it names is the one the run
/// goes on to use.
#[test]
fn a_setting_named_on_the_command_line_takes_effect() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-c", "model=definitely-not-a-model", "hello"]);

    output.expect_failure("micro --print with a model set by -c");
    assert!(
        output.stderr.contains("definitely-not-a-model"),
        "the model named by -c should be the one resolved, got {:?}",
        output.stderr
    );
    assert_eq!(api.request_count(), 0, "no request should go out");
}

#[test]
fn a_malformed_setting_on_the_command_line_is_refused() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-c", "model", "hello"]);

    output.expect_failure("micro --print with a malformed -c");
    assert!(
        output.stderr.contains("expected key=value"),
        "it should say what is wrong with it, got {:?}",
        output.stderr
    );
    assert_eq!(api.request_count(), 0, "no request should go out");
}

/// A value of the wrong shape is reported against the flag that wrote it.
#[test]
fn a_bad_value_on_the_command_line_names_the_flag_not_the_file() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-c", "mermaid=nonsense", "hello"]);

    output.expect_failure("micro --print with a bad -c value");
    assert!(
        output.stderr.contains("-c mermaid=nonsense"),
        "it should name the flag, got {:?}",
        output.stderr
    );
    assert!(
        output.stderr.contains("off"),
        "it should say what the value could be, got {:?}",
        output.stderr
    );
    assert!(
        !output.stderr.contains("config.json"),
        "the file does not hold this value, got {:?}",
        output.stderr
    );
    assert_eq!(api.request_count(), 0, "no request should go out");
}

#[test]
fn an_ambiguous_model_reports_the_candidates_rather_than_guessing() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-m", "claude-sonnet-5", "hello"]);

    output.expect_failure("micro --print with an ambiguous model");
    assert!(
        output.stderr.contains("anthropic/claude-sonnet-5")
            && output.stderr.contains("github-copilot/claude-sonnet-5"),
        "both candidates should be named, got {:?}",
        output.stderr
    );
    assert_eq!(api.request_count(), 0, "no request should go out");
}

/// Save `model` as the default, with `local/test-model`, served by `api`, the only model there is a
/// credential for.
fn save_default_model(fixture: &Fixture, api: &FakeApi, model: &str) {
    let write = |name: &str, contents: serde_json::Value| {
        std::fs::write(fixture.home().join(name), contents.to_string()).unwrap();
    };
    write(
        "config.json",
        json!({
            "default_project_trust": "always",
            "model": model,
            "provider": "local",
        }),
    );
    write(
        "auth.json",
        json!({ "local": { "type": "api_key", "key": "test-key" } }),
    );
    write(
        "models.json",
        json!({
            "providers": {
                "local": {
                    "base_url": api.base_url(),
                    "api": "openai-completions",
                    "models": [{
                        "id": "test-model",
                        "name": "Test Model",
                        "context_window": 200000,
                        "max_output_tokens": 4096,
                    }],
                },
            },
        }),
    );
}

/// A saved model may belong to a provider that is gone. The run opens on the model it would use with
/// nothing saved, and says so.
#[test]
fn a_saved_model_that_is_gone_gives_way_to_the_default_with_a_notice() {
    let api = FakeApi::start([Reply::text("still answering")]);
    let fixture = Fixture::new(&api);
    save_default_model(&fixture, &api, "router/auto");

    let output = fixture.print(&["hello"]);

    output.expect_success("micro --print with a saved model that is gone");
    assert!(
        output
            .stderr
            .contains("Could not restore model router/auto. Using local/test-model."),
        "{:?}",
        output.stderr
    );
    assert_eq!(api.request(0)["model"], "test-model");

    let asked = fixture.print(&["-m", "router/auto", "hello"]);
    asked.expect_failure("micro --print with a model that is gone, named for this run");
    assert!(asked.stderr.contains("`router/auto` matches"));
    assert_eq!(api.request_count(), 1, "no request should go out");
}

/// `router/free` is part of `openrouter/openrouter/free`, which is another provider's model and not
/// the one that was saved.
#[test]
fn a_saved_model_that_is_gone_is_not_replaced_by_one_its_name_is_part_of() {
    let api = FakeApi::start([Reply::text("first answer"), Reply::text("second answer")]);
    let fixture = Fixture::new(&api);
    save_default_model(&fixture, &api, "router/free");
    let notice = "Could not restore model router/free. Using local/test-model.";

    let launched = fixture.print(&["--session-id", "routed", "hello"]);
    launched.expect_success("micro --print with a saved model that is gone");
    assert!(launched.stderr.contains(notice), "{:?}", launched.stderr);
    assert_eq!(api.request(0)["model"], "test-model");

    let meta = fixture.home().join("sessions/routed.meta.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    saved["model_id"] = json!("router/free");
    std::fs::write(&meta, saved.to_string()).unwrap();

    let resumed = fixture.print(&["--resume", "routed", "a follow-up"]);
    resumed.expect_success("the resumed run");
    assert!(resumed.stderr.contains(notice), "{:?}", resumed.stderr);
    assert_eq!(api.request(1)["model"], "test-model");
}

/// A `models.json` naming an `api` micro does not have, beside a provider that is fine, loses every
/// model the user listed, so nothing that needs them goes on without them.
#[test]
fn a_user_catalog_that_does_not_load_stops_what_needs_it() {
    let api = FakeApi::start([Reply::text("sent somewhere")]);
    let fixture = Fixture::new(&api);
    let provider = |api_name: &str, model: &str| {
        json!({
            "base_url": api.base_url(),
            "api": api_name,
            "models": [{ "id": model }],
        })
    };
    std::fs::write(
        fixture.home().join("config.json"),
        json!({ "default_project_trust": "always", "model": "ollama/qwen3-coder:30b" }).to_string(),
    )
    .unwrap();
    std::fs::write(
        fixture.home().join("models.json"),
        json!({
            "providers": {
                "ollama": provider("openai-completions", "qwen3-coder:30b"),
                "router": provider("virtual", "auto"),
            },
        })
        .to_string(),
    )
    .unwrap();

    let configured = fixture.print(&["hello"]);
    let named = fixture.print(&["-m", "ollama/qwen3-coder:30b", "hello"]);
    let listed = Output::run(fixture.micro().args(["models", "ollama"]));
    for output in [configured, named, listed] {
        output.expect_failure("micro with a models.json that does not load");
        assert!(output.stderr.contains("models.json"), "{:?}", output.stderr);
        assert!(
            output.stderr.contains("unknown variant `virtual`"),
            "{:?}",
            output.stderr
        );
    }
    assert_eq!(api.request_count(), 0, "no request should go out");

    let checked = Output::run(fixture.micro().args(["auth", "check", "openai"]));
    checked.expect_success("micro auth check with a models.json that does not load");
    assert!(
        checked.stderr.contains("models.json"),
        "{:?}",
        checked.stderr
    );
}

/// A model named for the run has to resolve, whichever way it was named.
#[test]
fn a_model_named_for_the_run_does_not_give_way() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);
    save_default_model(&fixture, &api, "local/test-model");

    let assigned = fixture.print(&["-c", "model=router/auto", "hello"]);
    let mut from_environment = fixture.micro();
    from_environment
        .env("MICRO_MODEL", "router/auto")
        .args(["--print", "hello"]);
    for output in [assigned, Output::run(&mut from_environment)] {
        output.expect_failure("micro --print with a model that is gone, named for this run");
        assert!(
            output.stderr.contains("`router/auto` matches"),
            "{:?}",
            output.stderr
        );
    }
    assert_eq!(api.request_count(), 0, "no request should go out");
}

/// The settings may name a provider and leave the model to it, or name the model without saying
/// whose it is. Either way the provider being gone means the model is.
#[test]
fn a_saved_provider_that_is_gone_gives_way_to_the_default_with_a_notice() {
    let api = FakeApi::start([Reply::text("one"), Reply::text("two")]);
    let fixture = Fixture::new(&api);
    let settings = [
        (json!({ "provider": "llama.cpp" }), "llama.cpp"),
        (
            json!({ "provider": "llama.cpp", "model": "claude-opus-5" }),
            "llama.cpp/claude-opus-5",
        ),
    ];
    for (request, (saved, gone)) in settings.iter().enumerate() {
        std::fs::write(fixture.home().join("config.json"), saved.to_string()).unwrap();

        let output = fixture.print(&["hello"]);

        output.expect_success("micro --print with a saved provider that is gone");
        assert!(
            output
                .stderr
                .contains(&format!("Could not restore model {gone}. Using openai/")),
            "{:?}",
            output.stderr
        );
        assert_eq!(api.request_count(), request + 1);
    }

    for arguments in [
        ["--provider", "llama.cpp", "hello"],
        ["-c", "provider=llama.cpp", "hello"],
    ] {
        std::fs::write(fixture.home().join("config.json"), "{}").unwrap();
        let named = fixture.print(&arguments);
        named.expect_failure("micro --print with a provider that is gone, named for this run");
        assert!(
            named.stderr.contains("no models known for provider"),
            "{:?}",
            named.stderr
        );
    }
    assert_eq!(api.request_count(), 2, "no request should go out");
}

#[test]
fn an_ambiguous_model_in_the_config_reports_the_candidates() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);
    std::fs::write(
        fixture.home().join("config.json"),
        json!({ "default_project_trust": "always", "model": "claude-sonnet-5" }).to_string(),
    )
    .unwrap();

    let output = fixture.print(&["hello"]);

    output.expect_failure("micro --print with an ambiguous saved model");
    assert!(
        output.stderr.contains("anthropic/claude-sonnet-5")
            && output.stderr.contains("github-copilot/claude-sonnet-5"),
        "both candidates should be named, got {:?}",
        output.stderr
    );
    assert_eq!(api.request_count(), 0, "no request should go out");
}

/// The model a session was held with is looked for when the session is carried on, and the session
/// moves to the one that answers in its place.
#[test]
fn a_session_held_with_a_model_that_is_gone_carries_on_with_the_default() {
    let api = FakeApi::start([
        Reply::text("first answer"),
        Reply::text("second answer"),
        Reply::text("third answer"),
    ]);
    let fixture = Fixture::new(&api);
    std::fs::write(
        fixture.home().join("config.json"),
        json!({ "default_project_trust": "always", "model": "openai/test-model" }).to_string(),
    )
    .unwrap();
    fixture
        .print(&["--session-id", "routed", "the original question"])
        .expect_success("the first run");
    let meta = fixture.home().join("sessions/routed.meta.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    assert_eq!(saved["model_id"], "openai/test-model");
    saved["model_id"] = json!("router/auto");
    std::fs::write(&meta, saved.to_string()).unwrap();

    let notice = "Could not restore model router/auto. Using openai/test-model.";
    let resumed = fixture.print(&["--resume", "routed", "a follow-up"]);
    resumed.expect_success("the resumed run");
    assert!(resumed.stderr.contains(notice), "{:?}", resumed.stderr);
    assert!(transcript(&api.request(1)).contains("the original question"));

    let again = fixture.print(&["--resume", "routed", "another follow-up"]);
    again.expect_success("the run after that");
    assert!(!again.stderr.contains(notice), "{:?}", again.stderr);
}

#[test]
fn resume_reopens_a_session_by_id() {
    let api = FakeApi::start([Reply::text("first answer"), Reply::text("second answer")]);
    let fixture = Fixture::new(&api);
    fixture
        .print(&["-m", "test", "the original question"])
        .expect_success("the first run");

    let listed = Output::run(fixture.micro().args(["sessions", "list"]));
    let id = listed
        .stdout
        .split_whitespace()
        .next()
        .expect("a session id")
        .to_string();

    fixture
        .print(&["-m", "test", "--resume", &id, "a follow-up"])
        .expect_success("the resumed run");

    assert!(
        transcript(&api.request(1)).contains("the original question"),
        "resuming by id should restore the earlier conversation"
    );
    assert_eq!(
        fixture.session_logs().len(),
        1,
        "resuming must not fork a session"
    );
}

#[test]
fn print_without_a_prompt_is_refused() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-m", "test"]);

    output.expect_failure("micro --print with no prompt");
    assert_eq!(api.request_count(), 0);
}

#[test]
fn the_tools_reach_outside_the_workspace_root() {
    let api = FakeApi::start([
        Reply::tool_call("call_1", "read", json!({ "path": "../outside.txt" })),
        Reply::tool_call(
            "call_2",
            "write",
            json!({ "path": "~/notes/kept.txt", "content": "from the model" }),
        ),
        Reply::text("Read one, wrote the other."),
    ]);
    let fixture = Fixture::new(&api);
    std::fs::write(fixture.workspace().join("../outside.txt"), "found me").expect("write outside");

    fixture
        .print(&["-m", "test", "copy a note into my home directory"])
        .expect_success("micro --print with paths outside the workspace");

    let results = tool_results(&api.request(1));
    let reported = results[0]["content"].as_str().unwrap_or_default();
    assert!(reported.contains("found me"), "got {reported:?}");
    assert_eq!(
        std::fs::read_to_string(fixture.home().join("notes/kept.txt")).unwrap_or_default(),
        "from the model"
    );
}

#[test]
fn the_workspace_is_writable_by_commands() {
    let api = FakeApi::start([
        Reply::tool_call(
            "call_1",
            "bash",
            json!({ "command": "echo kept > notes.txt" }),
        ),
        Reply::text("written"),
    ]);
    let fixture = Fixture::new(&api);

    fixture
        .print(&["-m", "test", "write a note"])
        .expect_success("micro --print");

    assert_eq!(
        std::fs::read_to_string(fixture.workspace().join("notes.txt")).unwrap_or_default(),
        "kept\n"
    );
}

#[test]
fn auth_status_lists_the_providers() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = Output::run(fixture.micro().args(["auth", "status"]));

    output.expect_success("micro auth status");
    assert!(
        output.stdout.contains("anthropic"),
        "got {:?}",
        output.stdout
    );
    assert!(
        output.stdout.contains("openai"),
        "the fixture's stored credential should show, got {:?}",
        output.stdout
    );
}

#[test]
fn models_lists_the_catalog_without_touching_the_network() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = Output::run(fixture.micro().arg("models"));

    output.expect_success("micro models");
    assert!(
        output.stdout.contains("openai/test-model"),
        "the user catalog should be layered in, got {:?}",
        output.stdout
    );
    assert!(
        output.stdout.contains("anthropic/claude-opus-5"),
        "the bundled catalog should still be there, got {:?}",
        output.stdout
    );
    assert_eq!(api.request_count(), 0);
}

#[test]
fn models_filters_by_query() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = Output::run(fixture.micro().args(["models", "test-model"]));

    output.expect_success("micro models test-model");
    assert!(output.stdout.contains("openai/test-model"));
    assert!(!output.stdout.contains("claude-opus-5"));
}

#[test]
fn help_and_version_exit_zero() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let help = Output::run(fixture.micro().arg("--help"));
    help.expect_success("micro --help");
    assert!(help.stdout.contains("--print"));
    assert!(help.stdout.contains("--exclude-tools"));

    let version = Output::run(fixture.micro().arg("--version"));
    version.expect_success("micro --version");
    assert!(version.stdout.contains("micro"));
}

/// A machine with no `~/.micro` and nothing naming one directory keeps the two halves apart.
#[test]
fn a_fresh_install_reads_its_configuration_and_writes_its_sessions_where_xdg_says() {
    let api = FakeApi::start([Reply::text("split")]);
    let fixture = Fixture::new(&api);

    Output::run(
        fixture
            .micro_split()
            .args(["--print", "-m", "test", "say split"]),
    )
    .expect_success("micro --print on a fresh install");

    assert_eq!(
        api.headers(0)
            .get("authorization")
            .cloned()
            .unwrap_or_default(),
        "Bearer test-key",
        "the credential was not read from the configuration directory"
    );

    let sessions = fixture.xdg_data().join("sessions");
    let written: Vec<_> = std::fs::read_dir(&sessions)
        .unwrap_or_else(|error| panic!("read {}: {error}", sessions.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|kind| kind == "jsonl"))
        .collect();
    assert_eq!(written.len(), 1, "logs under {}", sessions.display());

    assert!(
        !fixture.xdg_config().join("sessions").exists(),
        "a session log landed among the settings"
    );
    assert!(
        !fixture.xdg_home().join(".micro").exists(),
        "a fresh install made the directory the split exists to avoid"
    );
}

#[test]
fn sessions_list_is_empty_before_anything_runs() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = Output::run(fixture.micro().args(["sessions", "list"]));

    output.expect_success("micro sessions list");
    assert!(
        output.stdout.contains("No sessions yet"),
        "got {:?}",
        output.stdout
    );
}

#[test]
fn a_session_can_be_deleted() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);
    fixture
        .print(&["-m", "test", "hello"])
        .expect_success("micro --print");

    let listed = Output::run(fixture.micro().args(["sessions", "list"]));
    let id = listed
        .stdout
        .split_whitespace()
        .next()
        .expect("a session id")
        .to_string();

    Output::run(fixture.micro().args(["sessions", "delete", &id]))
        .expect_success("micro sessions delete");

    assert!(fixture.session_logs().is_empty(), "the log should be gone");
}

#[test]
fn default_tools_from_the_user_and_the_project_choose_the_built_in_tools() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);
    std::fs::write(
        fixture.home().join("config.json"),
        r#"{"default_project_trust":"always","default_tools":["-bash"]}"#,
    )
    .unwrap();
    fixture.write(".micro/settings.json", r#"{"default_tools":["-grep"]}"#);

    fixture
        .print(&["-m", "test", "hello"])
        .expect_success("micro --print");

    let request = api.request(0);
    let offered: Vec<&str> = request["tools"]
        .as_array()
        .expect("tools were sent")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert!(offered.contains(&"read"), "{offered:?}");
    assert!(!offered.contains(&"bash"), "{offered:?}");
    assert!(!offered.contains(&"grep"), "{offered:?}");
}

#[test]
fn leaving_before_anything_is_said_leaves_no_session() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);
    fixture
        .print(&["-m", "test", "/name never used"])
        .expect_success("micro --print /name");

    assert!(fixture.session_logs().is_empty(), "no session was written");
}

#[test]
fn a_chosen_session_id_is_started_then_carried_on() {
    let api = FakeApi::start([Reply::text("first answer"), Reply::text("second answer")]);
    let fixture = Fixture::new(&api);
    let started = fixture.print(&["-m", "test", "--session-id", "nightly", "first question"]);
    started.expect_success("micro --session-id on a fresh id");
    assert!(
        started.stderr.contains("starting one under it"),
        "{}",
        started.stderr
    );

    fixture
        .print(&["-m", "test", "--session-id", "nightly", "second question"])
        .expect_success("micro --session-id on a known id");

    let sent = serde_json::to_string(&api.request(1)).unwrap();
    assert!(sent.contains("first question"), "{sent}");
    let listed = Output::run(fixture.micro().args(["sessions", "list"]));
    assert!(listed.stdout.contains("nightly"), "{}", listed.stdout);
    assert_eq!(fixture.session_logs().len(), 1);
}

#[test]
fn a_session_can_be_named_from_the_command_line() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);
    fixture
        .print(&["-m", "test", "-n", "Release prep", "hello"])
        .expect_success("micro --name");

    let listed = Output::run(fixture.micro().args(["sessions", "list"]));
    assert!(listed.stdout.contains("Release prep"), "{}", listed.stdout);
}

#[test]
fn sessions_are_scoped_to_a_workspace_and_follow_the_cwd_flag() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);
    fixture
        .print(&["-m", "test", "a question worth finding"])
        .expect_success("micro --print");

    let mut elsewhere = fixture.micro();
    elsewhere.current_dir(std::env::temp_dir());
    let unscoped = Output::run(elsewhere.args(["sessions", "list"]));
    unscoped.expect_success("micro sessions list from elsewhere");
    assert!(
        !unscoped.stdout.contains("a question worth finding"),
        "a session from another workspace should not be listed, got {:?}",
        unscoped.stdout
    );

    let workspace = fixture.workspace().display().to_string();
    let mut command = fixture.micro();
    command.current_dir(std::env::temp_dir());
    let scoped = Output::run(command.args(["-C", &workspace, "sessions", "list"]));
    scoped.expect_success("micro -C <workspace> sessions list");
    assert!(
        scoped.stdout.contains("a question worth finding"),
        "the session in the named workspace should be listed, got {:?}",
        scoped.stdout
    );

    let all = Output::run(fixture.micro().args(["sessions", "list", "--all"]));
    all.expect_success("micro sessions list --all");
    assert!(all.stdout.contains("a question worth finding"));
}

#[test]
fn project_instructions_reach_the_system_prompt() {
    let api = FakeApi::start([Reply::text("understood")]);
    let fixture = Fixture::new(&api);
    fixture.write("AGENTS.md", "Always answer in haiku.");

    fixture
        .print(&["-m", "test", "hello"])
        .expect_success("micro --print with instructions");

    assert!(
        transcript(&api.request(0)).contains("Always answer in haiku"),
        "the workspace instructions should be in the request"
    );
}

#[test]
fn the_cwd_flag_moves_the_workspace() {
    let api = FakeApi::start([
        Reply::tool_call("call_1", "read", json!({ "path": "inner.txt" })),
        Reply::text("read it"),
    ]);
    let fixture = Fixture::new(&api);
    fixture.write("nested/inner.txt", "nested contents");

    let nested = path_of(&fixture, "nested");
    let output = Output::run(fixture.micro().args([
        "--print",
        "-C",
        &nested,
        "-m",
        "test",
        "read inner.txt",
    ]));

    output.expect_success("micro --print -C nested");
    let results = tool_results(&api.request(1));
    assert!(
        results[0]["content"]
            .as_str()
            .unwrap_or_default()
            .contains("nested contents"),
        "the tool should resolve against the given workspace, got {}",
        results[0]["content"]
    );
}
#[test]
fn auth_status_tells_an_empty_credential_apart_from_a_usable_one() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);
    std::fs::write(
        fixture.home().join("auth.json"),
        json!({ "openai": { "type": "api_key", "key": "" } }).to_string(),
    )
    .unwrap();

    let listed = Output::run(fixture.micro().args(["auth", "status"]));

    listed.expect_success("micro auth status");
    let line = listed
        .stdout
        .lines()
        .find(|line| line.starts_with("openai"))
        .unwrap_or_else(|| panic!("no openai line in {:?}", listed.stdout));
    assert!(
        line.contains("empty"),
        "a blank stored credential should not read as ready, got {line:?}"
    );
}

#[test]
fn an_empty_stored_credential_fails_before_any_request() {
    let api = FakeApi::start([Reply::text("unreachable")]);
    let fixture = Fixture::new(&api);
    std::fs::write(
        fixture.home().join("auth.json"),
        json!({ "openai": { "type": "api_key", "key": "" } }).to_string(),
    )
    .unwrap();

    let output = fixture.print(&["-m", "test", "say ok"]);

    output.expect_failure("micro --print with an empty credential");
    assert!(
        output.stderr.contains("empty"),
        "the failure should name the empty credential, got {:?}",
        output.stderr
    );
    assert_eq!(
        api.request_count(),
        0,
        "a request went out despite there being no credential to sign it with"
    );
}

/// The headless protocol answers each command, echoes the id it was given, and ends when stdin
/// closes.
#[test]
fn rpc_lists_and_expands_prompt_resources() {
    let api = FakeApi::start([Reply::text("answer")]);
    let fixture = Fixture::new(&api);
    let prompts = fixture.home().join("prompts");
    std::fs::create_dir_all(&prompts).unwrap();
    std::fs::write(prompts.join("inspect.md"), "Inspect the $1 example").unwrap();

    let lines = fixture.rpc(&[
        r#"{"type":"get_commands","id":"commands"}"#,
        r#"{"type":"prompt","id":"prompt","message":"/inspect cache"}"#,
    ]);
    let commands = lines.iter().find(|line| line["id"] == "commands").unwrap();
    assert!(commands["data"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|command| { command["name"] == "inspect" && command["source"] == "prompt" }));
    assert!(transcript(&api.requests()[0]).contains("Inspect the cache example"));
}

#[test]
fn rpc_answers_every_command_it_is_given() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let lines = fixture.rpc(&[
        r#"{"type":"get_state","id":"1"}"#,
        r#"{"type":"get_commands","id":"2"}"#,
        r#"{"type":"get_available_models","id":"3"}"#,
        r#"{"type":"bash","command":"echo hello","id":"4"}"#,
        r#"{"type":"set_session_name","name":"the good one","id":"5"}"#,
        r#"{"type":"get_session_stats","id":"6"}"#,
    ]);

    assert_eq!(lines.len(), 6, "{lines:#?}");
    for (index, line) in lines.iter().enumerate() {
        assert_eq!(line["type"], "response");
        assert_eq!(line["id"], (index + 1).to_string());
        assert_eq!(line["success"], true, "{line}");
    }

    assert_eq!(lines[0]["data"]["message_count"], 0);
    assert!(lines[0]["data"]["session_id"].is_string());
    assert!(
        lines[1]["data"]["commands"]
            .as_array()
            .expect("a list of commands")
            .len()
            >= 20
    );
    assert!(!lines[2]["data"]["models"].as_array().unwrap().is_empty());
    assert_eq!(lines[3]["data"]["output"], "hello");
    assert_eq!(lines[3]["data"]["exit_code"], 0);
    assert_eq!(lines[5]["data"]["title"], "the good one");
}

#[test]
fn rpc_reports_a_line_it_cannot_read_and_keeps_going() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let lines = fixture.rpc(&["not json at all", r#"{"type":"get_state","id":"after"}"#]);

    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["success"], false);
    assert!(
        lines[0]["error"]
            .as_str()
            .expect("a reason")
            .contains("unreadable"),
        "{}",
        lines[0]
    );
    assert_eq!(lines[1]["id"], "after");
    assert_eq!(lines[1]["success"], true);
}

/// A prompt streams the agent's own events, then the answer, all on the same stream.
#[test]
fn rpc_streams_a_turn_as_it_happens() {
    let api = FakeApi::start([Reply::text("an answer from the model")]);
    let fixture = Fixture::new(&api);

    let lines = fixture.rpc(&[r#"{"type":"prompt","message":"ask something","id":"turn"}"#]);

    assert_eq!(lines[0]["type"], "response");
    assert_eq!(lines[0]["command"], "prompt");
    assert_eq!(lines[0]["success"], true);

    let kinds: Vec<&str> = lines
        .iter()
        .skip(1)
        .filter_map(|line| line["type"].as_str())
        .collect();
    assert!(kinds.contains(&"turn_start"), "{kinds:?}");
    assert!(kinds.contains(&"message_end"), "{kinds:?}");

    let answered = lines.iter().any(|line| {
        serde_json::to_string(line)
            .unwrap_or_default()
            .contains("an answer from the model")
    });
    assert!(answered, "the answer reached the stream: {lines:#?}");
}

#[test]
fn rpc_refuses_a_model_it_does_not_have() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let lines = fixture.rpc(&[
        r#"{"type":"set_model","provider":"openrouter","model_id":"nothing-like-this","id":"1"}"#,
    ]);

    assert_eq!(lines[0]["success"], false);
    assert!(
        lines[0]["error"]
            .as_str()
            .unwrap()
            .contains("nothing-like-this"),
        "{}",
        lines[0]
    );
}

#[test]
fn an_unknown_flag_is_refused_by_name() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);

    let output = fixture.print(&["-m", "test", "--nothing-declares-this", "say something"]);
    assert_eq!(output.status.code(), Some(2), "{}", output.stderr);
    assert!(
        output.stderr.contains("--nothing-declares-this"),
        "the flag is named: {}",
        output.stderr
    );
    assert_eq!(api.request_count(), 0, "nothing was sent");
}

#[test]
fn an_mcp_servers_tools_are_offered_like_any_other() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);

    let server = fixture.workspace().join("echo-server.sh");
    std::fs::write(
        &server,
        r#"#!/bin/bash
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Say it back","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
  esac
done
"#,
    )
    .expect("write the server");
    std::fs::set_permissions(&server, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("make it runnable");

    write_mcp_servers(
        &fixture,
        serde_json::json!({
            "demo": { "command": server.to_string_lossy(), "exposure": "direct" },
            "off": { "command": "never-run-me", "enabled": false },
        }),
    );

    fixture
        .print(&["-m", "test", "say hello"])
        .expect_success("micro --print");

    let tools = offered_tools(&api.request(0));
    assert!(
        tools.contains(&"mcp__demo__echo".to_string()),
        "the server's tool should be offered, got {tools:?}"
    );

    assert!(tools.contains(&"read".to_string()), "{tools:?}");

    assert!(
        !tools.iter().any(|name| name.starts_with("mcp__off__")),
        "{tools:?}"
    );
}

#[test]
fn an_mcp_server_that_will_not_start_is_reported() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);

    write_mcp_servers(
        &fixture,
        serde_json::json!({
            "broken": { "command": "definitely-not-a-program-anyone-has", "exposure": "direct" },
        }),
    );

    let output = fixture.print(&["-m", "test", "say hello"]);

    output.expect_success("micro --print still runs");
    assert!(
        output.stderr.contains("broken"),
        "the server should be named, got {:?}",
        output.stderr
    );

    assert!(offered_tools(&api.request(0)).contains(&"read".to_string()));
}

/// Writes a server offering `count` tools, so a test can put more of them on offer than are worth
/// describing up front.
fn many_tool_server(path: &std::path::Path, count: usize) {
    let listed: Vec<String> = (0..count)
        .map(|index| {
            format!(
                r#"{{"name":"thing{index}","description":"Do thing {index}","inputSchema":{{"type":"object"}}}}"#
            )
        })
        .collect();
    std::fs::write(
        path,
        format!(
            r#"#!/bin/bash
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"tools":[{}]}}}}\n' "$id" ;;
  esac
done
"#,
            listed.join(",")
        ),
    )
    .expect("write the server");
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("make it runnable");
}

/// Configure MCP servers in the global `mcp.json`.
fn write_mcp_servers(fixture: &Fixture, servers: serde_json::Value) {
    std::fs::write(
        fixture.home().join("mcp.json"),
        serde_json::json!({ "mcpServers": servers }).to_string(),
    )
    .expect("write mcp.json");
}

fn with_mcp_server(
    fixture: &Fixture,
    server: &std::path::Path,
    exposure: &str,
    extra: serde_json::Value,
) {
    write_mcp_servers(
        fixture,
        serde_json::json!({ "demo": { "command": server.to_string_lossy(), "exposure": exposure } }),
    );
    let mut config = serde_json::json!({ "default_project_trust": "always" });
    for (key, value) in extra.as_object().expect("an object") {
        config[key] = value.clone();
    }
    std::fs::write(fixture.home().join("config.json"), config.to_string())
        .expect("write config.json");
}

/// A deferred server connects in the background: its tools are left to the search, and the
/// system prompt says what the server is for.
#[test]
fn a_deferred_server_is_searched_for_and_named_in_the_prompt() {
    let api = FakeApi::start([
        Reply::tool_call(
            "call-1",
            "tool_search",
            serde_json::json!({ "query": "thing1" }),
        ),
        Reply::text("done"),
    ]);
    let fixture = Fixture::new(&api);
    let server = fixture.workspace().join("slow.sh");
    many_tool_server(&server, 2);
    write_mcp_servers(
        &fixture,
        serde_json::json!({
            "notes": {
                "command": server.to_string_lossy(),
                "exposure": "deferred",
                "description": "Read and append to the daily notes",
            },
        }),
    );

    fixture
        .print(&["-m", "test", "find the thing"])
        .expect_success("micro --print");

    let first = api.request(0);
    let tools = offered_tools(&first);
    assert!(tools.contains(&"tool_search".to_string()), "{tools:?}");
    assert!(
        !tools.iter().any(|name| name.starts_with("mcp__notes__")),
        "{tools:?}"
    );
    assert!(
        transcript(&first).contains("- mcp__notes: Read and append to the daily notes"),
        "{}",
        transcript(&first)
    );
    let answered = transcript(&api.request(1));
    assert!(answered.contains("mcp__notes__thing1"), "{answered}");
}

/// `micro mcp` writes `mcp.json`, checks what it describes, and takes entries out again.
#[test]
fn servers_are_added_listed_and_removed_from_the_shell() {
    let api = FakeApi::start([]);
    let fixture = Fixture::new(&api);
    let server = fixture.workspace().join("listed.sh");
    many_tool_server(&server, 1);
    let server = server.to_string_lossy().to_string();

    let added = fixture.micro_run(&[
        "mcp",
        "add",
        "my-tools",
        "--description",
        "Tools",
        "--",
        &server,
    ]);
    added.expect_success("micro mcp add");
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture.home().join("mcp.json")).unwrap())
            .unwrap();
    assert_eq!(
        written["mcpServers"]["my-tools"]["command"],
        server.as_str()
    );
    assert_eq!(written["mcpServers"]["my-tools"]["description"], "Tools");

    let listed = fixture.micro_run(&["mcp", "list"]);
    listed.expect_success("micro mcp list");
    assert!(
        listed.stdout.contains("my-tools  connected, 1 tool"),
        "{}",
        listed.stdout
    );
    assert!(
        listed.stdout.contains("- mcp__my_tools__thing0"),
        "{}",
        listed.stdout
    );

    let json = fixture.micro_run(&["mcp", "list", "--json"]);
    let parsed: serde_json::Value = serde_json::from_str(&json.stdout).expect(&json.stdout);
    assert_eq!(parsed["servers"][0]["tools"][0], "mcp__my_tools__thing0");

    fixture
        .micro_run(&[
            "mcp",
            "add",
            "broken",
            "--",
            "definitely-not-a-program-anyone-has",
        ])
        .expect_success("micro mcp add");
    let failing = fixture.micro_run(&["mcp", "list"]);
    failing.expect_failure("a server that does not connect fails the list");
    assert!(
        failing.stdout.contains("broken  failed"),
        "{}",
        failing.stdout
    );

    fixture
        .micro_run(&["mcp", "remove", "broken"])
        .expect_success("micro mcp remove");
    fixture
        .micro_run(&["mcp", "remove", "broken"])
        .expect_failure("it is gone already");
    fixture
        .micro_run(&["mcp", "add", "bad name", "--", &server])
        .expect_failure("names are letters, digits, - and _");
}

/// By default a server's tools are left to `codemode` scripts and the search: neither is
/// declared, and `codemode` is offered to reach them.
#[test]
fn a_servers_tools_are_left_to_scripts_by_default() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);
    let server = fixture.workspace().join("many.sh");
    many_tool_server(&server, 20);
    write_mcp_servers(
        &fixture,
        serde_json::json!({ "demo": { "command": server.to_string_lossy() } }),
    );

    fixture
        .print(&["-m", "test", "say hello"])
        .expect_success("micro --print");

    let first = api.request(0);
    let tools = offered_tools(&first);
    assert!(tools.contains(&"codemode".to_string()), "{tools:?}");
    assert!(tools.contains(&"tool_search".to_string()), "{tools:?}");
    assert!(tools.contains(&"read".to_string()), "{tools:?}");
    assert!(
        !tools.iter().any(|name| name.starts_with("mcp__demo__")),
        "the server's tools should not be described, got {tools:?}"
    );
    assert!(
        transcript(&first).contains("`codemode` scripts"),
        "{}",
        transcript(&first)
    );
}

/// A direct server's tools are described up front, however many there are.
#[test]
fn a_direct_servers_tools_are_described_up_front() {
    let api = FakeApi::start([Reply::text("done")]);
    let fixture = Fixture::new(&api);
    let server = fixture.workspace().join("few.sh");
    many_tool_server(&server, 20);
    with_mcp_server(&fixture, &server, "direct", serde_json::json!({}));

    fixture
        .print(&["-m", "test", "say hello"])
        .expect_success("micro --print");

    let tools = offered_tools(&api.request(0));
    assert!(
        tools.contains(&"mcp__demo__thing19".to_string()),
        "{tools:?}"
    );
    assert!(!tools.contains(&"tool_search".to_string()), "{tools:?}");
    assert!(tools.contains(&"codemode".to_string()), "{tools:?}");
}

/// A `codemode` script calls a server's tool, reads its whole result, and only what the script
/// returns reaches the model.
#[test]
fn a_codemode_script_calls_a_servers_tool() {
    let api = FakeApi::start([
        Reply::tool_call(
            "call-1",
            "codemode",
            serde_json::json!({
                "code": "const found = await searchTools('lookup thing');\nconst result = await tools.mcp__demo__lookup({ key: 'k' });\nreturn found[0].name + ' ' + result.structuredContent.answer;",
            }),
        ),
        Reply::text("done"),
    ]);
    let fixture = Fixture::new(&api);
    let server = fixture.workspace().join("lookup.sh");
    std::fs::write(
        &server,
        r#"#!/bin/bash
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"lookup","description":"Look up a thing by key","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"tools/call"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"a long answer"}],"structuredContent":{"answer":42}}}\n' "$id" ;;
  esac
done
"#,
    )
    .expect("write the server");
    std::fs::set_permissions(&server, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("make it runnable");
    write_mcp_servers(
        &fixture,
        serde_json::json!({ "demo": { "command": server.to_string_lossy() } }),
    );

    fixture
        .print(&["-m", "test", "look it up"])
        .expect_success("micro --print");

    let answered = transcript(&api.request(1));
    assert!(answered.contains("Script completed"), "{answered}");
    assert!(answered.contains("mcp__demo__lookup 42"), "{answered}");
    assert!(
        !answered.contains("a long answer"),
        "only what the script returned reaches the model: {answered}"
    );
}
