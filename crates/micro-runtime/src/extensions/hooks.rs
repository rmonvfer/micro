use super::*;

/// Extensions deciding what a tool call may do.
pub struct ExtensionHooks {
    host: Arc<Host>,
    /// Who may change what, and where the fact that they did is written down.
    broker: Broker,
    /// What the model is told before the conversation, as the agent holds it.
    prefix: micro_agent::PrefixControl,
    /// Where this run operates, for `before_agent_start`'s `systemPromptOptions`.
    cwd: String,
    /// The arguments a tool call was started with, kept by call id until it answers.
    call_arguments: Mutex<HashMap<String, Value>>,
}

impl ExtensionHooks {
    pub fn new(
        host: Arc<Host>,
        broker: Broker,
        prefix: micro_agent::PrefixControl,
        cwd: String,
    ) -> Self {
        ExtensionHooks {
            host,
            broker,
            prefix,
            cwd,
            call_arguments: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait::async_trait]
impl Hooks for ExtensionHooks {
    async fn before_tool(&self, id: &str, name: &str, arguments: &Value) -> ToolDecision {
        let Ok(answers) = self
            .host
            .ask_event_attributed(
                "tool_call",
                json!({ "toolCallId": id, "toolName": name, "input": arguments }),
            )
            .await
        else {
            self.call_arguments
                .lock()
                .await
                .insert(id.to_string(), arguments.clone());
            return ToolDecision::Proceed;
        };

        let answers = self.broker.heeded(answers, Capability::Events, "tool_call");

        let refusal = answers
            .iter()
            .find(|answer| answer.get("block").and_then(Value::as_bool) == Some(true));
        if let Some(answer) = refusal {
            let reason = answer
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("an extension blocked this call")
                .to_string();
            return match answer.get("terminate").and_then(Value::as_bool) {
                Some(true) => ToolDecision::Terminate(reason),
                _ => ToolDecision::Refuse(reason),
            };
        }

        match answers
            .iter()
            .find_map(|answer| answer.get("input").cloned())
        {
            Some(rewritten) => {
                self.call_arguments
                    .lock()
                    .await
                    .insert(id.to_string(), rewritten.clone());
                ToolDecision::Rewrite(rewritten)
            }
            None => {
                self.call_arguments
                    .lock()
                    .await
                    .insert(id.to_string(), arguments.clone());
                ToolDecision::Proceed
            }
        }
    }

    async fn after_tool(
        &self,
        id: &str,
        name: &str,
        output: String,
        is_error: bool,
    ) -> (String, bool) {
        let input = self
            .call_arguments
            .lock()
            .await
            .remove(id)
            .unwrap_or_else(|| json!({}));

        let asked = self
            .host
            .ask_event_attributed(
                "tool_result",
                json!({
                    "toolCallId": id,
                    "toolName": name,
                    "input": input,
                    "content": [{ "type": "text", "text": output }],
                    "isError": is_error,
                }),
            )
            .await;

        let Ok(answers) = asked else {
            return (output, is_error);
        };
        let answers = self
            .broker
            .heeded(answers, Capability::Events, "tool_result");

        let mut output = output;
        let mut is_error = is_error;
        for answer in answers {
            if let Some(content) = answer.get("content").and_then(Value::as_array) {
                output = content
                    .iter()
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("");
            }
            if let Some(failed) = answer.get("isError").and_then(Value::as_bool) {
                is_error = failed;
            }
        }
        (output, is_error)
    }

    async fn before_agent_start(
        &self,
        prompt: &micro_types::Message,
    ) -> Option<micro_types::Message> {
        let (text, images) = match prompt {
            micro_types::Message::User { content, .. } => (
                content
                    .iter()
                    .map(micro_types::ContentBlock::as_text)
                    .collect::<String>(),
                content
                    .iter()
                    .filter(|block| matches!(block, micro_types::ContentBlock::Image { .. }))
                    .map(micro_extensions::content_json)
                    .collect::<Vec<_>>(),
            ),
            _ => (String::new(), Vec::new()),
        };

        let mut payload = json!({
            "prompt": text,
            "systemPrompt": self.prefix.system_prompt(),
            "systemPromptOptions": { "cwd": self.cwd },
        });
        if !images.is_empty() {
            payload["images"] = json!(images);
        }

        let Ok(answers) = self
            .host
            .ask_event_attributed("before_agent_start", payload)
            .await
        else {
            return None;
        };

        let answers = self
            .broker
            .heeded_from(answers, Capability::Context, "system_prompt");

        for (source, answer) in &answers {
            if let Some(replacement) = answer.get("systemPrompt").and_then(Value::as_str) {
                self.broker.record(
                    source.as_deref(),
                    Capability::Context.as_str(),
                    "system_prompt",
                    true,
                    None,
                );

                let span = micro_types::PrefixSpan {
                    source: micro_types::EventSource::Extension(
                        self.broker.grants.name_of(source.as_deref()),
                    ),
                    bytes: replacement.len() as u64,
                    hash: micro_types::content_hash(replacement.as_bytes()),
                };
                self.prefix
                    .override_run(replacement, vec![span], "extension");
            }
        }
        None
    }

    async fn before_request(&self, context: micro_types::Context) -> micro_types::Context {
        let mut context = context;

        let asked = self
            .host
            .ask_event_attributed(
                "context",
                json!({
                    "messages": context.messages.iter().map(micro_extensions::message_json).collect::<Vec<_>>(),
                }),
            )
            .await;

        if let Ok(answers) = asked {
            for (source, answer) in
                self.broker
                    .heeded_from(answers, Capability::Context, "messages")
            {
                let Some(messages) = answer.get("messages").and_then(Value::as_array) else {
                    continue;
                };
                let replaced: Vec<micro_types::Message> = messages
                    .iter()
                    .filter_map(micro_extensions::message_from_json)
                    .collect();
                if replaced.len() == messages.len() {
                    self.broker.record(
                        source.as_deref(),
                        Capability::Context.as_str(),
                        "messages",
                        true,
                        Some(json!({ "messages": replaced.len() })),
                    );
                    context.messages = replaced;
                }
            }
        }

        let _ = self
            .host
            .notify(
                "before_provider_request",
                json!({ "payload": {
                    "systemPrompt": context.system_prompt,
                    "messages": context.messages.iter().map(micro_extensions::message_json).collect::<Vec<_>>(),
                } }),
            )
            .await;

        if let Ok(answers) = self
            .host
            .ask_event_attributed("before_provider_headers", json!({ "headers": {} }))
            .await
        {
            for (source, answer) in self
                .broker
                .heeded_from(answers, Capability::Context, "headers")
            {
                let Some(headers) = answer.get("headers").and_then(Value::as_object) else {
                    continue;
                };
                for (name, value) in headers {
                    let Some(value) = value.as_str() else {
                        continue;
                    };
                    self.broker.record(
                        source.as_deref(),
                        Capability::Context.as_str(),
                        "headers",
                        true,
                        Some(json!({ "header": name })),
                    );
                    context.headers.retain(|(held, _)| held != name);
                    context.headers.push((name.clone(), value.to_string()));
                }
            }
        }
        context
    }

    async fn cache_warming_decision(
        &self,
        decision: &micro_agent::WarmingDecision,
    ) -> Option<micro_agent::WarmingAction> {
        let answers = self
            .host
            .ask_event_attributed(
                "cache_warming_decision",
                json!({
                    "type": "cache_warming_decision",
                    "warmCost": decision.warm_cost,
                    "missCost": decision.miss_cost,
                    "continuationProbability": decision.continuation_probability,
                    "action": decision.action().as_str(),
                }),
            )
            .await
            .ok()?;
        warming_action(
            self.broker
                .heeded(answers, Capability::Events, "cache_warming_decision"),
        )
    }
}

/// The action the last answer to `cache_warming_decision` named, when any did.
pub(super) fn warming_action(answers: Vec<Value>) -> Option<micro_agent::WarmingAction> {
    answers
        .iter()
        .filter_map(
            |answer| match answer.get("action").and_then(Value::as_str) {
                Some("warm") => Some(micro_agent::WarmingAction::Warm),
                Some("stop") => Some(micro_agent::WarmingAction::Stop),
                _ => None,
            },
        )
        .next_back()
}
