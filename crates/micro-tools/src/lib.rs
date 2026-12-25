//! The tools the model can call, and the trait every tool implements.

mod access;
mod bash;
mod call;
mod deferred;
mod docs;
mod files;
mod fuzzy;
mod guard;
pub mod images;
mod mutations;
mod search;
pub mod summary;

pub use access::AccessApproval;
pub use access::AccessApprover;
pub use access::AccessCapability;
pub use access::AccessRequest;
pub use access::RequestSandboxAccess;
pub use bash::Bash;
pub use call::spill;
pub use call::CallableTool;
pub use call::Loadout;
pub use call::LoadoutChanges;
pub use call::NestedOutcome;
pub use call::ToolCaller;
pub use call::ToolContext;
pub use call::ToolOutput;
pub use deferred::Arrivals;
pub use deferred::Expected;
pub use deferred::Exposed;
pub use deferred::ToolSearch;
pub use docs::MicroDocs;
pub use files::Edit;
pub use files::Ls;
pub use files::MultiEdit;
pub use files::Read;
pub use files::Write;
pub use guard::Guard;
pub use search::Find;
pub use search::Grep;
pub use summary::describe_call;
pub use summary::ToolKind;
pub use summary::ToolSummary;

use async_trait::async_trait;
use micro_types::ContentBlock;
use micro_types::ToolAnnotations;
use micro_types::ToolDefinition;
use micro_types::ToolExecutionMode;
use micro_types::ToolExposure;
use micro_types::ToolNamespace;
use serde_json::Value;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

/// Output longer than this is truncated before it reaches the model.
pub const MAX_OUTPUT_CHARS: usize = 30_000;

/// A capability the model can invoke.
#[async_trait]
pub trait Tool: Send + Sync {
    fn definition(&self) -> ToolDefinition;

    /// How the model reaches this tool: declared to it, or found by searching, or only through
    /// other tools.
    fn exposure(&self) -> ToolExposure {
        ToolExposure::Direct
    }

    /// The group this tool belongs to, such as the MCP server that offers it.
    fn namespace(&self) -> Option<ToolNamespace> {
        None
    }

    /// Hints about what the tool does.
    fn annotations(&self) -> Option<ToolAnnotations> {
        None
    }

    /// The JSON Schema of the data the tool answers with in `ToolOutput::structured`, for tools
    /// whose answer is data rather than text.
    fn output_schema(&self) -> Option<Value> {
        None
    }

    /// Change how the run's tools are presented to the model while this one is declared, for a
    /// tool that orchestrates the others.
    fn prepare_loadout(&self, loadout: &Loadout) -> LoadoutChanges {
        let _ = loadout;
        LoadoutChanges::default()
    }

    /// Whether this tool must run alone among a turn's tool calls, or may run alongside them.
    fn execution_mode(&self) -> Option<ToolExecutionMode> {
        None
    }

    async fn execute(&self, arguments: &Value) -> Result<String, String>;

    /// Run, reporting what is happening as it happens.
    async fn execute_reporting(
        &self,
        arguments: &Value,
        progress: &Progress,
    ) -> Result<String, String> {
        let _ = progress;
        self.execute(arguments).await
    }

    async fn execute_content(
        &self,
        arguments: &Value,
        progress: &Progress,
    ) -> Result<Vec<ContentBlock>, String> {
        self.execute_reporting(arguments, progress)
            .await
            .map(|text| vec![ContentBlock::text(text)])
    }

    /// Answer one call, with everything the run hands a tool while it runs.
    async fn call(&self, arguments: &Value, context: &ToolContext<'_>) -> ToolOutput {
        ToolOutput::from_result(self.execute_content(arguments, &context.progress).await)
    }
}

/// Where a tool says what it is doing while it does it.
#[derive(Clone, Default)]
pub struct Progress {
    sender: Option<tokio::sync::mpsc::UnboundedSender<String>>,
}

impl Progress {
    pub fn new(sender: tokio::sync::mpsc::UnboundedSender<String>) -> Self {
        Progress {
            sender: Some(sender),
        }
    }

    /// Say what has happened so far.
    pub fn report(&self, text: impl Into<String>) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(text.into());
        }
    }
}

/// The default tool set, rooted at `root` and held to `guard`'s policy.
pub fn builtin_tools(root: impl Into<PathBuf>, guard: Guard) -> Vec<Arc<dyn Tool>> {
    let root = root.into();
    vec![
        Arc::new(Read::new(root.clone(), guard.clone())),
        Arc::new(Write::new(root.clone(), guard.clone())),
        Arc::new(Edit::new(root.clone(), guard.clone())),
        Arc::new(MultiEdit::new(root.clone(), guard.clone())),
        Arc::new(Ls::new(root.clone(), guard.clone())),
        Arc::new(Grep::new(root.clone(), guard.clone())),
        Arc::new(Find::new(root.clone(), guard.clone())),
        Arc::new(MicroDocs::new()),
        Arc::new(Bash::new(root, guard)),
    ]
}

