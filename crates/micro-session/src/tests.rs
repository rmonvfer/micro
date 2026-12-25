use crate::storage::promised_logs;
use crate::storage::write_meta;
use crate::*;
use micro_types::content_hash;
use micro_types::AssistantMessage;
use micro_types::CompactionCost;
use micro_types::ContentBlock;
use micro_types::LedgerEvent;
use micro_types::Message;
use micro_types::Model;
use micro_types::StopReason;
use micro_types::Usage;
use std::collections::HashSet;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::path::PathBuf;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("micro-session-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn assistant(text: &str) -> Message {
    Message::Assistant(AssistantMessage {
        charged: None,
        content: vec![ContentBlock::text(text)],
        provider: "anthropic".into(),
        model: "claude-opus-5".into(),
        usage: Usage::default(),
        stop_reason: StopReason::Stop,
        error: None,
        timestamp: 0,
    })
}

#[tokio::test]
async fn dropping_an_unwritten_session_releases_its_promised_id() {
    let store = SessionStore::new(scratch("drop-promised"));
    let session = store
        .create_with_id("ephemeral-id", "/work", "opus")
        .await
        .unwrap();
    let path = session.path().to_path_buf();
    assert!(promised_logs().lock().unwrap().contains(&path));
    drop(session);
    assert!(!promised_logs().lock().unwrap().contains(&path));

    // The id can now be claimed again because nothing was written.
    let reclaimed = store
        .create_with_id("ephemeral-id", "/work", "opus")
        .await
        .unwrap();
    assert_eq!(reclaimed.id(), "ephemeral-id");
}

#[tokio::test]
async fn listing_trusts_fresh_sidecar_without_parsing_log() {
    let store = SessionStore::new(scratch("fresh-sidecar"));
    let mut session = store.create("/work", "claude-opus-5").await.unwrap();
    let id = session.id().to_string();
    session
        .append(&Message::user("fast listing"))
        .await
        .unwrap();
    let log_path = session.path().to_path_buf();
    drop(session);

    // Put a cyclic graph into the log (which would fail checked_tree if parsed),
    // then rewrite .meta.json AFTER so .meta.json is strictly newer and trusted.
    let cycle = [
        Entry::new("1", Some("2".into()), Message::user("a")),
        Entry::new("2", Some("1".into()), Message::user("b")),
    ];
    let raw = cycle
        .iter()
        .map(serde_json::to_string)
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap()
        .join("\n");
    std::fs::write(&log_path, format!("{raw}\n")).unwrap();

    // Ensure meta.json is written after the log with updated_at >= log mtime.
    let mut fresh_meta =
        serde_json::from_slice::<SessionMeta>(&std::fs::read(store.meta_path(&id)).unwrap())
            .unwrap();
    fresh_meta.updated_at = micro_types::now_ms() + 10_000;
    write_meta(&store.meta_path(&id), &fresh_meta)
        .await
        .unwrap();

    let listed = store.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "fast listing");
    assert_eq!(listed[0].message_count, 1);
}

#[tokio::test]
async fn importing_copies_a_log_written_elsewhere() {
    let root = scratch("import");
    let store = SessionStore::new(root.join("sessions"));
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();

    let source = root.join("elsewhere.jsonl");
    let mut written = String::new();
    for message in [Message::user("first"), assistant("second")] {
        written.push_str(&serde_json::to_string(&message).unwrap());
        written.push('\n');
    }
    written.push_str("{ cut short\n");
    tokio::fs::write(&source, &written).await.unwrap();

    let imported = store
        .import(&source, &workspace, "anthropic/claude-opus-5")
        .await
        .unwrap();
    assert_eq!(imported.messages.len(), 2);
    assert_eq!(imported.skipped_lines, 1);

    let reopened = store.load(imported.session.id()).await.unwrap();
    assert_eq!(reopened.messages.len(), 2);
    assert_eq!(tokio::fs::read_to_string(&source).await.unwrap(), written);
}

