//! Presentation-neutral summaries of tool invocations shared across UIs.

use serde_json::Value;

/// Broad category of a tool call for grouping and icon selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Read,
    Edit,
    Command,
    Search,
    Web,
    Task,
    Other,
}

/// A concise, UI-neutral description of what a tool call is doing or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSummary {
    pub kind: ToolKind,
    /// Past-tense verb (e.g. `"Read"`, `"Edited"`, `"Ran"`).
    pub verb_past: String,
    /// Present-tense verb while running (e.g. `"Reading"`, `"Editing"`, `"Running"`).
    pub verb_present: String,
    /// Primary subject of the call (file path, command, pattern, URL, query).
    pub target: Option<String>,
    /// Whether `target` should be rendered in a monospace / code style.
    pub code_target: bool,
    /// Lines added by write/edit calls.
    pub added_lines: usize,
    /// Lines removed by edit calls.
    pub removed_lines: usize,
}

impl ToolSummary {
    /// Returns the verb appropriate for whether the tool call is still in flight.
    pub fn verb(&self, running: bool) -> &str {
        if running {
            &self.verb_present
        } else {
            &self.verb_past
        }
    }
}

/// Produce a UI-neutral summary for a tool call given its name and JSON arguments.
pub fn describe_call(name: &str, args: &Value) -> ToolSummary {
    let path = arg_str(args, "path")
        .or_else(|| arg_str(args, "file_path"))
        .map(str::to_string);
    let (added_lines, removed_lines) = edit_line_counts(name, args);

    match name {
        "read" => ToolSummary {
            kind: ToolKind::Read,
            verb_past: "Read".into(),
            verb_present: "Reading".into(),
            target: path,
            code_target: true,
            added_lines: 0,
            removed_lines: 0,
        },
        "write" => ToolSummary {
            kind: ToolKind::Edit,
            verb_past: "Wrote".into(),
            verb_present: "Writing".into(),
            target: path,
            code_target: true,
            added_lines,
            removed_lines: 0,
        },
        "edit" | "multi_edit" => ToolSummary {
            kind: ToolKind::Edit,
            verb_past: "Edited".into(),
            verb_present: "Editing".into(),
            target: path,
            code_target: true,
            added_lines,
            removed_lines,
        },
        "bash" => ToolSummary {
            kind: ToolKind::Command,
            verb_past: "Ran".into(),
            verb_present: "Running".into(),
            target: arg_str(args, "command")
                .map(|cmd| cmd.lines().next().unwrap_or_default().trim().to_string())
                .filter(|s| !s.is_empty()),
            code_target: true,
            added_lines: 0,
            removed_lines: 0,
        },
        "grep" => ToolSummary {
            kind: ToolKind::Search,
            verb_past: "Searched".into(),
            verb_present: "Searching".into(),
            target: arg_str(args, "pattern").map(str::to_string).or(path),
            code_target: true,
            added_lines: 0,
            removed_lines: 0,
        },
        "find" | "glob" => ToolSummary {
            kind: ToolKind::Search,
            verb_past: "Found".into(),
            verb_present: "Finding".into(),
            target: arg_str(args, "pattern").map(str::to_string).or(path),
            code_target: true,
            added_lines: 0,
            removed_lines: 0,
        },
        "ls" => ToolSummary {
            kind: ToolKind::Read,
            verb_past: "Listed".into(),
            verb_present: "Listing".into(),
            target: path.or_else(|| Some(".".into())),
            code_target: true,
            added_lines: 0,
            removed_lines: 0,
        },
        "micro_docs" => ToolSummary {
            kind: ToolKind::Read,
            verb_past: "Read docs".into(),
            verb_present: "Reading docs".into(),
            target: arg_str(args, "topic")
                .or_else(|| arg_str(args, "query"))
                .map(str::to_string),
            code_target: false,
            added_lines: 0,
            removed_lines: 0,
        },
        "web_fetch" => ToolSummary {
            kind: ToolKind::Web,
            verb_past: "Fetched".into(),
            verb_present: "Fetching".into(),
            target: arg_str(args, "url").map(str::to_string),
            code_target: true,
            added_lines: 0,
            removed_lines: 0,
        },
        "tool_search" => ToolSummary {
            kind: ToolKind::Search,
            verb_past: "Searched tools".into(),
            verb_present: "Searching tools".into(),
            target: arg_str(args, "query").map(str::to_string),
            code_target: false,
            added_lines: 0,
            removed_lines: 0,
        },
        "update_plan" | "TodoWrite" | "todowrite" | "todo_write" | "write_todos" => ToolSummary {
            kind: ToolKind::Task,
            verb_past: "Updated plan".into(),
            verb_present: "Updating plan".into(),
            target: arg_str(args, "explanation").map(str::to_string),
            code_target: false,
            added_lines: 0,
            removed_lines: 0,
        },
        other => {
            let label = humanize(other);
            ToolSummary {
                kind: ToolKind::Other,
                verb_past: label.clone(),
                verb_present: label,
                target: first_string(args),
                code_target: false,
                added_lines: 0,
                removed_lines: 0,
            }
        }
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.lines().count().max(1)
    }
}

