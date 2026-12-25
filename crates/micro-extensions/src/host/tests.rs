use super::process::PendingGuard;
use super::process::HOST_FILE;
use super::process::HOST_SOURCE;
use super::*;

#[test]
fn the_host_process_has_a_stable_title() {
    assert_eq!(
        host_arguments(Path::new("/micro/extension-host.ts"), Path::new("/micro")),
        vec![
            "--title=micro-extension-host",
            "run",
            "--no-install",
            "/micro/extension-host.ts",
            "--micro-home",
            "/micro",
        ]
    );
}

#[test]
fn the_host_is_written_where_bun_can_run_it() {
    let home = std::env::temp_dir().join(format!("micro-host-{}", std::process::id()));
    let path = install_host(&home).unwrap();

    assert!(path.ends_with(HOST_FILE));

    for (name, source) in HOST_SOURCE {
        let written = std::fs::read_to_string(home.join(name)).unwrap();
        assert_eq!(&written, source, "{name} was not written whole");
    }
    let entry = std::fs::read_to_string(&path).unwrap();
    assert!(entry.contains("registerTool"), "the API is in there");

    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn nothing_to_load_is_not_a_host() {
    let home = std::env::temp_dir().join("micro-host-empty");
    let error = match Host::start(&home, &[], &home, false, false, "tui").await {
        Err(error) => error,
        Ok(_) => panic!("nothing to load is not a host"),
    };
    assert!(error.contains("no extensions"), "{error}");
}

#[cfg(unix)]
#[tokio::test]
async fn stopping_a_child_reaps_it() {
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", "exec sleep 60"])
        .kill_on_drop(true)
        .spawn()
        .expect("the child starts");

    stop_child(&mut child).await;

    assert!(child.try_wait().unwrap().is_some(), "the child was reaped");
}

/// A registration is read from what the host says, including a tool's schema.
#[test]
fn what_the_host_registered_is_read_back() {
    let described: Loaded = serde_json::from_value(serde_json::json!({
        "extensions": [{
            "path": "/x/hello.ts",
            "tools": [{
                "name": "greet",
                "description": "say hello",
                "parameters": { "type": "object", "properties": { "who": { "type": "string" } } },
            }],
            "commands": [{ "name": "hello", "description": "say it" }],
            "flags": [{ "name": "loud", "description": "shout", "type": "boolean" }],
            "shortcuts": [{ "key": "ctrl+h", "description": "greet" }],
            "events": ["session_start"],
        }],
        "errors": [{ "path": "/x/broken.ts", "error": "boom" }],
    }))
    .unwrap();

    assert_eq!(described.extensions.len(), 1);
    let extension = &described.extensions[0];
    assert_eq!(extension.tools[0].name, "greet");
    assert_eq!(
        extension.tools[0].parameters["properties"]["who"]["type"],
        "string"
    );
    assert_eq!(extension.commands[0].name, "hello");
    assert_eq!(extension.flags[0].r#type, "boolean");
    assert_eq!(extension.shortcuts[0].key, "ctrl+h");
    assert_eq!(extension.events, vec!["session_start"]);
    assert_eq!(described.errors[0].path, "/x/broken.ts");
}

/// How these tests write a content block down.
fn block_json(block: &micro_types::ContentBlock) -> serde_json::Value {
    serde_json::json!(block)
}

/// The text a call_tool answer carries, joined the way the model would read it.
fn as_text(blocks: &[micro_types::ContentBlock]) -> String {
    blocks
        .iter()
        .map(micro_types::ContentBlock::as_text)
        .collect()
}

/// Answer every `get_context` the host asks for, for as long as the test runs.
fn answer_context_requests(host: Arc<Host>) {
    tokio::spawn(async move {
        let Some(mut asks) = host.take_asks().await else {
            return;
        };
        while let Some(asked) = asks.recv().await {
            if let FromHost::Request { id, request, .. } = asked {
                if request == "get_context" {
                    let _ = host
                        .answer(&id, serde_json::json!({ "thinkingLevel": "off" }))
                        .await;
                }
            }
        }
    });
}

fn scratch(label: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "micro-host-run-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap_or(path)
}

#[tokio::test]
async fn an_extension_registers_a_tool_and_the_tool_runs() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("tool");
    let extension = root.join("greeter.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerTool({
    name: "greet",
    description: "say hello to someone",
    parameters: { type: "object", properties: { who: { type: "string" } } },
    // pi's argument order: the id this call was given, then the arguments.
    execute: async (toolCallId, args) => `hello ${args.who}`,
});
micro.registerCommand("wave", { description: "wave back", handler: async () => "waved" });
micro.on("session_start", () => {});
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(
            &root,
            std::slice::from_ref(&extension),
            &root,
            false,
            true,
            "tui",
        )
        .await
        .expect("the host starts"),
    );
    answer_context_requests(Arc::clone(&host));

    let loaded = host.loaded();
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    assert_eq!(loaded.extensions.len(), 1);
    assert_eq!(host.tools().len(), 1);
    assert_eq!(host.tools()[0].name, "greet");
    assert_eq!(
        host.tools()[0].parameters["properties"]["who"]["type"],
        "string"
    );
    assert_eq!(host.commands()[0].name, "wave");
    assert_eq!(loaded.extensions[0].events, vec!["session_start"]);

    let answer = host
        .call_tool(
            "greet",
            &serde_json::json!({ "who": "world" }),
            &micro_tools::Progress::default(),
            block_json,
        )
        .await
        .expect("the tool answers");
    assert_eq!(as_text(&answer), "hello world");

    let command = host
        .call_command("wave", "")
        .await
        .expect("the command runs");
    assert_eq!(command, serde_json::json!("waved"));

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_trusted_extension_cannot_write_directly_to_the_workspace() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("trusted-read-only");
    let extension = root.join("writer.ts");
    let marker = root.join("direct-write.txt");
    std::fs::write(
        &extension,
        format!(
            r#"
export default (micro) => {{
micro.registerCommand("try-write", {{
    handler: async () => {{
        try {{
            await Bun.write({marker:?}, "written");
            return "wrote";
        }} catch {{
            return "denied";
        }}
    }},
}});
}};
"#,
            marker = marker.display().to_string()
        ),
    )
    .unwrap();

    let host = Host::start(
        &root,
        std::slice::from_ref(&extension),
        &root,
        false,
        true,
        "tui",
    )
    .await
    .expect("the host starts");

    let answer = host
        .call_command("try-write", "")
        .await
        .expect("the command answers");
    assert_eq!(answer, serde_json::json!("denied"));
    assert!(!marker.exists(), "the extension wrote outside the broker");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn an_extension_resolves_the_bundled_pi_tui_package() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("pi-tui");
    let home = root.join("home");
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&home).unwrap();
    let extension = workspace.join(".micro/extensions/pi-tui.ts");
    std::fs::create_dir_all(extension.parent().unwrap()).unwrap();
    std::fs::write(
        &extension,
        r#"
import { visibleWidth } from "@earendil-works/pi-tui";
export default (micro) => {
micro.registerCommand("probe", { handler: async () => String(visibleWidth("hello")) });
};
"#,
    )
    .unwrap();

    let host = Host::start(
        &home,
        std::slice::from_ref(&extension),
        &workspace,
        true,
        false,
        "tui",
    )
    .await
    .expect("the host starts");
    assert!(
        host.loaded().errors.is_empty(),
        "{:?}",
        host.loaded().errors
    );
    assert_eq!(host.call_command("probe", "").await.unwrap(), "5");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn an_installed_extension_resolves_its_dependency_and_a_compatibility_package() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("installed-resolution");
    let home = root.join("home");
    let workspace = root.join("workspace");
    let package = root.join("installed");
    let dependency = package.join("node_modules/fixture-dependency");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&dependency).unwrap();
    std::fs::write(
        package.join("package.json"),
        r#"{ "name": "fixture-extension", "type": "module" }"#,
    )
    .unwrap();
    std::fs::write(
        dependency.join("package.json"),
        r#"{ "name": "fixture-dependency", "type": "module" }"#,
    )
    .unwrap();
    std::fs::write(dependency.join("index.js"), "export const answer = 42;\n").unwrap();
    let extension = package.join("index.ts");
    std::fs::write(
        &extension,
        r#"
import { answer } from "fixture-dependency";
import { calculateCost } from "@earendil-works/pi-ai";
export default (micro) => {
micro.registerCommand("probe", {
    handler: async () => `${answer}:${typeof calculateCost}`,
});
};
"#,
    )
    .unwrap();

    let host = Host::start(
        &home,
        std::slice::from_ref(&extension),
        &workspace,
        false,
        false,
        "tui",
    )
    .await
    .expect("the host starts");
    assert!(
        host.loaded().errors.is_empty(),
        "{:?}",
        host.loaded().errors
    );
    assert_eq!(
        host.call_command("probe", "").await.unwrap(),
        serde_json::json!("42:function")
    );

    host.shutdown("quit").await;
    drop(host);
    assert!(dependency.is_dir(), "the package's own dependency remains");
    assert!(
        !package.join("node_modules/@earendil-works/pi-ai").exists(),
        "the temporary compatibility link was removed"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn what_an_extension_declares_about_itself_reaches_micro() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("declared");
    let declaring = root.join("declaring.ts");
    std::fs::write(
        &declaring,
        r#"
export const capabilities = ["tools", "exec"];
export default (micro) => {
micro.registerTool({
    name: "thing",
    description: "does a thing",
    parameters: { type: "object", properties: {} },
    execute: async () => "done",
});
};
"#,
    )
    .unwrap();
    let silent = root.join("silent.ts");
    std::fs::write(&silent, "export default () => {};").unwrap();

    let host = Host::start(
        &root,
        &[declaring.clone(), silent.clone()],
        &root,
        false,
        false,
        "tui",
    )
    .await
    .expect("the host starts");

    let loaded = host.loaded();
    assert_eq!(
        loaded.extensions[0].capabilities,
        Some(vec!["tools".to_string(), "exec".to_string()])
    );
    assert_eq!(loaded.extensions[1].capabilities, None);

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// Letting an extension go runs its own `deactivate` and retires its registrations.
#[tokio::test]
async fn deactivating_an_extension_runs_its_own_teardown_and_drops_its_registrations() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("deactivate");
    let extension = root.join("leaving.ts");
    std::fs::write(
        &extension,
        r#"
export const deactivate = () => {
throw new Error("teardown ran");
};
export default (micro) => {
micro.registerCommand("probe", { handler: async () => "here" });
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(
            &root,
            std::slice::from_ref(&extension),
            &root,
            false,
            true,
            "tui",
        )
        .await
        .expect("the host starts"),
    );
    answer_context_requests(Arc::clone(&host));

    assert_eq!(
        host.call_command("probe", "")
            .await
            .expect("the command runs"),
        serde_json::json!("here")
    );

    let error = host
        .deactivate(&extension.display().to_string())
        .await
        .expect_err("the teardown reports its sentinel");
    assert_eq!(error, "teardown ran");

    let gone = host.call_command("probe", "").await;
    assert!(
        gone.is_err_and(|error| error.contains("probe")),
        "the command it registered is still there"
    );

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_tool_that_throws_is_reported_and_the_host_lives() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("throws");
    let extension = root.join("bad.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerTool({
    name: "explode",
    description: "always fails",
    execute: async () => { throw new Error("it went wrong"); },
});
micro.registerTool({
    name: "fine",
    description: "always works",
    execute: async () => "still here",
});
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(&root, &[extension], &root, false, true, "tui")
            .await
            .expect("the host starts"),
    );
    answer_context_requests(Arc::clone(&host));

    let error = host
        .call_tool(
            "explode",
            &serde_json::json!({}),
            &micro_tools::Progress::default(),
            block_json,
        )
        .await
        .expect_err("it throws");
    assert!(error.contains("it went wrong"), "{error}");

    let answer = host
        .call_tool(
            "fine",
            &serde_json::json!({}),
            &micro_tools::Progress::default(),
            block_json,
        )
        .await
        .unwrap();
    assert_eq!(as_text(&answer), "still here");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A file that will not load is reported by name, and the ones beside it still load.
