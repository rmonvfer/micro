//! External editor invocation (`Ctrl+G`) with private temporary buffers.

use crate::app::App;
use crate::screen::Screen;
use anyhow::Result;
use micro_commands::MessageKind;

/// The editor command ctrl+g opens: the `external_editor` setting, then `$VISUAL`, then `$EDITOR`,
/// then `vi`.
pub(crate) fn editor_command(
    configured: Option<&str>,
    variable: impl Fn(&str) -> Option<String>,
) -> String {
    let named = |value: Option<String>| value.filter(|value| !value.trim().is_empty());
    named(configured.map(str::to_string))
        .or_else(|| named(variable("VISUAL")))
        .or_else(|| named(variable("EDITOR")))
        .unwrap_or_else(|| "vi".to_string())
}

/// Split a simple editor command string into `(program, args)` when it contains no shell
/// metacharacters, handling single/double quotes and backslash escapes. Returns `None` if shell
/// evaluation is genuinely needed (e.g. redirects, pipelines, env assignments, globbing).
fn parse_direct_editor_command(editor: &str) -> Option<(String, Vec<String>)> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut single_quoted = false;
    let mut double_quoted = false;
    let mut chars = editor.chars().peekable();

    while let Some(ch) = chars.next() {
        if single_quoted {
            if ch == '\'' {
                single_quoted = false;
            } else {
                current.push(ch);
            }
            continue;
        }
        if double_quoted {
            match ch {
                '"' => double_quoted = false,
                '\\' => {
                    let next = chars.next()?;
                    current.push(next);
                }
                '$' | '`' => return None,
                other => current.push(other),
            }
            continue;
        }
        match ch {
            '\'' => {
                single_quoted = true;
                in_token = true;
            }
            '"' => {
                double_quoted = true;
                in_token = true;
            }
            '\\' => {
                let next = chars.next()?;
                current.push(next);
                in_token = true;
            }
            c if c.is_ascii_whitespace() => {
                if c == '\n' || c == '\r' {
                    return None;
                }
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            '|' | '&' | ';' | '<' | '>' | '(' | ')' | '$' | '`' | '*' | '?' | '[' | ']' | '~'
            | '#' => return None,
            other => {
                current.push(other);
                in_token = true;
            }
        }
    }

    if single_quoted || double_quoted {
        return None;
    }
    if in_token {
        tokens.push(current);
    }
    let mut iter = tokens.into_iter();
    let program = iter.next()?;
    // Environment variable assignment prefix like `FOO=bar vim` requires a shell.
    if program.contains('=') {
        return None;
    }
    Some((program, iter.collect()))
}

/// The process that opens `path` in `editor`. Directly executable commands (including those with
/// arguments such as `code --wait`) are invoked without `sh -c` interpolation; only commands that
/// explicitly use shell syntax fall back to `sh -c`.
pub(crate) fn editor_process(editor: &str, path: &std::path::Path) -> std::process::Command {
    if let Some((program, args)) = parse_direct_editor_command(editor) {
        let mut command = std::process::Command::new(program);
        command.args(args).arg(path);
        return command;
    }
    #[cfg(unix)]
    {
        let mut command = std::process::Command::new("sh");
        command
            .arg("-c")
            .arg(format!("{editor} \"$1\""))
            .arg("micro-editor")
            .arg(path);
        command
    }
    #[cfg(not(unix))]
    {
        let mut command = std::process::Command::new(editor);
        command.arg(path);
        command
    }
}

/// Hand the prompt to the external editor, and take back whatever it was left as.
pub(crate) fn external_editor(screen: &mut Screen, app: &mut App) -> Result<()> {
    let editor = editor_command(app.settings().external_editor.as_deref(), |name| {
        std::env::var(name).ok()
    });

    let directory = secure_temp_directory()?;
    let path = directory.join("prompt.md");
    if std::fs::write(&path, app.editor.text()).is_err() {
        app.notice("Could not write the prompt to a file.", MessageKind::Error);
        let _ = std::fs::remove_dir_all(directory);
        return Ok(());
    }

    screen.leave();
    let status = editor_process(&editor, &path).status();
    screen.reopen()?;

    match status {
        Ok(status) if status.success() => match std::fs::read_to_string(&path) {
            Ok(text) => app.editor.set_text(text.trim_end_matches('\n')),
            Err(_) => app.notice("Could not read the prompt back.", MessageKind::Error),
        },
        Ok(_) => app.notice(
            format!("{editor} exited without saving."),
            MessageKind::Info,
        ),
        Err(error) => app.notice(
            format!("Could not run {editor}: {error}"),
            MessageKind::Error,
        ),
    }
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}

/// Make a private directory for an editor buffer so no other account can replace its path.
pub(crate) fn secure_temp_directory() -> Result<std::path::PathBuf> {
    use rand::RngCore as _;

    for _ in 0..16 {
        let mut nonce = [0_u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut nonce);
        let path = std::env::temp_dir().join(format!("micro-prompt-{}", hex(&nonce)));
        match std::fs::create_dir(&path) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    anyhow::bail!("could not make a private temporary directory")
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(DIGITS[(byte >> 4) as usize] as char);
        encoded.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    encoded
}