fn edit_line_counts(name: &str, args: &Value) -> (usize, usize) {
    match name {
        "write" => (arg_str(args, "content").map(line_count).unwrap_or(0), 0),
        "edit" => (
            arg_str(args, "new_string").map(line_count).unwrap_or(0),
            arg_str(args, "old_string").map(line_count).unwrap_or(0),
        ),
        "multi_edit" => args
            .get("edits")
            .and_then(Value::as_array)
            .map(|edits| {
                edits.iter().fold((0, 0), |(added, removed), edit| {
                    (
                        added + arg_str(edit, "new_string").map(line_count).unwrap_or(0),
                        removed + arg_str(edit, "old_string").map(line_count).unwrap_or(0),
                    )
                })
            })
            .unwrap_or((0, 0)),
        _ => (0, 0),
    }
}

fn humanize(name: &str) -> String {
    let spaced = name.replace(['_', '-'], " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn first_string(args: &Value) -> Option<String> {
    let object = args.as_object()?;
    [
        "command",
        "path",
        "file_path",
        "pattern",
        "query",
        "url",
        "description",
        "prompt",
    ]
    .iter()
    .find_map(|key| object.get(*key).and_then(Value::as_str))
    .or_else(|| object.values().find_map(Value::as_str))
    .map(|text| text.lines().next().unwrap_or_default().to_string())
    .filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn describes_builtin_file_and_command_tools() {
        let read = describe_call("read", &json!({ "path": "src/main.rs" }));
        assert_eq!(read.kind, ToolKind::Read);
        assert_eq!(read.verb(false), "Read");
        assert_eq!(read.verb(true), "Reading");
        assert_eq!(read.target.as_deref(), Some("src/main.rs"));

        let edit = describe_call(
            "edit",
            &json!({ "path": "a.rs", "old_string": "a\nb", "new_string": "x\ny\nz" }),
        );
        assert_eq!(edit.kind, ToolKind::Edit);
        assert_eq!(edit.added_lines, 3);
        assert_eq!(edit.removed_lines, 2);

        let bash = describe_call("bash", &json!({ "command": "cargo test\necho done" }));
        assert_eq!(bash.kind, ToolKind::Command);
        assert_eq!(bash.target.as_deref(), Some("cargo test"));
    }

    #[test]
    fn describes_search_web_and_fallback_tools() {
        let glob = describe_call("glob", &json!({ "pattern": "**/*.rs" }));
        assert_eq!(glob.kind, ToolKind::Search);
        assert_eq!(glob.target.as_deref(), Some("**/*.rs"));

        let web = describe_call("web_fetch", &json!({ "url": "https://example.com" }));
        assert_eq!(web.kind, ToolKind::Web);
        assert_eq!(web.target.as_deref(), Some("https://example.com"));

        let search = describe_call("tool_search", &json!({ "query": "github" }));
        assert_eq!(search.kind, ToolKind::Search);
        assert_eq!(search.target.as_deref(), Some("github"));

        let custom = describe_call("custom_tool", &json!({ "query": "hello" }));
        assert_eq!(custom.kind, ToolKind::Other);
        assert_eq!(custom.verb(false), "Custom tool");
        assert_eq!(custom.target.as_deref(), Some("hello"));
    }
}
