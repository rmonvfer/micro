//! Shared human-readable formatting helpers for tokens, durations, paths, and code fences.

use std::path::Path;
use std::time::Duration;

/// Format a token count compactly (e.g. `850`, `12.4k`, `1.2M`).
pub fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// Format a duration concisely (e.g. `250ms`, `1.4s`, `2m 15s`, `1h 05m`).
pub fn format_duration(duration: Duration) -> String {
    let millis = duration.as_millis();
    if millis < 1_000 {
        return format!("{millis}ms");
    }
    let total_secs = duration.as_secs();
    if total_secs < 60 {
        return format!("{:.1}s", duration.as_secs_f64());
    }
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    if mins < 60 {
        return format!("{mins}m {secs:02}s");
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    format!("{hours}h {rem_mins:02}m")
}

/// Replace a leading `home` directory prefix with `~`.
pub fn shorten_home(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home {
        if let Ok(rest) = path.strip_prefix(home) {
            if rest.as_os_str().is_empty() {
                return "~".to_string();
            }
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}

/// Normalize a Markdown fenced code block info string into a canonical language tag.
pub fn normalize_fence_lang(info: &str) -> &str {
    let token = info
        .trim()
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
        .next()
        .unwrap_or("");
    match token.to_ascii_lowercase().as_str() {
        "rs" | "rust" => "rust",
        "ts" | "typescript" => "typescript",
        "tsx" => "tsx",
        "js" | "javascript" | "mjs" | "cjs" => "javascript",
        "jsx" => "jsx",
        "py" | "python" | "python3" => "python",
        "sh" | "bash" | "zsh" | "shell" => "bash",
        "yml" | "yaml" => "yaml",
        "md" | "markdown" => "markdown",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "html" | "htm" => "html",
        "css" => "css",
        "sql" => "sql",
        "go" | "golang" => "go",
        "c" => "c",
        "cpp" | "c++" | "cc" | "cxx" => "cpp",
        "objc" | "objective-c" | "m" => "objc",
        "swift" => "swift",
        "rb" | "ruby" => "ruby",
        "java" => "java",
        "kt" | "kotlin" => "kotlin",
        "diff" | "patch" => "diff",
        "mermaid" => "mermaid",
        _ => token,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_tokens_and_durations() {
        assert_eq!(format_tokens(42), "42");
        assert_eq!(format_tokens(1_500), "1.5k");
        assert_eq!(format_tokens(2_500_000), "2.5M");

        assert_eq!(format_duration(Duration::from_millis(350)), "350ms");
        assert_eq!(format_duration(Duration::from_millis(1_500)), "1.5s");
        assert_eq!(format_duration(Duration::from_secs(125)), "2m 05s");
        assert_eq!(format_duration(Duration::from_secs(3_720)), "1h 02m");
    }

    #[test]
    fn shortens_home_and_normalizes_fence_languages() {
        assert_eq!(
            shorten_home(
                Path::new("/Users/alice/work/app"),
                Some(Path::new("/Users/alice"))
            ),
            "~/work/app"
        );
        assert_eq!(
            shorten_home(Path::new("/Users/alice"), Some(Path::new("/Users/alice"))),
            "~"
        );
        assert_eq!(normalize_fence_lang("rs,no_run"), "rust");
        assert_eq!(normalize_fence_lang("  sh  "), "bash");
        assert_eq!(normalize_fence_lang("TS"), "typescript");
    }
}
