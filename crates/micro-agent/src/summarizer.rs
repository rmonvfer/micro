//! Summarizing a conversation by asking the model that produced it.

use async_trait::async_trait;
use micro_context::ContextError;
use micro_context::Result;
use micro_context::Summarizer;
use micro_context::Summary;
use micro_context::COMPACTION_PROMPT;
use micro_provider::ApiKey;
use micro_provider::Provider;
use micro_types::AssistantMessage;
use micro_types::CompactionCost;
use micro_types::Context;
use micro_types::Message;
use micro_types::Model;
use micro_types::ModelPricing;
use micro_types::StreamEvent;
use micro_types::ThinkingLevel;
use std::sync::Arc;

/// A [`Summarizer`] backed by the same provider the agent talks to.
pub struct ProviderSummarizer {
    provider: Arc<dyn Provider>,
    model: Model,
    api_key: ApiKey,
    pricing: Option<ModelPricing>,
    /// What the conversation being summarized is called.
    cache_key: Option<String>,
    /// The model's context window, which the summary request must fit inside.
    context_window: Option<usize>,
}

impl ProviderSummarizer {
    pub fn new(provider: Arc<dyn Provider>, model: Model, api_key: impl Into<ApiKey>) -> Self {
        ProviderSummarizer {
            provider,
            model,
            api_key: api_key.into(),
            pricing: None,
            cache_key: None,
            context_window: None,
        }
    }

    /// Record the rates used to price the summary this model writes.
    pub fn with_pricing(mut self, pricing: ModelPricing) -> Self {
        self.pricing = Some(pricing);
        self
    }

    /// Keep each summary request inside a context window of `tokens`.
    pub fn with_context_window(mut self, tokens: usize) -> Self {
        self.context_window = Some(tokens);
        self
    }

    /// Summarize as part of a named conversation.
    pub fn for_conversation(mut self, key: Option<String>) -> Self {
        self.cache_key = key;
        self
    }

    /// Ask `model` once: the finished message, or what the provider refused it with.
    async fn request(
        &self,
        model: &Model,
        context: &Context,
    ) -> Result<std::result::Result<AssistantMessage, String>> {
        let api_key = self
            .api_key
            .current()
            .await
            .map_err(ContextError::summarizer)?;
        let mut stream = self
            .provider
            .stream(model.clone(), context.clone(), api_key);

        while let Some(event) = stream.recv().await {
            match event {
                StreamEvent::Done { message } => return Ok(Ok(message)),
                StreamEvent::Error { message } => return Ok(Err(message)),
                _ => {}
            }
        }
        Err(ContextError::summarizer(
            "the provider closed the stream without a summary",
        ))
    }
}

#[async_trait]
impl Summarizer for ProviderSummarizer {
    async fn summarize(&self, messages: &[Message], instructions: Option<&str>) -> Result<Summary> {
        let transcript = micro_context::render_transcript(messages);
        let mut prompt = format!("{transcript}\n{COMPACTION_PROMPT}");
        if let Some(instructions) = instructions.map(str::trim).filter(|text| !text.is_empty()) {
            prompt.push_str("\n\nAdditional user instructions for this summary:\n");
            prompt.push_str(instructions);
        }
        let context = Context {
            system_prompt: None,
            messages: vec![Message::user(prompt)],
            tools: Vec::new(),
            headers: Vec::new(),
            cache_key: self.cache_key.clone(),
        };

        let mut model = self.model.clone();

        // A model that cannot stop reasoning reasons as little as it offers.
        model.thinking = model.clamp_thinking(ThinkingLevel::Off);

        if let Some(window) = self.context_window {
            model.max_tokens = micro_context::output_budget(&context, window, model.max_tokens);
        }

        let message = match self.request(&model, &context).await? {
            Ok(message) => message,
            Err(error) => match crate::affordable_limit(model.max_tokens, &error) {
                Some(limit) => {
                    model.max_tokens = limit;
                    self.request(&model, &context)
                        .await?
                        .map_err(ContextError::summarizer)?
                }
                None => return Err(ContextError::summarizer(error)),
            },
        };

        let summary = message.text().trim().to_string();
        if summary.is_empty() {
            return Err(ContextError::summarizer("the model returned no summary"));
        }
        Ok(Summary {
            text: summary,

            cost: CompactionCost {
                charged: message.charged,
                usage: message.usage,
                provider: message.provider,
                model: message.model,
                pricing: self.pricing.clone(),
            },
        })
    }
}
