//! Task checklist inputs shared by the planning tool and transcript views.

use async_trait::async_trait;
use micro_tools::Tool;
use micro_types::{ToolDefinition, ToolExecutionMode};
pub use micro_ui_core::tasks::{
    accepted_task_input as accepted_input, is_task_tool, TaskStatus,
    UPDATE_PLAN_TOOL as UPDATE_PLAN,
};
use serde_json::{json, Value};

#[derive(Debug)]
pub struct TaskList<'a> {
    pub steps: Vec<(&'a str, TaskStatus)>,
    pub explanation: Option<&'a str>,
}

impl TaskList<'_> {
    pub fn completed(&self) -> usize {
        self.steps
            .iter()
            .filter(|(_, status)| *status == TaskStatus::Completed)
            .count()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.steps
            .iter()
            .position(|(_, status)| *status == TaskStatus::Running)
            .or_else(|| {
                self.steps
                    .iter()
                    .position(|(_, status)| *status == TaskStatus::Pending)
            })
    }
}

/// The list fields and label field used by supported planning tools.
fn fields(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "TodoWrite" | "todowrite" | "todo_write" | "write_todos" => Some(("todos", "content")),
        UPDATE_PLAN => Some(("plan", "step")),
        _ => None,
    }
}

pub fn parse<'a>(name: &str, args: &'a Value) -> Option<TaskList<'a>> {
    let (list, label) = fields(name)?;
    let steps = args.get(list)?.as_array()?;
    let steps = steps
        .iter()
        .map(|step| {
            let status = match step.get("status")?.as_str()? {
                "pending" => TaskStatus::Pending,
                "in_progress" | "running" => TaskStatus::Running,
                "completed" => TaskStatus::Completed,
                _ => return None,
            };
            let text = step.get(label)?.as_str()?.trim();
            (!text.is_empty()).then_some((text, status))
        })
        .collect::<Option<_>>()?;
    let explanation = args
        .get("explanation")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    Some(TaskList { steps, explanation })
}

pub(crate) struct UpdatePlan;

#[async_trait]
impl Tool for UpdatePlan {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: UPDATE_PLAN.into(),
            description: "Replace the thread's task checklist. For work with several distinct steps, start a checklist and update it as work progresses. Include every step you want to keep. Set at most one step to in_progress. Send an empty plan to clear the checklist.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "explanation": { "type": "string" },
                    "plan": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "step": { "type": "string", "minLength": 1 },
                                "status": { "type": "string", "enum": ["pending", "in_progress", "completed"] }
                            },
                            "required": ["step", "status"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["plan"],
                "additionalProperties": false
            }),
            constrained_sampling: None,
        }
    }

    fn execution_mode(&self) -> Option<ToolExecutionMode> {
        Some(ToolExecutionMode::Sequential)
    }

    async fn execute(&self, arguments: &Value) -> Result<String, String> {
        let list = parse(UPDATE_PLAN, arguments).ok_or(
            "Provide a plan array of steps with nonempty labels and a status of pending, in_progress, or completed.",
        )?;
        let fields = arguments.as_object().expect("parsed a plan object");
        if fields
            .keys()
            .any(|key| !matches!(key.as_str(), "plan" | "explanation"))
            || fields
                .get("explanation")
                .is_some_and(|text| !text.is_string())
        {
            return Err("Supply a plan and an optional text explanation.".into());
        }
        let steps = fields["plan"].as_array().expect("parsed a plan array");
        if steps.iter().any(|step| {
            step.as_object().is_none_or(|step| step.len() != 2) || step["status"] == "running"
        }) {
            return Err("Each plan step must contain step and status. Use in_progress for the current step.".into());
        }
        if list
            .steps
            .iter()
            .filter(|(_, status)| *status == TaskStatus::Running)
            .count()
            > 1
        {
            return Err("At most one plan step can be in progress.".into());
        }

        let output = json!({ "updated_plan": arguments }).to_string();
        if output.chars().count() > micro_tools::MAX_OUTPUT_CHARS {
            return Err("Shorten the plan or explanation and retry.".into());
        }
        Ok(output)
    }
}

pub(crate) const PROPOSE_PLAN: &str = "propose_plan";

pub(crate) struct ProposePlan;

#[async_trait]
impl Tool for ProposePlan {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: PROPOSE_PLAN.into(),
            description: "Present a proposed plan for the user to review. Supply the complete plan as Markdown.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "markdown": { "type": "string", "minLength": 1 } },
                "required": ["markdown"],
                "additionalProperties": false
            }),
            constrained_sampling: None,
        }
    }

    fn execution_mode(&self) -> Option<ToolExecutionMode> {
        Some(ToolExecutionMode::Sequential)
    }

    async fn execute(&self, arguments: &Value) -> Result<String, String> {
        let fields = arguments.as_object().ok_or("Supply a Markdown plan.")?;
        let markdown = fields
            .get("markdown")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .ok_or("Supply a nonempty Markdown plan.")?;
        if fields.len() != 1 || markdown.chars().count() > micro_tools::MAX_OUTPUT_CHARS {
            return Err("Supply only a Markdown plan within the tool output limit.".into());
        }
        let output = json!({"proposed_plan": markdown}).to_string();
        if output.chars().count() > micro_tools::MAX_OUTPUT_CHARS {
            return Err("Shorten the plan and retry.".into());
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn proposed_plan_preserves_the_accepted_markdown() {
        let tool = ProposePlan;
        let input = json!({"markdown": "# Plan\n\n- Inspect\n- Verify"});
        let output = tool.execute(&input).await.unwrap();
        let value: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(value["proposed_plan"], input["markdown"]);
        assert!(tool.execute(&json!({"markdown": "  "})).await.is_err());
        assert!(tool
            .execute(&json!({"markdown": "Plan", "extra": true}))
            .await
            .is_err());
    }

    #[test]
    fn parses_supported_inputs_and_prefers_the_in_progress_step() {
        let args = json!({"todos":[
            {"content":"Inspect", "status":"pending"},
            {"content":"Build", "status":"running"},
            {"content":"Read", "status":"completed"}
        ]});
        let list = parse("TodoWrite", &args).unwrap();
        assert_eq!(list.completed(), 1);
        assert_eq!(list.current_index(), Some(1));
        assert!(parse("bash", &args).is_none());
    }

    #[tokio::test]
    async fn native_tool_accepts_full_replacements_and_rejects_malformed_steps() {
        let tool = UpdatePlan;
        let arguments = json!({"plan":[
            {"step":"Read", "status":"completed"},
            {"step":"Verify", "status":"in_progress"}
        ], "explanation":"Ready to verify"});
        let output = tool.execute(&arguments).await.unwrap();
        assert_eq!(accepted_input(&output), Some(arguments));
        for invalid in [
            json!({"plan":[{"step":" ", "status":"pending"}]}),
            json!({"plan":[{"step":"Read", "status":"running"}]}),
            json!({"plan":[{"step":"Read", "status":"pending", "extra":true}]}),
            json!({"plan":[
                {"step":"Read", "status":"in_progress"},
                {"step":"Verify", "status":"in_progress"}
            ]}),
            json!({"plan":[], "explanation":false}),
        ] {
            assert!(tool.execute(&invalid).await.is_err(), "{invalid}");
        }
        let cleared = tool.execute(&json!({"plan":[]})).await.unwrap();
        assert_eq!(accepted_input(&cleared), Some(json!({"plan":[]})));
    }
}
