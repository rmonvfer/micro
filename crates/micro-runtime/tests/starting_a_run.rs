//! What a run starts on, given what the user wrote in the configuration directory.

use micro_config::Settings;
use micro_runtime::runtime::{self, ModelOrigin, Opening, Runtime, Selection};
use micro_session::SessionStore;
use std::path::Path;
use std::sync::LazyLock;
use tokio::sync::{Mutex, MutexGuard};

/// The configuration directory every run in this process reads, which one test uses at a time.
static CONFIG: LazyLock<Mutex<tempfile::TempDir>> = LazyLock::new(|| {
    let directory = tempfile::tempdir().expect("create a configuration directory");
    // SAFETY: every test takes this lock before it does anything that reads the environment.
    unsafe { std::env::set_var(micro_dirs::MICRO_DIR_ENV, directory.path()) };
    Mutex::new(directory)
});

async fn config_directory(models: &str) -> MutexGuard<'static, tempfile::TempDir> {
    let directory = CONFIG.lock().await;
    let write = |name: &str, contents: &str| {
        std::fs::write(directory.path().join(name), contents).expect("write a configuration file");
    };
    write(
        "auth.json",
        r#"{"openai": {"type": "api_key", "key": "test-key"}}"#,
    );
    write("models.json", models);
    directory
}

async fn build(
    root: &Path,
    model: &str,
    origin: ModelOrigin,
    settings: &Settings,
) -> anyhow::Result<Runtime> {
    let selection = Selection {
        model: Some(model.to_string()),
        model_origin: origin,
        ..Selection::default()
    };
    let opening = Opening {
        store: Some(SessionStore::new(root.join("sessions"))),
        ..Opening::default()
    };
    runtime::build(root, &selection, &opening, settings, false).await
}

/// A model may only give way to the default because it is gone, never because the file that lists it
/// was not read: the default can belong to a service the prompt was not meant for.
#[tokio::test]
async fn a_user_catalog_that_does_not_load_stops_the_run() {
    let directory = config_directory(
        r#"{"providers": {
            "ollama": {"base_url": "http://localhost:11434/v1", "api": "openai-completions",
                "models": [{"id": "qwen3-coder:30b"}]},
            "router": {"base_url": "http://localhost:1/v1", "api": "virtual",
                "models": [{"id": "auto"}]}
        }}"#,
    )
    .await;
    let settings = Settings {
        model: Some("ollama/qwen3-coder:30b".into()),
        ..Settings::default()
    };

    let built = build(
        directory.path(),
        "ollama/qwen3-coder:30b",
        ModelOrigin::Configured,
        &settings,
    )
    .await;

    let error = match built {
        Ok(built) => panic!("the run started on {}", built.model.qualified_id()),
        Err(error) => format!("{error:#}"),
    };
    assert!(error.contains("models.json"), "{error}");
    assert!(error.contains("unknown variant `virtual`"), "{error}");
}

/// Nothing says what an unlisted model costs, however the run came to be on it.
#[tokio::test]
async fn an_unlisted_model_that_replaces_a_saved_one_has_no_known_price() {
    let directory = config_directory(r#"{"providers": {}}"#).await;
    let settings = Settings {
        model: Some("openai/listed-nowhere".into()),
        ..Settings::default()
    };

    let built = build(
        directory.path(),
        "router/auto",
        ModelOrigin::Held,
        &settings,
    )
    .await
    .unwrap();

    assert_eq!(built.model.qualified_id(), "openai/listed-nowhere");
    assert_eq!(
        built.model_notice.as_deref(),
        Some("Could not restore model router/auto. Using openai/listed-nowhere.")
    );
    assert_eq!(built.agent.model_cost(), None);
    assert!(
        built
            .warnings
            .iter()
            .any(|warning| warning.contains("what it costs")),
        "{:?}",
        built.warnings
    );
}
