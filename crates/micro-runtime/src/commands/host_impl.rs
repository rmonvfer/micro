use super::*;

#[async_trait]
impl micro_rpc::PromptResources for CliCommands {
    fn commands(&self) -> Vec<micro_rpc::SlashCommand> {
        self.prompts
            .iter()
            .map(|prompt| micro_rpc::SlashCommand {
                name: prompt.name.clone(),
                description: prompt.description.clone(),
                source: "prompt".to_string(),
            })
            .chain(self.skills.iter().map(|skill| micro_rpc::SlashCommand {
                name: skill.name.clone(),
                description: skill.description.clone(),
                source: "skill".to_string(),
            }))
            .collect()
    }

    async fn expand(&self, input: &str) -> std::result::Result<Option<String>, String> {
        if command_parts(input).is_some_and(|(name, _)| micro_commands::find(name).is_some()) {
            return Ok(None);
        }
        let outcome = match self.prompt_command(input) {
            Some(outcome) => Some(outcome),
            None => self.skill_command(input).await,
        };
        match outcome {
            Some(CommandOutcome::Send { prompt }) => Ok(Some(prompt)),
            Some(other) => Err(other
                .text()
                .unwrap_or("Could not expand prompt resource")
                .to_string()),
            None => Ok(None),
        }
    }
}

#[async_trait]
impl Commands for CliCommands {
    fn command_menu(&self) -> Option<Vec<MenuItem>> {
        Some(self.command_menu())
    }

    async fn session_observability(
        &mut self,
    ) -> Option<(Option<f64>, micro_types::Usage, micro_types::Usage)> {
        let bill = micro_commands::bill(&self.sessions, &self.catalog, &self.session_id)
            .await
            .ok()?;
        let cost = if bill.total == 0.0 && (!bill.unmetered.is_empty() || !bill.unpriced.is_empty())
        {
            None
        } else {
            Some(bill.total)
        };
        let total = bill
            .turns
            .iter()
            .filter(|turn| turn.on_current_branch)
            .fold(micro_types::Usage::default(), |mut total, turn| {
                total.input = total.input.saturating_add(turn.usage.input);
                total.output = total.output.saturating_add(turn.usage.output);
                total.cache_read = total.cache_read.saturating_add(turn.usage.cache_read);
                total.cache_write = total.cache_write.saturating_add(turn.usage.cache_write);
                total
            });
        let last = bill
            .turns
            .iter()
            .rev()
            .find(|turn| turn.on_current_branch)
            .map(|turn| turn.usage)
            .unwrap_or_default();
        Some((cost, total, last))
    }

    /// What the user typed, before anything is done with it.
    async fn submitted(&mut self, line: String) -> Option<String> {
        let answers = crate::extensions::consult(
            self.extensions.as_ref(),
            "input",
            serde_json::json!({ "text": line, "source": "interactive" }),
        )
        .await;

        let mut line = line;
        for answer in answers {
            match answer.get("action").and_then(serde_json::Value::as_str) {
                Some("handled") => return None,
                Some("transform") => {
                    if let Some(text) = answer.get("text").and_then(serde_json::Value::as_str) {
                        line = text.to_string();
                    }
                }

                _ => {}
            }
        }
        Some(line)
    }

    async fn shortcut(&mut self, key: &str) -> bool {
        let Some(host) = self.extensions.clone() else {
            return false;
        };
        let bound = host.loaded().extensions.iter().any(|extension| {
            extension
                .shortcuts
                .iter()
                .any(|shortcut| shortcut.key == key)
        });
        if !bound {
            return false;
        }

        let _ = host
            .ask_event("shortcut", serde_json::json!({ "key": key }))
            .await;
        true
    }

    async fn thinking_changed(&mut self, level: micro_types::ThinkingLevel, save: bool) {
        self.thinking = level;
        if save && let Err(error) = self.remember_thinking(level) {
            eprintln!("note: thinking level was not saved as the default: {error}");
        }
    }

    async fn compacting(&mut self) -> bool {
        !crate::extensions::cancelled(
            self.extensions.as_ref(),
            "session_before_compact",
            serde_json::json!({
                "branchEntries": self.branch_entries().await,
                "reason": "manual",
                "willRetry": false,
            }),
        )
        .await
    }

    async fn compacted(&mut self, summary: &str) {
        crate::extensions::announce(
            self.extensions.as_ref(),
            "session_compact",
            serde_json::json!({
                "compactionEntry": { "summary": summary },
                "fromExtension": false,
                "reason": "manual",
                "willRetry": false,
            }),
        )
        .await;
    }

