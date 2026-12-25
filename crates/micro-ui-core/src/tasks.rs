//! UI-neutral task checklist model shared across planning tools and frontends.

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

pub const UPDATE_PLAN_TOOL: &str = "update_plan";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    Running,
    Completed,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct TaskItem {
    pub text: String,
    pub status: TaskStatus,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct TaskList {
    pub items: Vec<TaskItem>,
    pub explanation: Option<String>,
}

impl TaskList {
    pub fn completed(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.status == TaskStatus::Completed)
            .count()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.items
            .iter()
            .position(|item| item.status == TaskStatus::Running)
            .or_else(|| {
                self.items
                    .iter()
                    .position(|item| item.status == TaskStatus::Pending)
            })
    }
}

fn fields(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "TodoWrite" | "todowrite" | "todo_write" | "write_todos" => Some(("todos", "content")),
        UPDATE_PLAN_TOOL => Some(("plan", "step")),
        _ => None,
    }
}

pub fn is_task_tool(name: &str) -> bool {
    fields(name).is_some()
}

pub fn parse_task_list(name: &str, args: &Value) -> Option<TaskList> {
    let (list, label) = fields(name)?;
    let steps = args.get(list)?.as_array()?;
    let items = steps
        .iter()
        .map(|step| {
            let status = match step.get("status")?.as_str()? {
                "pending" => TaskStatus::Pending,
                "in_progress" | "running" => TaskStatus::Running,
                "completed" => TaskStatus::Completed,
                _ => return None,
            };
            let text = step.get(label)?.as_str()?.trim();
            (!text.is_empty()).then(|| TaskItem {
                text: text.to_string(),
                status,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let explanation = args
        .get("explanation")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string);
    Some(TaskList { items, explanation })
}

pub fn accepted_task_input(output: &str) -> Option<Value> {
    let mut result: Value = serde_json::from_str(output).ok()?;
    result.as_object_mut()?.remove("updated_plan")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_update_plan_and_tracks_progress() {
        assert!(is_task_tool("update_plan"));
        assert!(is_task_tool("TodoWrite"));
        assert!(!is_task_tool("read"));

        let list = parse_task_list(
            "update_plan",
            &serde_json::json!({
                "explanation": "Step through fixes",
                "plan": [
                    { "step": "Read audit", "status": "completed" },
                    { "step": "Apply fix", "status": "in_progress" },
                    { "step": "Verify", "status": "pending" }
                ]
            }),
        )
        .unwrap();

        assert_eq!(list.completed(), 1);
        assert_eq!(list.current_index(), Some(1));
        assert_eq!(list.explanation.as_deref(), Some("Step through fixes"));
    }
}
