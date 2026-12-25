use super::append_record;
use micro_session::{Session, SessionStore};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::Mutex;

pub(super) struct DelegatedSessions {
    pub(super) sessions: SessionStore,
    pub(super) parent: Arc<Mutex<Session>>,
    pub(super) workspace: PathBuf,
    pub(super) catalog: Arc<micro_models::Catalog>,
}

#[async_trait::async_trait]
impl micro_agent::ChildSessionHost for DelegatedSessions {
    async fn open(
        &self,
        call_id: &str,
        task: &str,
        model: &micro_types::Model,
    ) -> Result<micro_agent::ChildSession, String> {
        let parent_session_id = self.parent.lock().await.id().to_owned();
        let mut session = self
            .sessions
            .create_child(
                &parent_session_id,
                &self.workspace,
                format!("{}/{}", model.provider, model.id),
            )
            .await
            .map_err(|e| e.to_string())?;
        let activity = micro_types::ChildAgentActivity {
            session_id: session.id().to_owned(),
            parent_session_id,
            tool_call_id: call_id.to_owned(),
            task: task.to_owned(),
            provider: model.provider.clone(),
            model: model.id.clone(),
            thinking: Some(model.thinking),
            started_at: micro_types::now_ms(),
            finished_at: None,
            status: micro_types::ChildAgentStatus::Running,
            error: None,
        };
        session
            .append_custom(
                micro_types::ChildAgentActivity::CHILD_RECORD,
                serde_json::to_value(&activity).map_err(|e| e.to_string())?,
            )
            .await
            .map_err(|e| e.to_string())?;
        let (recorder, mut records) = tokio::sync::mpsc::unbounded_channel();
        session.save().await.map_err(|error| error.to_string())?;
        let (events, stop, input, registration) =
            super::child_live::register(&activity.session_id, recorder.clone());
        let (finished, persisted) = tokio::sync::oneshot::channel();
        let store = self.sessions.clone();
        let catalog = self.catalog.clone();
        let id = activity.session_id.clone();
        tokio::spawn(async move {
            let session = Arc::new(Mutex::new(session));
            let mut written = Ok(());
            while let Some(record) = records.recv().await {
                if let Err(error) = append_record(&session, record).await {
                    written = Err(error.to_string());
                }
            }
            let receipt = match written {
                Ok(()) => micro_commands::bill(&store, &catalog, &id)
                    .await
                    .map(|bill| {
                        let usage = bill
                            .turns
                            .iter()
                            .map(|turn| turn.usage)
                            .chain(bill.compactions.iter().map(|activity| activity.usage))
                            .chain(bill.model_calls.iter().map(|call| call.usage))
                            .chain(bill.tool_costs.iter().map(|tool| tool.usage))
                            .fold(micro_types::Usage::default(), micro_types::Usage::plus);
                        let priced = bill.unpriced.is_empty()
                            && bill.unmetered.is_empty()
                            && bill.unknown_attempts.is_empty();
                        micro_agent::ChildReceipt {
                            usage,
                            cost: priced.then_some(bill.total),
                        }
                    }),
                Err(error) => Err(error),
            };
            drop(registration);
            let _ = finished.send(receipt);
        });
        Ok(micro_agent::ChildSession {
            activity,
            recorder,
            events,
            stop,
            input,
            persisted,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{persist, stop_child, watch_child};
    use micro_agent::{Agent, ChildSessionHost, SubagentTool};
    use micro_provider::Provider;
    use micro_sandbox::{Sandbox, SandboxPolicy};
    use micro_testkit::{FakeProvider, Turn};
    use micro_tools::{Guard, Tool};
    use micro_types::{
        AgentEvent, ChildAgentActivity, ChildAgentStatus, ContentBlock, Context as ProviderContext,
        Message, Model, StreamEvent, ToolDefinition,
    };
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::RwLock;
    use tempfile::tempdir;
    use tokio::sync::mpsc;

    struct WaitForStop;

    #[tokio::test]
    async fn subagents_from_one_response_run_concurrently() {
        let directory = tempdir().unwrap();
        let workspace = directory.path();
        let sessions = SessionStore::new(workspace.join("sessions"));
        let parent = Arc::new(Mutex::new(
            sessions.create(workspace, "local-model").await.unwrap(),
        ));
        let provider = Arc::new(
            FakeProvider::builder()
                .turns([
                    Turn::new()
                        .with_tool_call("first", "subagent", json!({"task":"First task"}))
                        .with_tool_call("second", "subagent", json!({"task":"Second task"})),
                    Turn::new().with_tool_call("hold", "wait_for_stop", json!({})),
                    Turn::new().with_tool_call("hold", "wait_for_stop", json!({})),
                    Turn::text("Parent continued."),
                ])
                .build(),
        );
        let mut agent = Agent::new(
            provider.clone(),
            vec![Arc::new(SubagentTool), Arc::new(WaitForStop)],
            Model::anthropic("local-model"),
            "local-test",
        )
        .with_child_sessions(Arc::new(DelegatedSessions {
            sessions,
            parent,
            workspace: workspace.to_owned(),
            catalog: Arc::new(micro_models::Catalog::default()),
        }));
        let (events, mut receive) = mpsc::unbounded_channel();
        let run =
            tokio::spawn(async move { agent.run(Message::user("Delegate both"), &events).await });
        let deadline = tokio::time::Duration::from_secs(5);
        let activities = tokio::time::timeout(deadline, async {
            let mut activities = Vec::new();
            while activities.len() < 2 {
                let event = receive.recv().await.unwrap();
                if let AgentEvent::ChildAgent { activity } = event {
                    assert_eq!(activity.status, ChildAgentStatus::Running);
                    activities.push(activity);
                }
            }
            for activity in &activities {
                let mut live = watch_child(&activity.session_id).unwrap();
                live.wait_for(|snapshot| {
                    snapshot.events.iter().any(|event| {
                        matches!(
                            event, AgentEvent::ToolStart { name, .. } if name == "wait_for_stop"
                        )
                    })
                })
                .await
                .unwrap();
            }
            activities
        })
        .await
        .expect("both children should reach a tool before either finishes");
        assert_ne!(activities[0].session_id, activities[1].session_id);
        assert_eq!(provider.call_count(), 3);
        for activity in activities {
            assert!(stop_child(&activity.session_id));
        }
        let messages = tokio::time::timeout(deadline, run).await.unwrap().unwrap();
        assert!(
            matches!(messages.last(), Some(Message::Assistant(message)) if message.text() == "Parent continued.")
        );
    }

    #[tokio::test]
    async fn delegated_calls_share_the_parent_spending_limit() {
        let directory = tempdir().unwrap();
        let workspace = directory.path();
        let sessions = SessionStore::new(workspace.join("sessions"));
        let parent = Arc::new(Mutex::new(
            sessions.create(workspace, "local-model").await.unwrap(),
        ));
        let usage = micro_types::Usage {
            input: 1,
            ..Default::default()
        };
        let provider = Arc::new(
            FakeProvider::builder()
                .turns([
                    Turn::new()
                        .with_tool_call("delegate-1", "subagent", json!({"task":"Run a check"}))
                        .with_usage(usage),
                    Turn::text("Child reached the budget").with_usage(usage),
                    Turn::text("Unused parent response"),
                ])
                .build(),
        );
        let (records, receiver) = mpsc::unbounded_channel();
        let writer = persist(parent.clone(), receiver);
        let rates = micro_models::ModelCost {
            input: 1_000_000.0,
            ..Default::default()
        };
        let mut agent = Agent::new(
            provider.clone(),
            vec![Arc::new(SubagentTool)],
            Model::anthropic("local-model"),
            "local-test",
        )
        .with_budget(micro_agent::Budget::new(1.5, rates))
        .with_recorder(records)
        .with_child_sessions(Arc::new(DelegatedSessions {
            sessions,
            parent,
            workspace: workspace.to_owned(),
            catalog: Arc::new(micro_models::Catalog::default()),
        }));
        let (sender, _events) = mpsc::unbounded_channel();
        let messages = agent.run(Message::user("delegate a check"), &sender).await;
        writer.finish().await;
        assert_eq!(provider.call_count(), 2);
        assert!(messages.iter().any(|message| matches!(
            message,
            Message::ToolResult { tool_call_id, .. } if tool_call_id == "delegate-1"
        )));
        assert!(
            matches!(messages.last(), Some(Message::Assistant(message)) if message.stop_reason == micro_types::StopReason::Error && message.error.as_deref().is_some_and(|text| text.contains("$2.0000")))
        );
    }

    struct GatedChild {
        provider: FakeProvider,
        calls: AtomicUsize,
        started: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    }

    impl Provider for GatedChild {
        fn name(&self) -> &str {
            "local"
        }
        fn payload(&self, model: &Model, context: &ProviderContext) -> Value {
            self.provider.payload(model, context)
        }
        fn stream(
            &self,
            model: Model,
            context: ProviderContext,
            key: String,
        ) -> mpsc::UnboundedReceiver<StreamEvent> {
            let mut source = self.provider.stream(model, context, key);
            if self.calls.fetch_add(1, Ordering::SeqCst) != 1 {
                return source;
            }
            let (send, receive) = mpsc::unbounded_channel();
            let started = self.started.clone();
            let release = self.release.clone();
            tokio::spawn(async move {
                started.notify_one();
                release.notified().await;
                while let Some(event) = source.recv().await {
                    if send.send(event).is_err() {
                        break;
                    }
                }
            });
            receive
        }
    }

    #[tokio::test]
    async fn child_steering_is_persisted_before_the_parent_continues() {
        let directory = tempdir().unwrap();
        let workspace = directory.path();
        let sessions = SessionStore::new(workspace.join("sessions"));
        let parent = Arc::new(Mutex::new(
            sessions.create(workspace, "local-model").await.unwrap(),
        ));
        let host = Arc::new(DelegatedSessions {
            sessions: sessions.clone(),
            parent: parent.clone(),
            workspace: workspace.to_owned(),
            catalog: Arc::new(micro_models::Catalog::default()),
        });
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let provider = Arc::new(GatedChild {
            provider: FakeProvider::builder()
                .turns([
                    Turn::new().with_tool_call("delegate", "subagent", json!({"task":"Inspect"})),
                    Turn::text("First child reply"),
                    Turn::text("Child followed the direction"),
                    Turn::text("Parent continued"),
                ])
                .build(),
            calls: AtomicUsize::new(0),
            started: started.clone(),
            release: release.clone(),
        });
        let (records, receiver) = mpsc::unbounded_channel();
        let writer = persist(parent, receiver);
        let mut agent = Agent::new(
            provider,
            vec![Arc::new(SubagentTool)],
            Model::anthropic("local-model"),
            "local-test",
        )
        .with_recorder(records)
        .with_child_sessions(host);
        let (events, mut receive) = mpsc::unbounded_channel();
        let run = tokio::spawn(async move { agent.run(Message::user("Delegate"), &events).await });
        let id = loop {
            if let Some(AgentEvent::ChildAgent { activity }) = receive.recv().await {
                break activity.session_id;
            }
        };
        started.notified().await;
        assert!(super::super::child_live::steer_child(
            &id,
            Message::user("Check the logs too")
        ));
        release.notify_one();
        tokio::time::timeout(std::time::Duration::from_secs(5), run)
            .await
            .unwrap()
            .unwrap();
        writer.finish().await;
        assert!(!super::super::child_live::steer_child(
            &id,
            Message::user("Too late")
        ));
        let saved = sessions.load(&id).await.unwrap();
        assert!(saved.messages.iter().any(|message| matches!(message, Message::User { .. }) && message.content().iter().any(|block| matches!(block, ContentBlock::Text { text } if text == "Check the logs too"))));
        assert!(saved.messages.iter().any(|message| matches!(message, Message::Assistant(assistant) if assistant.text() == "Child followed the direction")));
    }

    struct PausedChild {
        parent: FakeProvider,
        requests: AtomicUsize,
    }

    impl Provider for PausedChild {
        fn name(&self) -> &str {
            "local"
        }
        fn payload(&self, model: &Model, context: &ProviderContext) -> Value {
            self.parent.payload(model, context)
        }
        fn stream(
            &self,
            model: Model,
            context: ProviderContext,
            key: String,
        ) -> mpsc::UnboundedReceiver<StreamEvent> {
            if self.requests.fetch_add(1, Ordering::SeqCst) != 1 {
                return self.parent.stream(model, context, key);
            }
            let (send, receive) = mpsc::unbounded_channel();
            send.send(StreamEvent::ThinkingDelta {
                index: 0,
                delta: "Checking fixtures".into(),
            })
            .unwrap();
            for word in ["Partial", " child", " answer"] {
                send.send(StreamEvent::TextDelta {
                    index: 1,
                    delta: word.into(),
                })
                .unwrap();
            }
            tokio::spawn(async move { send.closed().await });
            receive
        }
    }

    #[tokio::test]
    async fn live_child_stream_replays_coalesced_blocks_and_stopping_it_leaves_parent_running() {
        let directory = tempdir().unwrap();
        let workspace = directory.path();
        let sessions = SessionStore::new(workspace.join("sessions"));
        let parent = Arc::new(Mutex::new(
            sessions.create(workspace, "local-model").await.unwrap(),
        ));
        let host = Arc::new(DelegatedSessions {
            sessions: sessions.clone(),
            parent: parent.clone(),
            workspace: workspace.to_owned(),
            catalog: Arc::new(micro_models::Catalog::default()),
        });
        let model = Model::anthropic("local-model");
        let allocated = host
            .open("allocation-check", "Read the workspace", &model)
            .await
            .unwrap();
        let tree = sessions
            .read_tree(&allocated.activity.session_id)
            .await
            .unwrap();
        assert_eq!(
            tree.child_activity(&allocated.activity.session_id).as_ref(),
            Some(&allocated.activity)
        );
        drop(allocated);
        let provider = Arc::new(PausedChild {
            parent: FakeProvider::builder()
                .turns([
                    Turn::new().with_tool_call(
                        "delegate-1",
                        "subagent",
                        json!({"task":"Run a check"}),
                    ),
                    Turn::text("Parent continued after the child stopped."),
                ])
                .build(),
            requests: AtomicUsize::new(0),
        });
        let (records, receiver) = mpsc::unbounded_channel();
        let writer = persist(parent, receiver);
        let mut agent = Agent::new(
            provider.clone(),
            vec![Arc::new(SubagentTool)],
            model,
            "local-test",
        )
        .with_recorder(records)
        .with_child_sessions(host);
        let (events, mut receive) = mpsc::unbounded_channel();
        let run =
            tokio::spawn(
                async move { agent.run(Message::user("delegate a check"), &events).await },
            );
        let id = loop {
            if let Some(AgentEvent::ChildAgent { activity }) = receive.recv().await {
                break activity.session_id;
            }
        };
        let mut live = watch_child(&id).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let ready = live.borrow().events.iter().any(|e| matches!(e, AgentEvent::MessageDelta {event: StreamEvent::TextEnd { text, .. }} if text == "Partial child answer"));
                if ready { break; }
                live.changed().await.unwrap();
            }
        }).await.unwrap();
        let snapshot = watch_child(&id).unwrap().borrow().clone();
        assert_eq!(snapshot.completed_messages, 1);
        assert_eq!(snapshot.events.len(), 3);
        assert!(snapshot.events.iter().any(|e| matches!(e, AgentEvent::MessageDelta{event:StreamEvent::ThinkingEnd{thinking,..}} if thinking == "Checking fixtures")));
        assert!(stop_child(&id));
        assert!(!stop_child(&id));
        let messages = tokio::time::timeout(std::time::Duration::from_secs(5), run)
            .await
            .unwrap()
            .unwrap();
        writer.finish().await;
        assert!(watch_child(&id).is_none());
        assert_eq!(provider.requests.load(Ordering::SeqCst), 3);
        assert!(
            matches!(messages.last(), Some(Message::Assistant(message)) if message.text() == "Parent continued after the child stopped.")
        );
        let saved = sessions.load(&id).await.unwrap();
        assert_eq!(
            saved.session.child_activity().unwrap().status,
            ChildAgentStatus::Interrupted
        );
        assert!(
            matches!(saved.messages.last(), Some(Message::Assistant(message)) if message.text() == "Partial child answer" && matches!(message.content.first(), Some(ContentBlock::Thinking{thinking,..}) if thinking == "Checking fixtures"))
        );
    }