#[tokio::test]
async fn importing_a_log_with_nothing_in_it_is_refused() {
    let root = scratch("import-empty");
    let store = SessionStore::new(root.join("sessions"));
    let source = root.join("empty.jsonl");
    tokio::fs::write(&source, "\n\n").await.unwrap();

    assert!(store
        .import(&source, &root, "anthropic/claude-opus-5")
        .await
        .is_err());
}

#[tokio::test]
async fn a_conversation_can_rewind_before_its_first_message() {
    let store = SessionStore::new(scratch("branch-root"));
    let mut session = store.create(Path::new("/work"), "a").await.unwrap();
    session.append(&Message::user("original")).await.unwrap();
    assert!(session.branch_from("").await.unwrap());

    let mut reopened = store.load(session.id()).await.unwrap().session;
    assert!(reopened.branch().is_empty());
    reopened
        .append(&Message::user("replacement"))
        .await
        .unwrap();

    let saved = store.load(session.id()).await.unwrap();
    assert_eq!(said(&saved.messages), ["replacement"]);
    assert_eq!(saved.session.tree().entries().len(), 2);
}

#[tokio::test]
async fn a_branch_survives_being_reopened() {
    let store = SessionStore::new(scratch("branching"));
    let mut session = store.create("/work", "m").await.expect("created");
    session
        .append(&Message::user("question"))
        .await
        .expect("wrote");
    session
        .append(&Message::user("first answer"))
        .await
        .expect("wrote");

    assert!(session.branch_from("1").await.expect("moved"));
    session
        .append(&Message::user("second answer"))
        .await
        .expect("wrote");
    let id = session.id().to_string();
    drop(session);

    let loaded = store.load(&id).await.expect("loaded");
    let texts: Vec<String> = loaded
        .messages
        .iter()
        .map(|message| message.content()[0].as_text().to_string())
        .collect();
    assert_eq!(texts, vec!["question", "second answer"]);
    assert_eq!(
        loaded.session.tree().entries().len(),
        3,
        "the abandoned answer is still on disk"
    );
}

#[tokio::test]
async fn a_session_round_trips_its_history() {
    let store = SessionStore::new(scratch("round-trip"));
    let mut session = store.create("/work", "claude-opus-5").await.unwrap();
    let id = session.id().to_string();

    let written = vec![
        Message::user("port the session layer"),
        assistant("on it"),
        Message::tool_result("call_1", "read", "contents", false),
    ];
    for message in &written {
        session.append(message).await.unwrap();
    }

    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.messages, written);
    assert_eq!(loaded.skipped_lines, 0);
    assert_eq!(loaded.session.meta().message_count, 3);
    assert_eq!(loaded.session.meta().model_id, "claude-opus-5");
    assert_eq!(loaded.session.meta().title, "port the session layer");
}

