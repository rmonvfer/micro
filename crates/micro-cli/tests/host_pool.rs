//! Sessions share the extension hosts the pool starts.
//!
//! One test, because it sets the directory micro keeps its data in for the whole process.

use micro_extensions::FromHost;
use micro_extensions::Host;
use micro_runtime::host_pool::HostPool;
use micro_runtime::host_pool::PoolKey;
use serde_json::json;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

const WHO: &str = r#"export default (micro) => {
  micro.registerCommand("who", { handler: async (_args, ctx) => ({
    session: ctx.sessionId, cwd: ctx.cwd, mode: ctx.mode,
  }) });
};
"#;

/// Answer a session's questions with an empty context so its commands do not wait on micro.
fn answering(host: Arc<Host>) {
    tokio::spawn(async move {
        let Some(mut asks) = host.take_asks().await else {
            return;
        };
        while let Some(asked) = asks.recv().await {
            if let FromHost::Request { id, .. } = asked
                && host.answer(&id, json!({})).await.is_err()
            {
                break;
            }
        }
    });
}

fn output(value: &Value) -> &Value {
    value.get("output").unwrap_or(value)
}

#[tokio::test]
async fn projects_share_the_global_host_unless_they_bring_plugins_of_their_own() {
    if micro_extensions::which_bun().is_none() {
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("data");
    std::fs::create_dir_all(data.join("extensions")).unwrap();
    std::fs::write(data.join("extensions/who.ts"), WHO).unwrap();
    // SAFETY: this is the only test in this process, and it sets the variable before anything
    // reads it.
    unsafe { std::env::set_var("MICRO_DIR", &data) };

    let global = vec![data.join("extensions/who.ts").canonicalize().unwrap()];
    let local = directory.path().join("app/.micro/extensions/local.ts");
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    std::fs::write(&local, WHO).unwrap();
    let with_local: Vec<PathBuf> = vec![local.canonicalize().unwrap(), global[0].clone()];
    let (one, two, three) = (
        directory.path().join("one"),
        directory.path().join("two"),
        directory.path().join("app"),
    );
    for root in [&one, &two] {
        std::fs::create_dir_all(root).unwrap();
    }

    let pool = HostPool::new("gui");
    let settings = micro_config::Settings::default();
    let first = pool
        .attach(
            &one,
            global.clone(),
            global.clone(),
            true,
            true,
            &settings,
            &[],
        )
        .await
        .expect("an attachment");
    let second = pool
        .attach(
            &two,
            global.clone(),
            global.clone(),
            false,
            true,
            &settings,
            &[],
        )
        .await
        .expect("an attachment");
    assert_eq!(first.pooled.key, PoolKey::Global);
    assert_eq!(second.pooled.key, PoolKey::Global);
    assert_eq!(pool.hosts().await.len(), 1, "two projects, one process");
    assert_eq!(first.pooled.host.attached_sessions(), 2);

    let own = pool
        .attach(
            &three,
            with_local.clone(),
            global.clone(),
            true,
            true,
            &settings,
            &[],
        )
        .await
        .expect("an attachment");
    assert_eq!(own.pooled.key, PoolKey::Project(three.clone()));
    assert_eq!(pool.hosts().await.len(), 2);
    assert!(
        own.pooled
            .host
            .loaded()
            .extensions
            .iter()
            .any(|extension| extension.path.ends_with("local.ts")),
        "the project's own plugin is loaded beside the global one"
    );
    assert!(
        !first
            .pooled
            .host
            .loaded()
            .extensions
            .iter()
            .any(|extension| extension.path.ends_with("local.ts")),
        "and the global host does not load it"
    );

    answering(Arc::clone(&first.host));
    answering(Arc::clone(&second.host));
    first.host.bind_session("real-one").await.unwrap();
    let a = first.host.call_command("who", "").await.unwrap();
    let b = second.host.call_command("who", "").await.unwrap();
    assert_eq!(output(&a)["mode"], "gui", "{a}");
    assert_eq!(output(&a)["session"], "real-one", "{a}");
    assert_eq!(
        output(&a)["cwd"],
        one.canonicalize().unwrap().display().to_string().as_str(),
        "{a}"
    );
    assert_eq!(
        output(&b)["cwd"],
        two.canonicalize().unwrap().display().to_string().as_str(),
        "{b}"
    );

    first.host.shutdown("quit").await;
    assert_eq!(second.pooled.host.attached_sessions(), 1);
}