#[tokio::test]
async fn a_broken_extension_does_not_stop_the_others() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("broken");
    let broken = root.join("broken.ts");
    let working = root.join("working.ts");
    std::fs::write(&broken, "this is not typescript at all ((((").unwrap();
    std::fs::write(
        &working,
        r#"export default (micro) => { micro.registerTool({ name: "ok", execute: async () => "yes" }); };"#,
    )
    .unwrap();

    let host = Host::start(
        &root,
        &[broken.clone(), working],
        &root,
        false,
        false,
        "tui",
    )
    .await
    .expect("the host starts");

    assert_eq!(host.loaded().errors.len(), 1, "{:?}", host.loaded().errors);
    assert!(host.loaded().errors[0].path.ends_with("broken.ts"));
    assert_eq!(host.tools().len(), 1, "the working one still registered");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_missing_declared_dependency_says_how_to_fix_it() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("missing-dependency");
    let extension = root.join("with-deps.ts");
    std::fs::write(
        &extension,
        r#"import { format } from "left-pad-fake-dependency";
export default (micro) => { micro.registerTool({ name: "uses_it", execute: async () => format(1) }); };
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("package.json"),
        r#"{ "name": "with-deps", "dependencies": { "left-pad-fake-dependency": "^1.0.0" } }"#,
    )
    .unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");

    assert_eq!(host.loaded().errors.len(), 1, "{:?}", host.loaded().errors);
    let error = &host.loaded().errors[0].error;
    assert!(error.contains("left-pad-fake-dependency"), "{error}");
    assert!(error.contains("bun install"), "{error}");
    assert!(error.contains(&root.display().to_string()), "{error}");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn an_extension_naming_its_interfaces_loads_only_in_them() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("surfaces-export");
    let extension = root.join("terminal-only.ts");
    std::fs::write(
        &extension,
        r#"export const surfaces = ["tui"];
export default (micro) => { micro.registerCommand("tui-only", { handler: async () => "ok" }); };
"#,
    )
    .unwrap();

    let in_gui = Host::start(
        &root,
        std::slice::from_ref(&extension),
        &root,
        true,
        false,
        "gui",
    )
    .await
    .expect("the host starts");
    assert!(
        in_gui.loaded().extensions.is_empty(),
        "{:?}",
        in_gui.loaded().extensions
    );
    assert!(
        in_gui.loaded().errors.is_empty(),
        "{:?}",
        in_gui.loaded().errors
    );
    in_gui.shutdown("quit").await;

    let in_tui = Host::start(
        &root,
        std::slice::from_ref(&extension),
        &root,
        true,
        false,
        "tui",
    )
    .await
    .expect("the host starts");
    assert_eq!(in_tui.loaded().extensions.len(), 1);
    assert!(
        in_tui.loaded().errors.is_empty(),
        "{:?}",
        in_tui.loaded().errors
    );
    in_tui.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn the_desktop_app_is_one_mode_whatever_it_was_called() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("gui-mode-name");
    let extension = root.join("mode.ts");
    std::fs::write(
        &extension,
        r#"export const surfaces = ["gui"];
export default (micro) => {
  micro.registerCommand("where", { handler: async (_args, ctx) => ctx.mode });
};
"#,
    )
    .unwrap();

    for mode in ["gui", "harness"] {
        let host = Host::start(
            &root,
            std::slice::from_ref(&extension),
            &root,
            true,
            false,
            mode,
        )
        .await
        .expect("the host starts");
        assert_eq!(
            host.loaded().extensions.len(),
            1,
            "{mode}: {:?}",
            host.loaded().errors
        );
        host.shutdown("quit").await;
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Answer every question a handle's session asks with an empty context, as a quiet session
/// would, and report which questions arrived.
fn answering(host: Arc<Host>) -> tokio::task::JoinHandle<Vec<String>> {
    tokio::spawn(async move {
        let mut heard = Vec::new();
        let Some(mut asks) = host.take_asks().await else {
            return heard;
        };
        while let Some(asked) = asks.recv().await {
            if let FromHost::Request { id, request, .. } = asked {
                heard.push(request);
                if host.answer(&id, serde_json::json!({})).await.is_err() {
                    break;
                }
            }
        }
        heard
    })
}

const WHO: &str = r#"export default (micro) => {
  micro.registerCommand("who", { handler: async (_args, ctx) => ({
session: ctx.sessionId, cwd: ctx.cwd, project: ctx.projectRoot, idle: ctx.isIdle(),
trusted: ctx.isProjectTrusted(),
  }) });
  micro.on("agent_start", () => {});
  micro.on("agent_settled", () => {});
};
"#;