#[tokio::test]
async fn appending_adds_one_line_and_leaves_earlier_bytes_untouched() {
    let store = SessionStore::new(scratch("append-only"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let path = session.path().to_path_buf();

    session.append(&Message::user("first")).await.unwrap();
    let after_first = std::fs::read(&path).unwrap();

    session.append(&assistant("second")).await.unwrap();
    let after_second = std::fs::read(&path).unwrap();

    assert!(after_second.starts_with(&after_first));
    assert_eq!(String::from_utf8(after_second).unwrap().lines().count(), 2);
}

#[tokio::test]
async fn appended_messages_are_visible_without_reopening_the_session() {
    let store = SessionStore::new(scratch("append-then-load"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();

    session.append(&Message::user("first")).await.unwrap();
    assert_eq!(store.load(&id).await.unwrap().messages.len(), 1);

    session.append(&assistant("second")).await.unwrap();
    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.messages[1], assistant("second"));
}

#[tokio::test]
async fn a_truncated_final_line_is_skipped_and_the_rest_still_loads() {
    let store = SessionStore::new(scratch("truncated"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    let path = session.path().to_path_buf();

    session.append(&Message::user("intact")).await.unwrap();
    session.append(&assistant("also intact")).await.unwrap();

    let mut raw = std::fs::read_to_string(&path).unwrap();
    raw.push_str("{\"role\":\"user\",\"content\":[{\"type\":\"tex");
    std::fs::write(&path, raw).unwrap();

    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.skipped_lines, 1);
    assert_eq!(loaded.session.meta().message_count, 2);
}

#[tokio::test]
async fn a_malformed_line_in_the_middle_does_not_hide_later_messages() {
    let store = SessionStore::new(scratch("malformed-middle"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    let path = session.path().to_path_buf();

    session.append(&Message::user("before")).await.unwrap();
    session.append(&assistant("after")).await.unwrap();

    let raw = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<&str> = raw.lines().collect();
    lines.insert(1, "{ not json at all");
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();

    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.skipped_lines, 1);
}

#[tokio::test]
async fn a_session_stays_appendable_after_loading_a_corrupted_log() {
    let store = SessionStore::new(scratch("append-after-corruption"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    let path = session.path().to_path_buf();

    session.append(&Message::user("intact")).await.unwrap();
    let mut raw = std::fs::read_to_string(&path).unwrap();
    raw.push_str("{\"role\":\"assis");
    std::fs::write(&path, raw).unwrap();

    let mut loaded = store.load(&id).await.unwrap();
    loaded
        .session
        .append(&assistant("recovered"))
        .await
        .unwrap();

    let reloaded = store.load(&id).await.unwrap();
    assert_eq!(reloaded.messages.len(), 2);
    assert_eq!(reloaded.messages[1], assistant("recovered"));

    assert_eq!(reloaded.skipped_lines, 1);
}

#[tokio::test]
async fn forking_copies_the_path_down_to_the_leaf() {
    let store = SessionStore::new(scratch("fork"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();

    let written = vec![
        Message::user("one"),
        assistant("two"),
        Message::user("three"),
    ];
    session.append_all(&written).await.unwrap();

    let forked = store.fork(&id, Some("2")).await.unwrap();
    let forked_id = forked.id().to_string();
    assert_ne!(forked_id, id);
    assert_eq!(forked.meta().parent.as_deref(), Some(id.as_str()));
    assert_eq!(forked.meta().model_id, "opus");
    assert_eq!(forked.meta().title, "one");

    let branch = store.load(&forked_id).await.unwrap();
    assert_eq!(branch.messages, written[..2]);

    let original = store.load(&id).await.unwrap();
    assert_eq!(original.messages.len(), 3);
    assert!(original.session.meta().parent.is_none());
}

/// A branch taken earlier in the session is copied as its own path, without what the
/// conversation went on to say elsewhere.
#[tokio::test]
async fn forking_follows_the_leaf_rather_than_the_head() {
    let store = SessionStore::new(scratch("fork-branch"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    session
        .append_all(&[Message::user("one"), assistant("two")])
        .await
        .unwrap();
    session.branch_from("1").await.unwrap();
    session.append(&assistant("another two")).await.unwrap();

    let forked = store.fork(&id, Some("2")).await.unwrap();
    let branch = store.load(forked.id()).await.unwrap();
    assert_eq!(said(&branch.messages), ["one", "two"]);
}

/// The text of each message, for comparing conversations written at different moments.
fn said(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .map(|message| {
            message
                .content()
                .iter()
                .map(ContentBlock::as_text)
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn forking_without_a_leaf_starts_empty() {
    let store = SessionStore::new(scratch("fork-empty"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    session.append(&Message::user("one")).await.unwrap();

    let forked = store.fork(&id, None).await.unwrap();
    assert!(forked.branch().is_empty());
    assert_eq!(forked.meta().parent.as_deref(), Some(id.as_str()));
}

/// A compacted conversation forks into one that reads the same: the summary, then what it
/// kept.
#[tokio::test]
async fn forking_keeps_the_summary_the_path_is_read_through() {
    let store = SessionStore::new(scratch("fork-compacted"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    session
        .append_all(&[
            Message::user("one"),
            assistant("two"),
            Message::user("three"),
            assistant("four"),
        ])
        .await
        .unwrap();
    session
        .compacted("earlier work", 2, CompactionCost::default())
        .await
        .unwrap();
    session.set_label("4", Some("done".into())).await.unwrap();
    let expected = said(&session.branch());

    let forked = store.fork(&id, Some("4")).await.unwrap();
    let branch = store.load(forked.id()).await.unwrap();
    assert_eq!(said(&branch.messages), expected);
    assert_eq!(expected.len(), 3);
    assert_eq!(branch.session.tree().label("4"), Some("done"));
}

#[tokio::test]
async fn forking_from_an_unknown_entry_is_rejected() {
    let store = SessionStore::new(scratch("fork-unknown"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    session.append(&Message::user("one")).await.unwrap();

    let error = store.fork(&id, Some("9")).await.unwrap_err();
    assert!(matches!(error, SessionError::NoSuchEntry { entry, .. } if entry == "9"));
}

#[tokio::test]
async fn a_closed_session_can_be_given_a_name() {
    let store = SessionStore::new(scratch("rename-closed"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    session.append(&Message::user("one")).await.unwrap();
    drop(session);

    store.rename(&id, "  the plan  ").await.unwrap();
    let meta = store.meta(&id).await.unwrap();
    assert_eq!(meta.title, "the plan");
    assert!(meta.named);
}

#[tokio::test]
async fn listing_returns_the_newest_session_first() {
    let store = SessionStore::new(scratch("list-order"));
    let mut first = store.create("/work", "opus").await.unwrap();
    first.save().await.unwrap();
    let mut second = store.create("/work", "opus").await.unwrap();
    second.save().await.unwrap();
    let mut third = store.create("/work", "opus").await.unwrap();
    third.save().await.unwrap();

    let listed: Vec<String> = store
        .list()
        .await
        .unwrap()
        .into_iter()
        .map(|meta| meta.id)
        .collect();
    assert_eq!(
        listed,
        vec![
            third.id().to_string(),
            second.id().to_string(),
            first.id().to_string(),
        ]
    );
}

#[tokio::test]
async fn listing_can_be_scoped_to_one_workspace() {
    let root = scratch("list-workspace");
    let alpha = root.join("alpha");
    let beta = root.join("beta");
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();

    let store = SessionStore::new(root.join("sessions"));
    let mut in_alpha = store.create(&alpha, "opus").await.unwrap();
    in_alpha.save().await.unwrap();
    let mut in_beta = store.create(&beta, "opus").await.unwrap();
    in_beta.save().await.unwrap();

    let scoped = store.list_in(&alpha).await.unwrap();
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].id, in_alpha.id());
    assert_eq!(store.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn listing_answers_from_the_sidecar_alone() {
    let store = SessionStore::new(scratch("list-metadata"));
    let mut session = store.create("/work", "claude-opus-5").await.unwrap();
    session
        .append(&Message::user("write the store"))
        .await
        .unwrap();
    session.append(&assistant("done")).await.unwrap();

    std::fs::write(session.path(), "not json\nnot json either\n").unwrap();

    let listed = store.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "write the store");
    assert_eq!(listed[0].message_count, 2);
    assert_eq!(listed[0].model_id, "claude-opus-5");
    assert_eq!(listed[0].workspace, PathBuf::from("/work"));
    assert!(listed[0].updated_at >= listed[0].created_at);
}

#[tokio::test]
async fn listing_repairs_stale_title_and_message_count() {
    let store = SessionStore::new(scratch("reconcile-metadata"));
    let mut session = store.create("/work", "claude-opus-5").await.unwrap();
    let id = session.id().to_string();
    session
        .append(&Message::user("repair the explorer"))
        .await
        .unwrap();
    session.append(&assistant("done")).await.unwrap();

    let stale = SessionMeta {
        v: micro_types::SCHEMA_VERSION,
        id: id.clone(),
        created_at: 1,
        updated_at: 1,
        workspace: PathBuf::from("/work"),
        model_id: "claude-opus-5".into(),
        title: String::new(),
        named: false,
        message_count: 0,
        parent: None,
        org_id: None,
        agent_id: None,
    };
    write_meta(&store.meta_path(&id), &stale).await.unwrap();

    let listed = store.list().await.unwrap();
    assert_eq!(listed[0].title, "repair the explorer");
    assert_eq!(listed[0].message_count, 2);

    let repaired: SessionMeta =
        serde_json::from_slice(&std::fs::read(store.meta_path(&id)).unwrap()).unwrap();
    assert_eq!(repaired.title, "repair the explorer");
    assert_eq!(repaired.message_count, 2);
}

#[tokio::test]
async fn listing_an_empty_or_missing_store_yields_nothing() {
    let store = SessionStore::new(scratch("empty").join("never-created"));
    assert!(store.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn metadata_lost_from_disk_is_rebuilt_from_the_log() {
    let store = SessionStore::new(scratch("rebuild-meta"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    session.append(&Message::user("rebuild me")).await.unwrap();
    session.append(&assistant("sure")).await.unwrap();

    std::fs::remove_file(store.meta_path(&id)).unwrap();

    let listed = store.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
    assert_eq!(listed[0].title, "rebuild me");
    assert_eq!(listed[0].message_count, 2);
    assert!(store.meta_path(&id).exists());
}

#[tokio::test]
async fn corrupted_metadata_is_rebuilt_from_the_log() {
    let store = SessionStore::new(scratch("corrupt-meta"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    session.append(&Message::user("still here")).await.unwrap();

    std::fs::write(store.meta_path(&id), "{ truncated").unwrap();

    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.session.meta().title, "still here");
    assert_eq!(loaded.session.meta().message_count, 1);
}

#[tokio::test]
async fn deleting_removes_the_log_and_its_metadata() {
    let store = SessionStore::new(scratch("delete"));
    let mut session = store.create("/work", "opus").await.unwrap();
    session.save().await.unwrap();
    let id = session.id().to_string();
    let log_path = session.path().to_path_buf();

    store.delete(&id).await.unwrap();
    assert!(!log_path.exists());
    assert!(!store.meta_path(&id).exists());
    assert!(store.list().await.unwrap().is_empty());
    assert!(matches!(
        store.delete(&id).await.unwrap_err(),
        SessionError::NotFound(_)
    ));
}

#[tokio::test]
async fn deleting_keeps_the_session_retryable_when_blob_cleanup_fails() {
    let store = SessionStore::new(scratch("delete-blob-error"));
    let mut session = store.create("/work", "opus").await.unwrap();
    session.save().await.unwrap();
    let id = session.id().to_string();
    let log_path = session.path().to_path_buf();
    let meta_path = store.meta_path(&id);
    let blobs_path = store.blobs_path(&id);
    std::fs::write(&blobs_path, "not a directory").unwrap();

    assert!(store.delete(&id).await.is_err());
    assert!(log_path.exists());
    assert!(meta_path.exists());

    std::fs::remove_file(blobs_path).unwrap();
    store.delete(&id).await.unwrap();
    assert!(!log_path.exists());
    assert!(!meta_path.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn session_files_are_private() {
    let root = scratch("private-permissions").join("sessions");
    let store = SessionStore::new(&root);
    let mut session = store.create("/work", "opus").await.unwrap();
    session.save().await.unwrap();
    session.store_blob(b"secret").await.unwrap();

    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&root), 0o700);
    assert_eq!(mode(session.path()), 0o600);
    assert_eq!(mode(&store.meta_path(session.id())), 0o600);
    assert_eq!(mode(&store.blobs_path(session.id())), 0o700);
    let blob = store.blobs_path(session.id()).join(content_hash(b"secret"));
    assert_eq!(mode(&blob), 0o600);
}

#[tokio::test]
async fn an_unknown_session_is_reported_as_missing() {
    let store = SessionStore::new(scratch("missing"));
    assert!(matches!(
        store.load("1784552052027").await.unwrap_err(),
        SessionError::NotFound(_)
    ));
}

#[tokio::test]
async fn ids_that_could_leave_the_store_are_rejected() {
    let store = SessionStore::new(scratch("bad-id"));
    for id in ["../escape", "a/b", "", "with space"] {
        assert!(matches!(
            store.load(id).await.unwrap_err(),
            SessionError::InvalidId(_)
        ));
    }
}

#[tokio::test]
async fn appending_nothing_leaves_the_session_alone() {
    let store = SessionStore::new(scratch("append-empty"));
    let mut session = store.create("/work", "opus").await.unwrap();
    session.append_all(&[]).await.unwrap();
    assert_eq!(session.meta().message_count, 0);
    assert!(!session.path().exists());
}

#[tokio::test]
async fn a_session_reaches_the_store_with_its_first_message() {
    let store = SessionStore::new(scratch("first-message"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    session.rename("named early").await.unwrap();
    session
        .append_event(LedgerEvent::Marker {
            data: serde_json::json!({ "before": "anything was said" }),
        })
        .await
        .unwrap();

    assert!(!session.is_saved());
    assert!(!session.path().exists());
    assert!(!store.meta_path(&id).exists());
    assert!(store.list().await.unwrap().is_empty());

    session.append(&Message::user("hello")).await.unwrap();
    assert!(session.is_saved());

    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.messages.len(), 1);
    assert_eq!(loaded.session.events().len(), 1);
    assert_eq!(loaded.session.meta().title, "named early");
}

#[tokio::test]
async fn unwritten_sessions_started_together_get_distinct_ids() {
    let store = SessionStore::new(scratch("distinct-unwritten"));
    let mut ids = HashSet::new();
    let mut kept = Vec::new();
    for _ in 0..20 {
        let session = store.create("/work", "opus").await.unwrap();
        assert!(ids.insert(session.id().to_string()));
        kept.push(session);
    }
}

#[tokio::test]
async fn a_chosen_id_is_used_once() {
    let store = SessionStore::new(scratch("chosen-id"));
    let mut session = store
        .create_with_id("nightly-build", "/work", "opus")
        .await
        .unwrap();
    assert_eq!(session.id(), "nightly-build");
    assert!(!store.exists("nightly-build").await.unwrap());
    session.append(&Message::user("go")).await.unwrap();
    assert!(store.exists("nightly-build").await.unwrap());

    assert!(store
        .create_with_id("nightly-build", "/work", "opus")
        .await
        .is_err());
    assert!(matches!(
        store.create_with_id("../out", "/work", "opus").await,
        Err(SessionError::InvalidId(_))
    ));
}

/// A ledger line is written between the messages and read back as what it was, and the
/// conversation around it is untouched by it.
#[tokio::test]
async fn a_recorded_fact_survives_being_reopened() {
    let store = SessionStore::new(scratch("ledger-round-trip"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();

    session.append(&Message::user("go")).await.unwrap();
    session
        .append_event(LedgerEvent::Marker {
            data: serde_json::json!({ "note": "sandbox off" }),
        })
        .await
        .unwrap();
    session.append(&assistant("done")).await.unwrap();

    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.skipped_lines, 0);
    assert_eq!(loaded.messages.len(), 2, "the ledger stays out of the talk");
    assert_eq!(loaded.session.events().len(), 1);
    assert_eq!(loaded.session.events()[0].v, micro_types::SCHEMA_VERSION);
    assert_eq!(
        loaded.session.events()[0].event,
        LedgerEvent::Marker {
            data: serde_json::json!({ "note": "sandbox off" }),
        }
    );
}

/// Numbering is what orders facts against each other.
#[tokio::test]
async fn sequence_numbers_carry_on_after_a_reload() {
    let store = SessionStore::new(scratch("ledger-seq"));
    let mut session = store.create("/work", "opus").await.unwrap();
    session.save().await.unwrap();
    let id = session.id().to_string();

    for _ in 0..3 {
        session
            .append_event(LedgerEvent::Marker {
                data: serde_json::Value::Null,
            })
            .await
            .unwrap();
    }
    drop(session);

    let mut reopened = store.load(&id).await.unwrap();
    assert_eq!(
        reopened
            .session
            .append_event(LedgerEvent::Marker {
                data: serde_json::Value::Null
            })
            .await
            .unwrap(),
        4
    );

    let seqs: Vec<u64> = store
        .load(&id)
        .await
        .unwrap()
        .session
        .events()
        .iter()
        .map(|recorded| recorded.seq)
        .collect();
    assert_eq!(seqs, vec![1, 2, 3, 4]);
}

#[tokio::test]
async fn a_session_written_before_the_ledger_still_loads() {
    let store = SessionStore::new(scratch("legacy"));
    let session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    let path = session.path().to_path_buf();
    drop(session);

    let mut written = String::new();
    for message in [Message::user("first"), assistant("second")] {
        written.push_str(&serde_json::to_string(&message).unwrap());
        written.push('\n');
    }
    std::fs::write(&path, written).unwrap();

    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.skipped_lines, 0);
    assert!(loaded.session.events().is_empty());
    assert!(matches!(
        store.reconstruct_turn(&id, 1).await.unwrap_err(),
        SessionError::NoSuchTurn { .. }
    ));
}

#[tokio::test]
async fn content_is_stored_once_under_the_hash_of_its_bytes() {
    let store = SessionStore::new(scratch("blobs"));
    let session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();

    let first = session.store_blob(b"you are micro").await.unwrap();
    let again = session.store_blob(b"you are micro").await.unwrap();
    let other = session.store_blob(b"you are something else").await.unwrap();

    assert_eq!(first, again);
    assert_ne!(first, other);
    assert_eq!(store.blob(&id, &first).await.unwrap(), b"you are micro");
    assert!(matches!(
        store.blob(&id, "0badc0de").await.unwrap_err(),
        SessionError::MissingBlob { .. }
    ));
}

#[tokio::test]
async fn a_turn_is_rebuilt_as_the_conversation_stood_then() {
    let store = SessionStore::new(scratch("reconstruct"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();

    let asked = Message::user("first");
    session.append(&asked).await.unwrap();
    let system_prompt_blob = session.store_blob(b"you are micro").await.unwrap();
    let tools_blob = session.store_blob(b"[]").await.unwrap();
    let request_body_blob = session.store_blob(br#"{"messages":[]}"#).await.unwrap();
    let model = Model::anthropic("claude-opus-5");
    let model_blob = session
        .store_blob(&serde_json::to_vec(&model).unwrap())
        .await
        .unwrap();
    session
        .append_event(LedgerEvent::TurnRequest {
            turn: 1,
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
            pricing: None,
            prefix_hash: "aa".into(),
            request_hash: "bb".into(),
            request_body_blob: Some(request_body_blob),
            system_prompt_blob: Some(system_prompt_blob),
            tools_blob,
            model_blob,
            prefix_spans: Vec::new(),
            message_entry_ids: Vec::new(),
            attempt: 1,
        })
        .await
        .unwrap();
    session.append(&assistant("answered")).await.unwrap();
    session
        .append_event(LedgerEvent::TurnUsage {
            charged: None,
            turn: 1,
            usage: Usage {
                input: 7,
                output: 3,
                cache_read: 0,
                cache_write: 0,
            },
            stop_reason: StopReason::Stop,
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
        })
        .await
        .unwrap();

    session.branch_from("1").await.unwrap();
    session.append(&Message::user("second")).await.unwrap();

    let rebuilt = store.reconstruct_turn(&id, 1).await.unwrap();
    assert_eq!(rebuilt.messages, vec![asked]);
    assert_eq!(rebuilt.message_entry_ids, vec!["1".to_string()]);
    assert_eq!(rebuilt.system_prompt.as_deref(), Some("you are micro"));
    assert!(rebuilt.tools.is_empty());
    assert_eq!(rebuilt.model, model);
    assert_eq!(
        rebuilt.recorded_request_body.as_deref(),
        Some(br#"{"messages":[]}"#.as_slice())
    );
    assert_eq!(rebuilt.usage.map(|usage| usage.input), Some(7));
    assert_eq!(rebuilt.stop_reason, Some(StopReason::Stop));
}

/// Moving the conversation back to an earlier entry is a fact about the session.
#[tokio::test]
async fn moving_the_head_is_recorded() {
    let store = SessionStore::new(scratch("head-moved"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();

    session.append(&Message::user("question")).await.unwrap();
    session.append(&assistant("answer")).await.unwrap();
    assert!(session.branch_from("1").await.unwrap());
    assert!(
        !session.branch_from("nowhere").await.unwrap(),
        "a stale id records nothing"
    );
    drop(session);

    let events = store.load(&id).await.unwrap();
    assert_eq!(
        events
            .session
            .events()
            .iter()
            .map(|recorded| recorded.event.clone())
            .collect::<Vec<_>>(),
        vec![LedgerEvent::HeadMoved {
            entry_id: "1".into()
        }]
    );
}

#[tokio::test]
async fn reopening_restores_the_last_recorded_head() {
    let store = SessionStore::new(scratch("replay-head-moved"));
    let mut session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();

    session.append(&Message::user("question")).await.unwrap();
    session.append(&assistant("first answer")).await.unwrap();
    session.branch_from("1").await.unwrap();
    drop(session);

    let loaded = store.load(&id).await.unwrap();
    assert_eq!(loaded.session.tree().head(), Some("1"));
    assert_eq!(loaded.messages.len(), 1);
    assert_eq!(loaded.messages[0].content()[0].as_text(), "question");
}

#[tokio::test]
async fn loading_a_cyclic_or_duplicate_graph_is_refused() {
    let store = SessionStore::new(scratch("invalid-graphs"));
    let session = store.create("/work", "opus").await.unwrap();
    let id = session.id().to_string();
    let path = session.path().to_path_buf();
    drop(session);

    let cycle = [
        Entry::new("1", Some("2".into()), Message::user("first")),
        Entry::new("2", Some("1".into()), Message::user("second")),
    ];
    let raw = cycle
        .iter()
        .map(serde_json::to_string)
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap()
        .join("\n");
    std::fs::write(&path, format!("{raw}\n")).unwrap();

    let error = store.load(&id).await.unwrap_err();
    assert!(matches!(error, SessionError::InvalidGraph { .. }));

    let duplicate = [
        Entry::new("1", None, Message::user("first")),
        Entry::new("1", None, Message::user("second")),
    ];
    let raw = duplicate
        .iter()
        .map(serde_json::to_string)
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap()
        .join("\n");
    std::fs::write(&path, format!("{raw}\n")).unwrap();

    let error = store.load(&id).await.unwrap_err();
    assert!(matches!(error, SessionError::InvalidGraph { .. }));
}

#[test]
fn the_root_sits_under_the_data_directory() {
    assert_eq!(
        default_root().unwrap(),
        micro_dirs::data_dir().unwrap().join(SESSIONS_DIR)
    );
}