    async fn before_bash(
        &mut self,
        command: &str,
        exclude_from_context: bool,
        cwd: &str,
    ) -> Option<BashRun> {
        let answers = crate::extensions::consult(
            self.extensions.as_ref(),
            "user_bash",
            serde_json::json!({
                "command": command,
                "excludeFromContext": exclude_from_context,
                "cwd": cwd,
            }),
        )
        .await;

        if let Some(overridden) = answers.iter().find_map(|answer| {
            let result = answer.get("result")?;
            let output = result
                .get("output")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let failed = result
                .get("cancelled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
                || result
                    .get("exitCode")
                    .and_then(serde_json::Value::as_i64)
                    .is_some_and(|code| code != 0);
            Some(BashRun { output, failed })
        }) {
            return Some(overridden);
        }

        // Route `!` shell escapes through the active session sandbox policy rather than raw `sh -c`.
        let wrapped = self.sandbox.sandbox().wrap(
            "sh",
            vec!["-c".to_string(), command.to_string()],
            std::path::Path::new(cwd),
        );
        let finished = tokio::process::Command::from(wrapped.to_std_command())
            .stdin(std::process::Stdio::null())
            .output()
            .await;

        let (output, failed) = match finished {
            Ok(result) => {
                let mut text = String::from_utf8_lossy(&result.stdout).into_owned();
                let errors = String::from_utf8_lossy(&result.stderr);
                if !errors.is_empty() {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    text.push_str(&errors);
                }
                (text.trim_end().to_string(), !result.status.success())
            }
            Err(error) => (format!("cannot run the command: {error}"), true),
        };
        Some(BashRun { output, failed })
    }

    /// What a submitted line means, in the order the names are claimed.
    fn begin_model_refresh(&mut self) -> Option<tokio::sync::oneshot::Receiver<Listings>> {
        let (sender, receiver) = tokio::sync::oneshot::channel();

        tokio::spawn(async move {
            let client = reqwest::Client::new();

            let copilot = match micro_auth::AuthStore::open() {
                Ok(store) => {
                    store
                        .resolve(micro_auth::GITHUB_COPILOT)
                        .await
                        .ok()
                        .map(|credential| {
                            let token = credential.token().to_string();
                            let base = micro_auth::copilot::base_url_from_token(&token)
                                .unwrap_or_else(|| micro_models::COPILOT_BASE_URL.to_string());
                            (token, base)
                        })
                }
                Err(_) => None,
            };
            let mut listings = Listings::default();
            match micro_models::fetch_openrouter(&client).await {
                Ok(models) => listings.models.extend(models),
                Err(error) => listings.errors.push(error.to_string()),
            }
            if let Some((token, base)) = &copilot {
                match micro_models::fetch_copilot(&client, token, base).await {
                    Ok(models) => listings.models.extend(models),
                    Err(error) => listings.errors.push(error.to_string()),
                }
            }
            let _ = sender.send(listings);
        });
        Some(receiver)
    }

    async fn apply_model_refresh(&mut self, listings: Listings) -> Option<Picker> {
        if !listings.models.is_empty() {
            self.catalog.merge_listing(listings.models);
        }

        let context = self.context(ConversationState::default());
        match micro_commands::dispatch("/model", &context).await {
            Some(CommandOutcome::Choose(picker)) => Some(picker),
            _ => None,
        }
    }

    async fn dispatch(&mut self, line: &str, state: ConversationState) -> Option<CommandOutcome> {
        let state = match command_parts(line) {
            Some(("fork", _)) => ConversationState {
                message_count: self.session.lock().await.branch().len(),
                ..state
            },
            _ => state,
        };

        self.model_source = match command_parts(line) {
            Some(("model", argument))
                if matches!(argument.trim(), "next" | "previous" | "prev") =>
            {
                micro_agent::ModelSource::Cycle
            }
            _ => micro_agent::ModelSource::Set,
        };

        if let Some(("sandbox", argument)) = command_parts(line) {
            return Some(self.sandbox_command(Some(argument)));
        }
        if let Some(("mcp", argument)) = command_parts(line) {
            return Some(crate::mcp::command(&self.mcp, argument));
        }

        let claimed =
            command_parts(line).is_some_and(|(name, _)| micro_commands::find(name).is_some());
        if claimed {
            return micro_commands::dispatch(line, &self.context(state)).await;
        }
        if let Some(outcome) = self.prompt_command(line) {
            return Some(outcome);
        }
        if let Some(outcome) = self.skill_command(line).await {
            return Some(outcome);
        }
        if let Some(outcome) = self.extension_command(line).await {
            return Some(outcome);
        }

        micro_commands::dispatch(line, &self.context(state)).await
    }

    async fn apply(&mut self, outcome: CommandOutcome) -> Applied {
        match outcome {
            CommandOutcome::Fork {
                session_id,
                entry_id,
                leaf,
                draft,
                whole,
            } => {
                self.fork(&session_id, &entry_id, leaf.as_deref(), draft, whole)
                    .await
            }

            CommandOutcome::Branch { entry_id } => self.branch(&entry_id).await,

            CommandOutcome::Rename { title } => self.rename(&title).await,

            CommandOutcome::Trust { trusted } => self.trust(trusted).await,

            CommandOutcome::Sandbox { argument } => self.sandbox(argument.as_deref()).await,

            CommandOutcome::Mcp { argument } => {
                crate::mcp::apply(&self.mcp, &argument, self.notifier.as_ref()).await
            }

            CommandOutcome::Reload => self.reload().await,

            CommandOutcome::Import { path } => self.import(&path).await,

            CommandOutcome::Export { path } => {
                let lock = self.session.lock().await;
                let target = self
                    .workspace
                    .join(path.unwrap_or_else(|| format!("micro-{}.html", lock.id())));
                let result = match target.extension().and_then(|extension| extension.to_str()) {
                    Some("html") => lock.export_html(&target).await,
                    Some("jsonl") => lock.export_jsonl(&target).await,
                    _ => return Applied::error("Choose an .html or .jsonl export path"),
                };
                match result {
                    Ok(()) => Applied::note(format!("Exported to {}", target.display())),
                    Err(error) => {
                        Applied::error(format!("Could not export the conversation: {error}"))
                    }
                }
            }

            CommandOutcome::Share => self.share().await,

            CommandOutcome::ReportBug(action) => self.report_bug(action).await,

            CommandOutcome::RemoteControl { action } => self.remote(action).await,

            CommandOutcome::SetModel { model, save } => self.swap_to(&model, save).await,

            CommandOutcome::SetProvider { provider } => {
                let canonical = micro_auth::canonical_provider(provider).to_string();
                match self
                    .catalog
                    .models()
                    .iter()
                    .find(|model| model.provider == canonical)
                    .cloned()
                {
                    Some(model) => self.swap_to(&model, false).await,
                    None => Applied::error(format!("No models are known for {provider}.")),
                }
            }

            CommandOutcome::Resume { session_id } => self.resume(&session_id).await,

            CommandOutcome::Clear => self.start_new_session().await,

            other => Applied::error(format!("Nothing here knows how to carry out {other:?}.")),
        }
    }

    async fn finish_device_login(
        &mut self,
        pending: Box<micro_auth::PendingDeviceLogin>,
    ) -> Applied {
        let provider = pending.provider.clone();
        if let Err(error) = self.auth.complete_device_login(&pending).await {
            return Applied::error(format!("Sign-in failed: {error}"));
        }
        self.signed_in(&provider).await
    }

    async fn finish_browser_login(
        &mut self,
        pending: Box<micro_auth::PendingBrowserLogin>,
        pasted: tokio::sync::oneshot::Receiver<String>,
    ) -> Applied {
        let provider = pending.provider.clone();
        let manual = async move { pasted.await.ok() };
        if let Err(error) = self.auth.complete_browser_login(&pending, manual).await {
            return Applied::error(format!("Sign-in failed: {error}"));
        }
        self.signed_in(&provider).await
    }

    async fn store_api_key(&mut self, provider: String, key: String) -> Applied {
        if let Err(error) = self.auth.store_api_key(&provider, &key) {
            return Applied::error(error.to_string());
        }
        self.signed_in(&provider).await
    }
}

/// What an Anthropic subscription credential looks like.
pub(super) const ANTHROPIC_OAUTH_PREFIX: &str = "sk-ant-oat";

/// Said when a subscription credential is used from here.
pub(super) const ANTHROPIC_SUBSCRIPTION_AUTH_WARNING: &str =
    "Anthropic subscription auth is active. Third-party harness usage draws from extra \
     usage and is billed per token, not your Claude plan limits. Manage extra usage at \
     https://claude.ai/settings/usage. Disable this warning in /settings.";

/// `1 skill` but `2 skills`, so a count reads as a sentence.
pub(super) fn counted(count: usize, thing: &str) -> String {
    match count {
        1 => format!("1 {thing}"),
        other => format!("{other} {thing}s"),
    }
}

/// The name and arguments of a slash command, or nothing when the line is not one.
pub(super) fn command_parts(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim().strip_prefix('/')?;
    Some(match rest.split_once(char::is_whitespace) {
        Some((name, arguments)) => (name, arguments.trim()),
        None => (rest, ""),
    })
}