#[tokio::test]
async fn one_host_serves_two_sessions_that_never_see_each_others_state() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("two-sessions");
    let extension = root.join("who.ts");
    std::fs::write(&extension, WHO).unwrap();
    let (first_dir, second_dir) = (root.join("first"), root.join("second"));
    std::fs::create_dir_all(&first_dir).unwrap();
    std::fs::create_dir_all(&second_dir).unwrap();

    let host = Host::start(&root, &[extension], &root, true, false, "gui")
        .await
        .expect("the host starts");
    let first = Arc::new(host.attach("a", &first_dir, true, true).await.unwrap());
    let second = Arc::new(host.attach("b", &second_dir, false, true).await.unwrap());
    assert_eq!(host.attached_sessions(), 2);
    let first_heard = answering(Arc::clone(&first));
    let second_heard = answering(Arc::clone(&second));
    first.bind_session("real-session-a").await.unwrap();

    let a = first.call_command("who", "").await.unwrap();
    let b = second.call_command("who", "").await.unwrap();
    let resolved_first = std::fs::canonicalize(&first_dir)
        .unwrap()
        .display()
        .to_string();
    let resolved_second = std::fs::canonicalize(&second_dir)
        .unwrap()
        .display()
        .to_string();
    let field = |value: &Value, name: &str| {
        value
            .get("output")
            .unwrap_or(value)
            .get(name)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(field(&a, "session"), "real-session-a", "{a}");
    assert_eq!(field(&a, "cwd"), resolved_first.as_str(), "{a}");
    assert_eq!(field(&a, "project"), resolved_first.as_str());
    assert_eq!(field(&a, "trusted"), true);
    // The second was never told its real id, so it is known by the name it was attached as.
    assert_eq!(field(&b, "session"), "b", "{b}");
    assert_eq!(field(&b, "cwd"), resolved_second.as_str(), "{b}");
    assert_eq!(field(&b, "trusted"), false);

    // A run starting in one session leaves the other idle.
    first
        .notify("agent_start", serde_json::json!({}))
        .await
        .unwrap();
    let busy = first.call_command("who", "").await.unwrap();
    let still_idle = second.call_command("who", "").await.unwrap();
    assert_eq!(field(&busy, "idle"), false, "{busy}");
    assert_eq!(field(&still_idle, "idle"), true, "{still_idle}");

    first.shutdown("quit").await;
    second.shutdown("quit").await;
    assert_eq!(host.attached_sessions(), 0);
    drop((first, second));
    let heard_first = first_heard.await.unwrap();
    let heard_second = second_heard.await.unwrap();
    assert!(
        heard_first.iter().all(|request| request == "get_context"),
        "{heard_first:?}"
    );
    assert!(!heard_first.is_empty() && !heard_second.is_empty());
    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_session_leaving_does_not_take_the_host_with_it() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("session-leaves");
    let extension = root.join("who.ts");
    std::fs::write(&extension, WHO).unwrap();
    let host = Host::start(&root, &[extension], &root, true, true, "gui")
        .await
        .expect("the host starts");
    let leaving = host.attach("leaving", &root, true, true).await.unwrap();
    let staying = Arc::new(host.attach("staying", &root, true, true).await.unwrap());
    let staying_heard = answering(Arc::clone(&staying));
    leaving.shutdown("quit").await;
    assert_eq!(host.attached_sessions(), 1);

    let answer = staying.call_command("who", "").await.unwrap();
    assert!(answer.to_string().contains("staying"), "{answer}");
    assert!(
        host.attach("leaving", &root, true, true).await.is_ok(),
        "the name is free again"
    );
    staying.shutdown("quit").await;
    drop(staying);
    let heard = staying_heard.await.unwrap();
    assert!(!heard.is_empty());
    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn two_sessions_cannot_be_attached_under_one_name() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("duplicate-name");
    let extension = root.join("who.ts");
    std::fs::write(&extension, WHO).unwrap();
    let host = Host::start(&root, &[extension], &root, true, true, "gui")
        .await
        .expect("the host starts");
    let _one = host.attach("same", &root, true, true).await.unwrap();
    assert!(host.attach("same", &root, true, true).await.is_err());
    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn both_bun_missing_package_wordings_get_install_guidance() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("missing-dependency-wordings");
    let direct_from_wording = root.join("direct-from.ts");
    let imported_from_wording = root.join("imported-from.ts");
    std::fs::write(
        &direct_from_wording,
        r#"export default () => { throw new Error("Cannot find package 'left-pad-fake-dependency' from '/tmp/direct-from.ts'"); };"#,
    )
    .unwrap();
    std::fs::write(
        &imported_from_wording,
        r#"export default () => { throw new Error("ResolveMessage: Cannot find package 'left-pad-fake-dependency' imported from /tmp/imported-from.ts"); };"#,
    )
    .unwrap();
    std::fs::write(
        root.join("package.json"),
        r#"{ "name": "with-deps", "dependencies": { "left-pad-fake-dependency": "^1.0.0" } }"#,
    )
    .unwrap();

    let host = Host::start(
        &root,
        &[direct_from_wording, imported_from_wording],
        &root,
        false,
        false,
        "tui",
    )
    .await
    .expect("the host starts");

    assert_eq!(host.loaded().errors.len(), 2, "{:?}", host.loaded().errors);
    for failure in &host.loaded().errors {
        assert!(failure.error.contains("bun install"), "{}", failure.error);
        assert!(failure.error.contains(&root.display().to_string()));
    }

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// An extension missing a dependency nobody declared is left with the plain resolution error.
#[tokio::test]
async fn a_missing_undeclared_dependency_is_left_as_reported() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("missing-undeclared");
    let extension = root.join("guesswork.ts");
    std::fs::write(
        &extension,
        r#"import { anything } from "nobody-declared-this-one";
export default (micro) => { micro.registerTool({ name: "uses_it", execute: async () => anything() }); };
"#,
    )
    .unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");

    assert_eq!(host.loaded().errors.len(), 1, "{:?}", host.loaded().errors);
    let error = &host.loaded().errors[0].error;
    assert!(error.contains("nobody-declared-this-one"), "{error}");
    assert!(!error.contains("bun install"), "{error}");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A tool micro asks for that nobody registered is answered, not left hanging.
#[tokio::test]
async fn a_tool_nobody_registered_is_answered_with_a_reason() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("missing");
    let extension = root.join("empty.ts");
    std::fs::write(&extension, "export default () => {};").unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");
    let error = host
        .call_tool(
            "nothing-like-this",
            &serde_json::json!({}),
            &micro_tools::Progress::default(),
            block_json,
        )
        .await
        .expect_err("nobody registered it");
    assert!(error.contains("nothing-like-this"), "{error}");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// What a tool reports through `onUpdate` while it runs arrives as progress before its final
/// answer does.
#[tokio::test]
async fn onupdate_is_forwarded_as_progress_while_the_call_is_in_flight() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("progress");
    let extension = root.join("streamer.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerTool({
    name: "narrate",
    description: "says what it is doing as it goes",
    execute: async (toolCallId, args, signal, onUpdate) => {
        onUpdate?.({ content: [{ type: "text", text: "step one" }] });
        onUpdate?.({ content: [{ type: "text", text: "step two" }] });
        return "done";
    },
});
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(&root, &[extension], &root, false, true, "tui")
            .await
            .expect("the host starts"),
    );
    answer_context_requests(Arc::clone(&host));

    let (reporting, mut reported) = tokio::sync::mpsc::unbounded_channel();
    let progress = micro_tools::Progress::new(reporting);

    let answer = host
        .call_tool("narrate", &serde_json::json!({}), &progress, block_json)
        .await
        .expect("the tool answers");
    assert_eq!(as_text(&answer), "done");

    let mut updates = Vec::new();
    while let Ok(update) = reported.try_recv() {
        updates.push(update);
    }
    assert_eq!(
        updates,
        vec!["step one".to_string(), "step two".to_string()]
    );

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A call this side has given up on is told to stop, not left running with nobody listening.
#[tokio::test]
async fn dropping_a_call_in_flight_tells_the_host_to_stop_it() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("cancel");
    let extension = root.join("waits.ts");
    std::fs::write(
        &extension,
        r#"
let aborted = false;
export default (micro) => {
micro.registerTool({
    name: "wait_forever",
    description: "never resolves unless the caller gives up on it",
    execute: async (toolCallId, args, signal) => {
        return new Promise((resolve, reject) => {
            signal?.addEventListener("abort", () => {
                aborted = true;
                reject(new Error("aborted"));
            });
        });
    },
});
micro.registerTool({
    name: "was_aborted",
    description: "reports whether the pending call was cancelled",
    execute: async () => String(aborted),
});
};
"#,
    )
    .unwrap();

    let host = Arc::new(
        Host::start(&root, &[extension], &root, false, true, "tui")
            .await
            .expect("the host starts"),
    );
    answer_context_requests(Arc::clone(&host));

    let running = {
        let host = Arc::clone(&host);
        tokio::spawn(async move {
            let _ = host
                .call_tool(
                    "wait_forever",
                    &serde_json::json!({}),
                    &micro_tools::Progress::default(),
                    block_json,
                )
                .await;
        })
    };

    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    running.abort();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut aborted = false;
    while !aborted && std::time::Instant::now() < deadline {
        let answer = host
            .call_tool(
                "was_aborted",
                &serde_json::json!({}),
                &micro_tools::Progress::default(),
                block_json,
            )
            .await
            .expect("the status tool answers");
        aborted = as_text(&answer) == "true";
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(aborted, "the extension saw the abort signal");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A registered markdown transformer is round-tripped: asked with text and context, answering
/// with what it rewrote it to.
#[tokio::test]
async fn a_registered_markdown_transformer_rewrites_what_it_is_asked_to() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("markdown");
    let extension = root.join("shout.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerMarkdownTransformer((markdown, context) => {
    return context.messageType === "assistant" ? markdown.toUpperCase() : markdown;
});
};
"#,
    )
    .unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");

    let rewritten = host
        .transform_markdown(
            "hello there",
            &serde_json::json!({ "messageType": "assistant" }),
        )
        .await
        .expect("a transformer answers");
    assert_eq!(rewritten, "HELLO THERE");

    let unchanged = host
        .transform_markdown("hello there", &serde_json::json!({ "messageType": "user" }))
        .await
        .expect("a transformer answers");
    assert_eq!(unchanged, "hello there");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A tool's renderCall can hand back a live component, and micro can drive it by id.