    #[async_trait::async_trait]
    impl Tool for WaitForStop {
        fn definition(&self) -> ToolDefinition {
            ToolDefinition {
                name: "wait_for_stop".into(),
                description: "Wait until the parent stops".into(),
                parameters: json!({"type":"object","properties":{}}),
                constrained_sampling: None,
            }
        }
        async fn execute(&self, _: &Value) -> Result<String, String> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn child_failures_and_parent_stop_settle_both_session_links() {
        for expected in [ChildAgentStatus::Failed, ChildAgentStatus::Interrupted] {
            let directory = tempdir().unwrap();
            let workspace = directory.path();
            let sessions = SessionStore::new(workspace.join("sessions"));
            let parent = sessions.create(workspace, "local-model").await.unwrap();
            let parent = Arc::new(Mutex::new(parent));
            let parent_id = parent.lock().await.id().to_owned();
            let child_turn = match expected {
                ChildAgentStatus::Failed => Turn::error("Child request refused"),
                _ => Turn::new().with_tool_call("wait", "wait_for_stop", json!({})),
            };
            let provider = Arc::new(
                FakeProvider::builder()
                    .turns([
                        Turn::new().with_tool_call(
                            "delegate-1",
                            "subagent",
                            json!({"task":"Run a check"}),
                        ),
                        child_turn,
                        Turn::text("Parent finished."),
                    ])
                    .build(),
            );
            let (records, receiver) = mpsc::unbounded_channel();
            let writer = persist(parent.clone(), receiver);
            let mut agent = Agent::new(
                provider,
                vec![Arc::new(SubagentTool), Arc::new(WaitForStop)],
                Model::anthropic("local-model"),
                "local-test",
            )
            .with_child_sessions(Arc::new(DelegatedSessions {
                sessions: sessions.clone(),
                parent: parent.clone(),
                workspace: workspace.to_owned(),
                catalog: Arc::new(micro_models::Catalog::default()),
            }))
            .with_recorder(records);
            let (events, mut received) = mpsc::unbounded_channel();
            let run =
                tokio::spawn(async move { agent.run(Message::user("delegate"), &events).await });
            let mut run = Some(run);
            let finished = loop {
                let event =
                    tokio::time::timeout(std::time::Duration::from_secs(5), received.recv())
                        .await
                        .unwrap()
                        .unwrap();
                if let AgentEvent::ChildAgent { activity } = event {
                    if activity.status == ChildAgentStatus::Running {
                        if expected == ChildAgentStatus::Interrupted {
                            let task = run.take().unwrap();
                            task.abort();
                            assert!(task.await.unwrap_err().is_cancelled());
                        }
                    } else {
                        break activity;
                    }
                }
            };
            if let Some(run) = run {
                run.await.unwrap();
            }
            writer.finish().await;
            assert_eq!(finished.status, expected);
            assert!(finished.finished_at.is_some());
            let saved = sessions.load(&parent_id).await.unwrap();
            let link = saved
                .session
                .tree()
                .customs()
                .iter()
                .rev()
                .find(|row| row.custom_type == ChildAgentActivity::PARENT_RECORD)
                .unwrap();
            assert_eq!(
                serde_json::from_value::<ChildAgentActivity>(link.data.clone()).unwrap(),
                finished
            );
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let tree = sessions.read_tree(&finished.session_id).await.unwrap();
                    if tree.child_activity(&finished.session_id).as_ref() == Some(&finished) {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn delegated_agent_writes_real_child_transcript_inherits_read_only_tools_and_returns_its_answer(
    ) {
        let directory = tempdir().unwrap();
        let workspace = directory.path();
        std::fs::write(workspace.join("task.txt"), "child file contents").unwrap();
        let sessions = SessionStore::new(workspace.join("sessions"));
        let parent = sessions.create(workspace, "local-model").await.unwrap();
        let parent_id = parent.id().to_owned();
        let parent = Arc::new(Mutex::new(parent));
        let provider = Arc::new(
            FakeProvider::builder()
                .turns([
                    Turn::new().with_tool_call(
                        "delegate-1",
                        "subagent",
                        json!({"task":"Read task.txt"}),
                    ),
                    Turn::new().with_tool_call("child-read", "read", json!({"path":"task.txt"})),
                    Turn::new().with_tool_call(
                        "child-write",
                        "write",
                        json!({"path":"blocked.txt","content":"denied"}),
                    ),
                    Turn::text("Read task.txt in the child session."),
                    Turn::text("Parent received the child result."),
                ])
                .build(),
        );
        let (records, receiver) = mpsc::unbounded_channel();
        let writer = persist(parent.clone(), receiver);
        let policy = Guard::new(Sandbox::new(SandboxPolicy::ReadOnly, workspace));
        let mut tools = micro_tools::builtin_tools(workspace.to_owned(), policy);
        tools.push(Arc::new(SubagentTool) as Arc<dyn Tool>);
        let mut agent = Agent::new(
            provider.clone(),
            tools,
            Model::anthropic("local-model"),
            "local-test",
        )
        .with_offered_tools(Arc::new(RwLock::new(Some(vec![
            "subagent".into(),
            "read".into(),
            "write".into(),
        ]))))
        .with_child_sessions(Arc::new(DelegatedSessions {
            sessions: sessions.clone(),
            parent: parent.clone(),
            workspace: workspace.to_owned(),
            catalog: Arc::new(micro_models::Catalog::default()),
        }))
        .with_recorder(records);
        let (events, mut received) = mpsc::unbounded_channel();
        let messages = agent.run(Message::user("delegate a read"), &events).await;
        writer.finish().await;
        let mut activities = Vec::new();
        while let Ok(event) = received.try_recv() {
            if let AgentEvent::ChildAgent { activity } = event {
                activities.push(activity);
            }
        }
        assert_eq!(activities.len(), 2);
        let [started, finished] = activities.as_slice() else {
            unreachable!()
        };
        assert_eq!(started.status, ChildAgentStatus::Running);
        assert_eq!(finished.status, ChildAgentStatus::Completed);
        assert_eq!(started.session_id, finished.session_id);
        assert_eq!(finished.parent_session_id, parent_id);
        assert_eq!(finished.tool_call_id, "delegate-1");
        assert!(finished.finished_at >= Some(started.started_at));
        let saved = sessions.load(&finished.session_id).await.unwrap();
        assert_eq!(
            saved.session.meta().parent.as_deref(),
            Some(parent_id.as_str())
        );
        assert_eq!(saved.session.child_activity().as_ref(), Some(finished));
        assert!(saved.messages.iter().any(|message| matches!(message, Message::ToolResult{tool_call_id,content,is_error:false,..}
            if tool_call_id == "child-read" && content.iter().any(|b| b.as_text().contains("child file contents")))));
        assert!(saved.messages.iter().any(|message| matches!(message, Message::ToolResult{tool_call_id,is_error:true,..} if tool_call_id=="child-write")));
        assert!(!workspace.join("blocked.txt").exists());
        assert!(messages.iter().any(|message| matches!(message, Message::ToolResult{tool_call_id,content,..} if tool_call_id == "delegate-1" && content.iter().any(|b| b.as_text().contains("Read task.txt in the child session.")))));
        let child_request = provider.call(1);
        assert_eq!(child_request.model.id, "local-model");
        assert_eq!(child_request.tool_names(), ["read", "write"]);
        let parent = sessions.load(&parent_id).await.unwrap();
        assert_eq!(parent.session.child_activity(), None);
        let link = parent
            .session
            .tree()
            .customs()
            .iter()
            .rev()
            .find(|row| row.custom_type == ChildAgentActivity::PARENT_RECORD)
            .unwrap();
        assert_eq!(
            serde_json::from_value::<ChildAgentActivity>(link.data.clone()).unwrap(),
            *finished
        );
    }
}
