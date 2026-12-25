//! Plain-language descriptions of tool calls: "Read src/main.rs",
//! "Ran cargo test", and summaries of a run of them.

use crate::transcript::{ToolCall, ToolStatus};

/// What a tool call did, ready to show on one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolLabel {
    pub icon: &'static str,
    /// The past-tense verb, or the present-tense one while the call runs.
    pub verb: String,
    /// What the call acted on: a path, a command, a pattern.
    pub target: Option<String>,
    /// Whether the target reads best in the code font.
    pub code: bool,
    /// Lines an edit added and removed.
    pub added: usize,
    pub removed: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Read,
    Edit,
    Command,
    Search,
    Task,
    Other,
}

fn kind(name: &str) -> Kind {
    match name {
        "read" | "ls" | "micro_docs" => Kind::Read,
        "write" | "edit" | "multi_edit" => Kind::Edit,
        "bash" => Kind::Command,
        "grep" | "find" | "glob" | "tool_search" => Kind::Search,
        name if micro_runtime::tasks::is_task_tool(name) => Kind::Task,
        _ => Kind::Other,
    }
}

pub(super) fn is_dynamic(name: &str) -> bool {
    matches!(kind(name), Kind::Other)
}

pub fn describe(call: &ToolCall, running: bool) -> ToolLabel {
    let summary = micro_tools::describe_call(&call.name, &call.arguments);
    let icon = match call.name.as_str() {
        "ls" => "folder",
        "request_sandbox_access" => "circle-alert",
        _ => match summary.kind {
            micro_tools::ToolKind::Read => "eye",
            micro_tools::ToolKind::Edit => "square-pen",
            micro_tools::ToolKind::Command => "terminal",
            micro_tools::ToolKind::Search => "search",
            micro_tools::ToolKind::Web => "globe",
            micro_tools::ToolKind::Task => "square-check",
            micro_tools::ToolKind::Other => "wrench",
        },
    };
    let verb = summary.verb(running).to_owned();
    let target = summary.target;
    let code = matches!(call.name.as_str(), "bash" | "grep" | "find" | "glob");
    let added = summary.added_lines;
    let removed = summary.removed_lines;
    let verb = if call.status == ToolStatus::Failed {
        match call.name.as_str() {
            "bash" if target.is_none() => "Failed command".to_owned(),
            "bash" => "Failed".to_owned(),
            "read" | "micro_docs" => "Failed to read".to_owned(),
            "write" => "Failed to write".to_owned(),
            "edit" | "multi_edit" => "Failed to edit".to_owned(),
            "ls" => "Failed to list".to_owned(),
            "grep" | "find" | "glob" | "tool_search" => "Failed to search".to_owned(),
            _ => format!("{verb} failed"),
        }
    } else {
        verb
    };
    ToolLabel {
        icon,
        verb,
        target,
        code,
        added,
        removed,
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

pub(super) fn group_icon(calls: &[ToolCall]) -> &'static str {
    let Some(first) = calls.first().map(|call| kind(&call.name)) else {
        return "hammer";
    };
    if calls.iter().any(|call| kind(&call.name) != first) {
        return "hammer";
    }
    match first {
        Kind::Read => "eye",
        Kind::Edit => "square-pen",
        Kind::Command => "terminal",
        Kind::Search => "search",
        Kind::Task => "square-check",
        Kind::Other => "wrench",
    }
}

/// One line for a finished run of tool calls: "Explored 4 files, ran 2
/// commands, edited 1 file".
pub fn summarize(calls: &[&ToolCall]) -> String {
    let count = |wanted: Kind| {
        calls
            .iter()
            .filter(|call| kind(&call.name) == wanted)
            .count()
    };
    let mut parts = Vec::new();
    let read = count(Kind::Read);
    let searched = count(Kind::Search);
    let edited = count(Kind::Edit);
    let ran = count(Kind::Command);
    let task_updates = count(Kind::Task);
    let other = count(Kind::Other);
    if read > 0 {
        parts.push(format!("explored {}", plural(read, "file", "files")));
    }
    if searched > 0 {
        parts.push(format!("searched {}", plural(searched, "time", "times")));
    }
    if edited > 0 {
        parts.push(format!("edited {}", plural(edited, "file", "files")));
    }
    if ran > 0 {
        parts.push(format!("ran {}", plural(ran, "command", "commands")));
    }
    if task_updates > 0 {
        parts.push(plural(task_updates, "task update", "task updates"));
    }
    if other > 0 {
        parts.push(format!("used {}", plural(other, "tool", "tools")));
    }
    let sentence = parts.join(", ");
    let mut chars = sentence.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "No tools used".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    fn call(name: &str, arguments: Value) -> ToolCall {
        ToolCall {
            id: "1".into(),
            name: name.into(),
            arguments,
            output: String::new(),
            status: ToolStatus::Done,
            nested: Vec::new(),
            child: None,
        }
    }

    #[test]
    fn describes_known_tools_in_plain_words() {
        let read = describe(&call("read", json!({ "path": "src/main.rs" })), false);
        assert_eq!(read.verb, "Read");
        assert_eq!(read.target.as_deref(), Some("src/main.rs"));

        let bash = describe(&call("bash", json!({ "command": "cargo test\nls" })), true);
        assert_eq!(bash.verb, "Running");
        assert_eq!(bash.target.as_deref(), Some("cargo test"));
        assert!(bash.code);

        let edit = describe(
            &call(
                "edit",
                json!({ "path": "a.rs", "old_string": "a\nb", "new_string": "c" }),
            ),
            false,
        );
        assert_eq!((edit.added, edit.removed), (1, 2));

        let unknown = describe(&call("web_search", json!({ "query": "gpui" })), false);
        assert_eq!(unknown.verb, "Web search");
        assert_eq!(unknown.target.as_deref(), Some("gpui"));
    }

    #[test]
    fn summarizes_a_run_of_calls() {
        let calls = [
            call("read", json!({})),
            call("read", json!({})),
            call("bash", json!({})),
            call("edit", json!({})),
        ];
        let refs: Vec<&ToolCall> = calls.iter().collect();
        assert_eq!(
            summarize(&refs),
            "Explored 2 files, edited 1 file, ran 1 command"
        );
    }
}