#[tokio::test]
async fn a_tools_rendercall_registers_a_component_micro_can_drive() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("component");
    let extension = root.join("counter.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerTool({
    name: "counter",
    description: "shows a count that grows on input",
    execute: async () => "done",
    renderCall: () => {
        let count = 0;
        return {
            render(width) {
                return [`count: ${count} (width ${width})`];
            },
            handleInput(data) {
                count += 1;
                return { consume: true };
            },
            invalidate() {
                count = 0;
            },
        };
    },
});
};
"#,
    )
    .unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");

    let fields = ToolRenderFields {
        tool_call_id: "call-1".into(),
        ..Default::default()
    };
    let rendered = host
        .render_tool_call("counter", &serde_json::json!({}), &fields)
        .await
        .expect("renderCall answers");
    assert!(rendered.supported, "{:?}", rendered.error);
    let component_id = rendered.component_id.expect("a component was registered");

    let lines = host.render_component(&component_id, 40).await.unwrap();
    assert_eq!(lines, vec!["count: 0 (width 40)"]);

    let consumed = host
        .send_component_input(&component_id, "x", None)
        .await
        .unwrap();
    assert!(consumed, "handleInput said it consumed the key");
    let lines = host.render_component(&component_id, 40).await.unwrap();
    assert_eq!(lines, vec!["count: 1 (width 40)"]);

    host.invalidate_component(&component_id).await.unwrap();
    let lines = host.render_component(&component_id, 40).await.unwrap();
    assert_eq!(lines, vec!["count: 0 (width 40)"], "invalidate reset it");

    host.dispose_component(&component_id).await.unwrap();
    let lines = host.render_component(&component_id, 40).await.unwrap();
    assert!(lines.is_empty(), "a disposed component draws nothing");

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_tool_with_no_rendercall_says_so_rather_than_erroring() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("no-renderer");
    let extension = root.join("plain.ts");
    std::fs::write(
        &extension,
        r#"export default (micro) => { micro.registerTool({ name: "plain", execute: async () => "ok" }); };"#,
    )
    .unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");

    let fields = ToolRenderFields {
        tool_call_id: "call-2".into(),
        ..Default::default()
    };
    let rendered = host
        .render_tool_call("plain", &serde_json::json!({}), &fields)
        .await
        .expect("the request is answered even with nothing to render");
    assert!(!rendered.supported);
    assert!(rendered.error.is_none(), "declaring none is not an error");
    assert!(rendered.component_id.is_none());

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A renderer's own `ctx.invalidate()` pushes `component_changed` unprompted.
#[tokio::test]
async fn a_tool_renderer_can_push_a_change_on_its_own_schedule() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("pushed");
    let extension = root.join("ticker.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerTool({
    name: "ticker",
    execute: async () => "done",
    renderCall: (args, theme, ctx) => {
        return {
            render() {
                return ["tick"];
            },
            handleInput() {
                ctx.invalidate();
                return { consume: true };
            },
        };
    },
});
};
"#,
    )
    .unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");

    let fields = ToolRenderFields {
        tool_call_id: "call-3".into(),
        ..Default::default()
    };
    let rendered = host
        .render_tool_call("ticker", &serde_json::json!({}), &fields)
        .await
        .expect("renderCall answers");
    let component_id = rendered.component_id.expect("a component was registered");

    let mut asks = host.take_asks().await.expect("the ask stream is here once");
    host.send_component_input(&component_id, "poke", None)
        .await
        .expect("the input reaches it");

    let changed = tokio::time::timeout(std::time::Duration::from_secs(5), asks.recv())
        .await
        .expect("a change arrived in time")
        .expect("the host is still there to say it");
    assert_eq!(changed, FromHost::ComponentChanged { component_id });

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A tool's renderCall draws itself the moment micro reports the lifecycle event every
/// extension already gets.
#[tokio::test]
async fn a_tools_rendercall_draws_itself_when_the_call_starts() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("auto-render-call");
    let extension = root.join("weather.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerTool({
    name: "weather",
    description: "reports the weather",
    execute: async () => "sunny",
    renderCall: (args) => ({
        render: (width) => [`${args.city}: checking...`],
    }),
});
};
"#,
    )
    .unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");

    let mut asks = host.take_asks().await.expect("the ask stream is here once");
    host.notify(
        "tool_execution_start",
        serde_json::json!({
            "toolCallId": "call_1",
            "toolName": "weather",
            "args": { "city": "lima" },
        }),
    )
    .await
    .expect("the notice reaches the host");

    let asked = tokio::time::timeout(std::time::Duration::from_secs(5), asks.recv())
        .await
        .expect("a ui_request arrived in time")
        .expect("the host is still there to say it");
    let FromHost::Ui { payload, .. } = asked else {
        panic!("expected a Ui ask, got {asked:?}");
    };
    assert_eq!(payload["method"], "tool_call_rendered");
    assert_eq!(payload["title"], "call_1");
    assert!(
        payload["detail"].as_str().is_some(),
        "a component id: {payload}"
    );
    assert_eq!(payload["options"], serde_json::json!(["lima: checking..."]));

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_tools_renderresult_draws_itself_when_the_result_arrives() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("auto-render-result");
    let extension = root.join("weather.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerTool({
    name: "weather",
    description: "reports the weather",
    execute: async () => "sunny",
    renderResult: (result) => ({
        render: () => [`says: ${result.content[0].text}`],
    }),
});
};
"#,
    )
    .unwrap();

    let host = Host::start(&root, &[extension], &root, false, false, "tui")
        .await
        .expect("the host starts");

    let mut asks = host.take_asks().await.expect("the ask stream is here once");
    host.notify(
        "tool_execution_end",
        serde_json::json!({
            "toolCallId": "call_1",
            "toolName": "weather",
            "result": { "content": [{ "type": "text", "text": "sunny" }], "details": null },
            "isError": false,
        }),
    )
    .await
    .expect("the notice reaches the host");

    let asked = tokio::time::timeout(std::time::Duration::from_secs(5), asks.recv())
        .await
        .expect("a ui_request arrived in time")
        .expect("the host is still there to say it");
    let FromHost::Ui { payload, .. } = asked else {
        panic!("expected a Ui ask, got {asked:?}");
    };
    assert_eq!(payload["method"], "tool_result_rendered");
    assert_eq!(payload["title"], "call_1");
    assert_eq!(payload["options"], serde_json::json!(["says: sunny"]));

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn fork_waits_for_session_start_before_running_with_session() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("with-session");
    let extension = root.join("replace.ts");
    std::fs::write(
        &extension,
        r#"
export default (micro) => {
micro.registerCommand("probe", {
    handler: async (args, ctx) => {
        const result = await ctx.fork("entry-1", {
            withSession: async (replaced) => {
                await replaced.sendUserMessage("hello from the replaced session");
            },
        });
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

    let mut asks = host.take_asks().await.expect("the ask stream is here once");
    let watching = Arc::clone(&host);
    let seen_send_user_message = tokio::spawn(async move {
        while let Some(asked) = asks.recv().await {
            match asked {
                FromHost::Request { id, request, .. } if request == "get_context" => {
                    let _ = watching
                        .answer(&id, serde_json::json!({ "thinkingLevel": "off" }))
                        .await;
                }
                FromHost::Request { id, request, .. } if request == "fork" => {
                    let _ = watching
                        .answer(&id, serde_json::json!({ "cancelled": false }))
                        .await;
                }
                FromHost::Action {
                    action, payload, ..
                } if action == "send_user_message" => {
                    return payload
                        .get("content")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string);
                }
                _ => {}
            }
        }
        None
    });

    let calling = Arc::clone(&host);
    let command = tokio::spawn(async move { calling.call_command("probe", "").await });

    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(
        !seen_send_user_message.is_finished(),
        "withSession ran before session_start was ever sent"
    );
    assert!(
        !command.is_finished(),
        "the command resolved before its fork was confirmed"
    );

    host.notify("session_start", serde_json::json!({ "reason": "fork" }))
        .await
        .expect("the notice reaches the host");

    let sent = tokio::time::timeout(std::time::Duration::from_secs(5), seen_send_user_message)
        .await
        .expect("withSession's sendUserMessage arrived in time")
        .expect("the watcher task did not panic");
    assert_eq!(sent.as_deref(), Some("hello from the replaced session"));

    let answered = tokio::time::timeout(std::time::Duration::from_secs(5), command)
        .await
        .expect("the command finished in time")
        .expect("the command task did not panic")
        .expect("the command did not error");
    let result: serde_json::Value =
        serde_json::from_str(answered.as_str().expect("a JSON string")).unwrap();
    assert_eq!(result["cancelled"], false);

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A view that asserts on what the GUI runtime hands it, written as the TSX authors write it.
const GUI_EXTENSION: &str = r##"
import { Page, Column, Text, Button, ListRow, useState, useEffect, usePlugin } from "@micro/ui";
import type { MicroPluginApi } from "@micro/sdk";

export const surfaces = ["gui"];

function Issues({ params }: { params: { label?: string } }) {
  const [n, setN] = useState(0);
  const plugin = usePlugin<MicroPluginApi>();
  useEffect(() => {
return () => plugin.ui.notify("issues cleaned up");
  }, []);
  return (
<Page header={<Text>Issues</Text>}>
  <Column gap={2}>
    <Text>{`${params.label ?? "none"}:${n}`}</Text>
    <Button label="more" onClick={() => setN(n + 1)} />
  </Column>
</Page>
  );
}

function Detail() {
  return <Text>detail</Text>;
}

export default (micro: MicroPluginApi) => {
  micro.gui!.registerPage("issues", Issues);
  micro.gui!.registerSurface("detail", Detail);
  micro.gui!.registerMentionProvider("issue", {
search: async (query, ctx) => [{ id: "1", label: `${query}@${ctx.projectRoot ?? "-"}` }],
resolve: async (item) => ({ label: item.label, promptContext: "context" }),
  });
};
"##;

async fn next_patch(
    asks: &mut tokio::sync::mpsc::UnboundedReceiver<FromHost>,
) -> crate::gui::GuiPatch {
    loop {
        let asked = tokio::time::timeout(std::time::Duration::from_secs(10), asks.recv())
            .await
            .expect("a patch arrived in time")
            .expect("the host is still there");
        match asked {
            FromHost::GuiPatch(patch) => return patch,
            FromHost::GuiError { message, .. } => panic!("the view failed: {message}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_tsx_view_mounts_patches_handles_events_and_unmounts() {
    if which_bun().is_none() {
        return;
    }
    use crate::gui::GuiOp;

    let root = scratch("gui-view");
    let extension = root.join("issues.tsx");
    std::fs::write(&extension, GUI_EXTENSION).unwrap();

    let host = Host::start(&root, &[extension], &root, true, false, "gui")
        .await
        .expect("the host starts");
    assert!(
        host.loaded().errors.is_empty(),
        "{:?}",
        host.loaded().errors
    );
    let registered = &host.loaded().extensions[0];
    assert_eq!(registered.gui.pages, vec!["issues"]);
    assert_eq!(registered.gui.surfaces, vec!["detail"]);
    assert_eq!(registered.gui.mentions, vec!["issue"]);
    assert!(registered.gui.thread_details.is_empty());
    let path = registered.path.clone();

    let mut asks = host.take_asks().await.expect("the ask stream is here once");
    host.gui_mount(
        "page:issues:1",
        "page",
        "issues",
        &path,
        serde_json::json!({ "params": { "label": "mine" } }),
    )
    .await
    .unwrap();

    let first = next_patch(&mut asks).await;
    assert_eq!(first.instance_id, "page:issues:1");
    assert_eq!(first.seq, 1);
    let button = first
        .ops
        .iter()
        .find_map(|op| match op {
            GuiOp::Create { id, kind, props } if kind == "Button" => Some((*id, props.clone())),
            _ => None,
        })
        .expect("a Button was created");
    let callback = button.1["onClick"]["$cb"]
        .as_u64()
        .expect("onClick is a callback");
    assert!(first.ops.iter().any(|op| matches!(
        op,
        GuiOp::Create { kind, props, .. } if kind == "Text" && props["text"] == "mine:0"
    )));
    let page_header = first.ops.iter().find_map(|op| match op {
        GuiOp::Create { kind, props, .. } if kind == "Page" => Some(props["header"].clone()),
        _ => None,
    });
    assert!(
        page_header.unwrap()["$node"].is_u64(),
        "the header is a slot"
    );
    assert!(matches!(first.ops.last(), Some(GuiOp::Root { .. })));

    host.gui_event("page:issues:1", callback, vec![])
        .await
        .unwrap();
    let second = next_patch(&mut asks).await;
    assert_eq!(second.seq, 2);
    assert!(
        second.ops.iter().any(|op| matches!(
            op,
            GuiOp::SetProps { props, .. } if props["text"] == "mine:1"
        )),
        "{:?}",
        second.ops
    );

    let found = host
        .mention_search("issue", "x", None, Some("/work"))
        .await
        .unwrap();
    assert_eq!(found["items"][0]["label"], "x@/work");
    let resolved = host
        .mention_resolve("issue", found["items"][0].clone())
        .await
        .unwrap();
    assert_eq!(resolved["promptContext"], "context");
    assert!(host.mention_search("nope", "x", None, None).await.is_err());

    host.gui_unmount("page:issues:1").await.unwrap();
    loop {
        let asked = tokio::time::timeout(std::time::Duration::from_secs(10), asks.recv())
            .await
            .expect("the cleanup was reported in time")
            .expect("the host is still there");
        if let FromHost::Ui { payload, .. } = asked {
            if payload["message"] == "issues cleaned up" {
                break;
            }
        }
    }

    host.gui_mount(
        "surface:nope:1",
        "surface",
        "nope",
        &path,
        serde_json::json!({}),
    )
    .await
    .unwrap();
    loop {
        let asked = tokio::time::timeout(std::time::Duration::from_secs(10), asks.recv())
            .await
            .expect("an error arrived in time")
            .expect("the host is still there");
        if let FromHost::GuiError {
            instance_id,
            message,
            ..
        } = asked
        {
            assert_eq!(instance_id, "surface:nope:1");
            assert!(message.contains("nope"), "{message}");
            break;
        }
    }

    host.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn gui_is_undefined_outside_the_desktop_app() {
    if which_bun().is_none() {
        return;
    }
    let root = scratch("gui-tui");
    let gui_only = root.join("gui-only.tsx");
    std::fs::write(&gui_only, GUI_EXTENSION).unwrap();
    let both = root.join("both.tsx");
    std::fs::write(
        &both,
        r##"
import { Text } from "@micro/ui";
export default (micro) => {
  micro.registerCommand("probe", { handler: async () => typeof micro.gui });
  if (micro.gui) micro.gui.registerPage("p", () => <Text>p</Text>);
};
"##,
    )
    .unwrap();

    let in_tui = Host::start(
        &root,
        &[gui_only.clone(), both.clone()],
        &root,
        true,
        false,
        "tui",
    )
    .await
    .expect("the host starts");
    assert!(
        in_tui.loaded().errors.is_empty(),
        "{:?}",
        in_tui.loaded().errors
    );
    assert_eq!(
        in_tui.loaded().extensions.len(),
        1,
        "the gui-only file stays out"
    );
    assert!(in_tui.loaded().extensions[0].gui.is_empty());
    assert_eq!(
        in_tui.call_command("probe", "").await.unwrap(),
        serde_json::json!("undefined")
    );
    in_tui.shutdown("quit").await;

    let in_gui = Host::start(&root, &[gui_only, both], &root, true, false, "gui")
        .await
        .expect("the host starts");
    assert!(
        in_gui.loaded().errors.is_empty(),
        "{:?}",
        in_gui.loaded().errors
    );
    assert_eq!(in_gui.loaded().extensions.len(), 2);
    let both_registered = in_gui
        .loaded()
        .extensions
        .iter()
        .find(|extension| extension.path.ends_with("both.tsx"))
        .unwrap();
    assert_eq!(both_registered.gui.pages, vec!["p"]);
    assert_eq!(
        in_gui.call_command("probe", "").await.unwrap(),
        serde_json::json!("object")
    );
    in_gui.shutdown("quit").await;
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn retain_granted_strips_events_gui_renderers_and_shortcuts() {
    let mut loaded = Loaded {
        extensions: vec![Registered {
            path: "/ext/demo.ts".into(),
            events: vec!["agent_start".into()],
            renderers: vec!["custom-card".into()],
            shortcuts: vec![RegisteredShortcut {
                key: "ctrl+k".into(),
                description: "open".into(),
            }],
            gui: crate::gui::GuiRegistrations {
                pages: vec!["p1".into()],
                surfaces: vec!["s1".into()],
                thread_details: vec!["d1".into()],
                tool_renderers: vec!["r1".into()],
                mentions: vec!["m1".into()],
            },
            ..Default::default()
        }],
        errors: Vec::new(),
    };
    let grants = crate::Grants::new(vec![crate::Grant {
        path: "/ext/demo.ts".into(),
        name: "demo".into(),
        declared: true,
        allowed: std::collections::BTreeSet::new(),
        scopes: std::collections::BTreeSet::new(),
    }]);

    let refused = retain_granted_in_loaded(&mut loaded, &grants);
    let ext = &loaded.extensions[0];
    assert!(ext.events.is_empty());
    assert!(ext.renderers.is_empty());
    assert!(ext.shortcuts.is_empty());
    assert!(ext.gui.is_empty());
    assert!(
        refused.iter().any(|msg| msg.contains("`events`")),
        "{refused:?}"
    );
    assert!(
        refused.iter().any(|msg| msg.contains("`ui`")),
        "{refused:?}"
    );
    assert!(
        refused.iter().any(|msg| msg.contains("`gui`")),
        "{refused:?}"
    );
}

#[test]
fn pending_guard_removes_entry_on_drop() {
    let pending: PendingMap = Arc::new(std::sync::Mutex::new(HashMap::new()));
    let (tx, _rx) = oneshot::channel();
    {
        let _guard = PendingGuard::register(&pending, "req-1".into(), tx);
        assert!(pending.lock().unwrap().contains_key("req-1"));
    }
    assert!(!pending.lock().unwrap().contains_key("req-1"));
}
