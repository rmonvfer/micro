use std::collections::HashSet;

use async_trait::async_trait;
use micro_commands::ui::{QuestionSpec, UiAsker};
use micro_tools::Tool;
use micro_types::ToolDefinition;
use serde_json::{json, Value};

pub(crate) struct AskUser(UiAsker);

impl AskUser {
    pub(crate) fn new(asker: UiAsker) -> Self {
        Self(asker)
    }
}

#[async_trait]
impl Tool for AskUser {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "ask_user".into(),
            description: "Ask the user one or more questions when important requirements or choices are unclear. Wait for the user to review and submit their answers.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "questions": {
                        "type": "array", "minItems": 1, "maxItems": 8,
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "question": { "type": "string" },
                                "options": {
                                    "type": "array", "maxItems": 9,
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "label": { "type": "string" },
                                            "description": { "type": "string" }
                                        },
                                        "required": ["label"],
                                        "additionalProperties": false
                                    }
                                },
                                "multi_select": { "type": "boolean" }
                            },
                            "required": ["id", "question"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["questions"],
                "additionalProperties": false
            }),
            constrained_sampling: None,
        }
    }

    async fn execute(&self, arguments: &Value) -> Result<String, String> {
        let questions: Vec<QuestionSpec> =
            serde_json::from_value(arguments["questions"].clone())
                .map_err(|error| format!("Invalid questions: {error}"))?;
        if questions.is_empty() || questions.len() > 8 {
            return Err("Supply between one and eight questions.".into());
        }
        let mut ids = HashSet::new();
        for question in &questions {
            if question.id.trim().is_empty()
                || !ids.insert(&question.id)
                || question.question.trim().is_empty()
            {
                return Err("Each question needs a unique ID and non-empty text.".into());
            }
            let mut labels = HashSet::new();
            if question.options.len() > 9
                || question
                    .options
                    .iter()
                    .any(|option| option.label.trim().is_empty() || !labels.insert(&option.label))
            {
                return Err(
                    "Supply at most nine options with distinct, non-empty labels per question."
                        .into(),
                );
            }
        }
        Ok(self.0.ask_questions(questions).await.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tool_waits_for_the_batch_answer_and_handles_dismissal() {
        let (asker, mut requests) = micro_commands::ui::ui_channel();
        let tool = AskUser::new(asker);
        let questions = json!({
            "questions": [
                { "id": "delivery", "question": "Delivery?", "options": [{ "label": "Email" }] },
                { "id": "features", "question": "Features?", "multi_select": true,
                    "options": [{ "label": "Search" }, { "label": "Export", "description": "As CSV" }] }
            ]
        });
        let answer =
            json!({ "answers": { "delivery": ["Today"], "features": ["Search", "Export"] } });
        for response in [Some(answer.clone()), None] {
            let invoking = tool.execute(&questions);
            tokio::pin!(invoking);
            let mut request = tokio::select! {
                request = requests.recv() => request.unwrap(),
                _ = &mut invoking => panic!("the tool should wait for a response"),
            };
            assert_eq!(request.questions.len(), 2);
            assert!(request.questions[1].multi_select);
            assert_eq!(
                request.questions[1].options[1].description.as_deref(),
                Some("As CSV")
            );
            assert!(request.is_pending());
            let expected = match response {
                Some(response) => {
                    request.answer(response.clone());
                    response
                }
                None => {
                    request.cancel();
                    json!({ "cancelled": true })
                }
            };
            let output: Value = serde_json::from_str(&invoking.await.unwrap()).unwrap();
            assert_eq!(output, expected);
        }
    }
}
