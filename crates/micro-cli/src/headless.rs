//! Non-interactive mode: run one prompt to completion and stream it to stdout.

use anyhow::bail;
use anyhow::Result;
use micro_agent::Agent;
use micro_types::AgentEvent;
use micro_types::Message;
use micro_types::StreamEvent;
use std::io::Write as _;

/// Run one exchange, printing assistant text to stdout and progress to stderr so the answer stays
/// pipeable.
pub async fn run(mut agent: Agent, prompt: Message, quiet: bool, json: bool) -> Result<()> {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        agent.run(prompt, &sender).await;
    });

    let mut failure = None;
    let mut output_error = None;
    while let Some(event) = receiver.recv().await {
        if json && output_error.is_none() {
            output_error = write_json(&event).err();
        }
        match event {
            AgentEvent::AgentSettled => break,
            AgentEvent::MessageDelta { event } if !json => match event {
                StreamEvent::TextDelta { delta, .. } => {
                    print!("{delta}");
                    let _ = std::io::stdout().flush();
                }
                StreamEvent::TextEnd { .. } => println!(),
                _ => {}
            },
            AgentEvent::ToolStart {
                name, arguments, ..
            } if !quiet => {
                eprintln!("  · {name} {}", summarize(&arguments));
            }
            AgentEvent::ToolEnd {
                name,
                output,
                is_error,
                ..
            } if is_error && !quiet => {
                eprintln!("  ! {name}: {}", output.lines().next().unwrap_or_default());
            }
            AgentEvent::Retry {
                attempt,
                max_attempts,
                delay_ms,
                adjustment,
            } if !quiet => match adjustment {
                Some(adjustment) => eprintln!("  … {adjustment}, retry {attempt}/{max_attempts}"),
                None => eprintln!("  … retry {attempt}/{max_attempts} in {delay_ms}ms"),
            },
            AgentEvent::MessageEnd {
                message: Message::Assistant(assistant),
            } => {
                if let Some(error) = assistant.error {
                    failure = Some(error);
                }
            }
            _ => {}
        }
    }

    task.await?;
    if let Some(error) = output_error {
        return Err(error);
    }
    match failure {
        Some(error) => bail!(error),
        None => Ok(()),
    }
}

pub fn write_json(value: &impl serde::Serialize) -> Result<()> {
    let line = serde_json::to_string(value)?;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{line}")?;
    stdout.flush()?;
    Ok(())
}

/// A one-line hint of what a tool was asked to do.
fn summarize(arguments: &serde_json::Value) -> String {
    for key in ["path", "command", "pattern"] {
        if let Some(value) = arguments.get(key).and_then(serde_json::Value::as_str) {
            let first = value.lines().next().unwrap_or_default();
            return match first.chars().count() > 60 {
                true => format!("{}…", first.chars().take(60).collect::<String>()),
                false => first.to_string(),
            };
        }
    }
    String::new()
}