/// Resolve a model-supplied path against the workspace root, rejecting anything that escapes it.
pub(crate) fn resolve_path(root: &Path, candidate: &str) -> Result<PathBuf, String> {
    let root = micro_sandbox::resolve_path(root, Path::new("."));
    let resolved = resolve_target(&root, candidate)?;
    if !resolved.starts_with(&root) {
        return Err(format!("path escapes the workspace: {candidate}"));
    }
    Ok(resolved)
}

/// Resolve a path used for a write. Lexical escapes are rejected here; a symlink escape is handed
/// to the guard so its policy decides and records the refusal.
pub(crate) fn resolve_write_path(root: &Path, candidate: &str) -> Result<PathBuf, String> {
    if candidate.trim().is_empty() {
        return Err("path must not be empty".to_string());
    }

    let canonical_root = micro_sandbox::resolve_path(root, Path::new("."));
    let lexical_root = normalize_lexical(root);
    let requested = Path::new(candidate);
    let joined = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        canonical_root.join(requested)
    };
    let normalized = normalize_lexical(&joined)
        .ok_or_else(|| format!("path escapes the workspace: {candidate}"))?;
    let within_root = normalized.starts_with(&canonical_root)
        || lexical_root
            .as_ref()
            .is_some_and(|r| r.is_absolute() && normalized.starts_with(r));
    if !within_root {
        return Err(format!("path escapes the workspace: {candidate}"));
    }
    resolve_target(&canonical_root, candidate)
}

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    Some(normalized)
}

fn resolve_target(root: &Path, candidate: &str) -> Result<PathBuf, String> {
    if candidate.trim().is_empty() {
        return Err("path must not be empty".to_string());
    }
    Ok(micro_sandbox::resolve_path(root, Path::new(candidate)))
}

/// Truncate long output around the middle, keeping the head and tail the model needs.
pub(crate) fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_OUTPUT_CHARS {
        return text.to_string();
    }
    let head: String = text.chars().take(MAX_OUTPUT_CHARS / 2).collect();
    let tail: String = text
        .chars()
        .skip(text.chars().count() - MAX_OUTPUT_CHARS / 2)
        .collect();
    let omitted = text.chars().count() - MAX_OUTPUT_CHARS;
    format!("{head}\n\n… {omitted} characters omitted …\n\n{tail}")
}

pub(crate) fn required_str(arguments: &Value, key: &str) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("missing required argument: {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_resolve_under_the_root() {
        let root = Path::new("/work");
        assert_eq!(
            resolve_path(root, "src/main.rs").unwrap(),
            PathBuf::from("/work/src/main.rs")
        );
    }

    #[test]
    fn traversal_out_of_the_root_is_rejected() {
        let root = Path::new("/work");
        assert!(resolve_path(root, "../etc/passwd").is_err());
        assert!(resolve_path(root, "src/../../etc/passwd").is_err());
        assert!(resolve_path(root, "/etc/passwd").is_err());
    }

    #[test]
    fn traversal_that_stays_inside_the_root_is_allowed() {
        let root = Path::new("/work");
        assert_eq!(
            resolve_path(root, "src/../README.md").unwrap(),
            PathBuf::from("/work/README.md")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_out_of_the_root_is_rejected() {
        let base = std::env::temp_dir().join("micro-tools-resolve-symlink");
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("workspace");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();

        let error = resolve_path(&root, "escape/secret.txt").unwrap_err();
        assert!(error.contains("escapes the workspace"), "{error}");
    }

    #[test]
    fn resolve_write_path_handles_relative_dot_root() {
        let resolved = resolve_write_path(Path::new("."), "src/lib.rs").unwrap();
        let expected = micro_sandbox::resolve_path(Path::new("."), Path::new("src/lib.rs"));
        assert_eq!(resolved, expected);
        assert!(resolve_write_path(Path::new("."), "../outside.txt").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_write_path_handles_symlinked_root_and_canonical_candidate() {
        let base = std::env::temp_dir().join("micro-tools-resolve-write-symlink-root");
        let _ = std::fs::remove_dir_all(&base);
        let real = base.join("real");
        let alias = base.join("alias");
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &alias).unwrap();

        let canonical_real = real.canonicalize().unwrap();
        let candidate = canonical_real.join("file.txt");
        let resolved = resolve_write_path(&alias, candidate.to_str().unwrap()).unwrap();
        assert_eq!(resolved, candidate);
    }

    #[test]
    fn short_output_is_returned_verbatim() {
        assert_eq!(truncate("hello"), "hello");
    }

    #[test]
    fn long_output_keeps_head_and_tail() {
        let text = "a".repeat(MAX_OUTPUT_CHARS + 100);
        let truncated = truncate(&text);
        assert!(truncated.contains("characters omitted"));
        assert!(truncated.len() < text.len());
    }
}
