//! Driving the app from outside during development: with
//! `HARNESS_CONTROL_DIR` set, the app reads commands from `<dir>/cmd`,
//! runs them against the main window, and writes what happened to
//! `<dir>/out`. Screenshots render the window's last frame straight to an
//! image, so they need no screen-recording permission.
//!
//! One command per line:
//!
//! ```text
//! shot composer          # writes <dir>/composer.png
//! key cmd-n              # a keystroke, as gpui parses them
//! type /mod              # text, typed character by character
//! click 640 780          # a left click at window coordinates
//! move 640 780           # the pointer moves there
//! wait 300               # milliseconds
//! busy                   # reports how many agents are working
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{anyhow, bail, Context as _, Result};
use gpui::{
    point, px, AnyWindowHandle, App, AsyncApp, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PlatformInput, Point, Window,
};

use crate::workspace::Workspace;

const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Time for the window to draw what a command changed.
const SETTLE: Duration = Duration::from_millis(150);

/// Start listening for commands when `HARNESS_CONTROL_DIR` is set.
pub fn init(window: AnyWindowHandle, cx: &mut App) {
    let Some(dir) = std::env::var_os("HARNESS_CONTROL_DIR").map(PathBuf::from) else {
        return;
    };
    if let Err(error) = fs::create_dir_all(&dir) {
        log::error!("dev control: cannot create {}: {error}", dir.display());
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| loop {
        cx.background_executor().timer(POLL_INTERVAL).await;
        let commands = dir.join("cmd");
        let Ok(script) = fs::read_to_string(&commands) else {
            continue;
        };
        let _ = fs::remove_file(&commands);
        let mut report = Vec::new();
        for line in script
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let outcome = run(line, window, &dir, cx).await;
            report.push(match outcome {
                Ok(None) => format!("ok {line}"),
                Ok(Some(said)) => format!("ok {line}: {said}"),
                Err(error) => format!("error {line}: {error:#}"),
            });
            cx.background_executor().timer(SETTLE).await;
        }
        report.push("done".to_string());
        if let Err(error) = fs::write(dir.join("out"), report.join("\n")) {
            log::error!("dev control: cannot write the report: {error}");
        }
    })
    .detach();
}

async fn run(
    line: &str,
    window: AnyWindowHandle,
    dir: &Path,
    cx: &mut AsyncApp,
) -> Result<Option<String>> {
    let (command, argument) = line.split_once(' ').unwrap_or((line, ""));
    if command == "windows" {
        let count = window.update(cx, |_, _, cx| cx.windows().len())?;
        return Ok(Some(count.to_string()));
    }
    if command == "busy" {
        let running = window.update(cx, |_, window, cx| {
            window
                .root::<Workspace>()
                .flatten()
                .map(|workspace| workspace.read(cx).running_count(cx))
                .unwrap_or(0)
        })?;
        return Ok(Some(running.to_string()));
    }
    if command == "device" {
        let reply = window.update(cx, |_, window, cx| {
            let workspace = window
                .root::<Workspace>()
                .flatten()
                .context("No workspace is open")?;
            workspace.update(cx, |workspace, cx| {
                workspace.debug_device(argument, window, cx)
            })
        })??;
        return Ok(Some(reply));
    }
    if command == "browser" {
        if let Some(action) = argument.strip_prefix("agent ") {
            let action = serde_json::from_str(action).context("Invalid browser action")?;
            let reply = window.update(cx, |_, window, cx| {
                let workspace = window
                    .root::<Workspace>()
                    .flatten()
                    .context("No workspace is open")?;
                workspace.update(cx, |workspace, cx| {
                    workspace.debug_browser_agent(action, cx)
                })
            })??;
            let response = reply.await.context("The browser operation was closed")?;
            return response.map(Some).map_err(anyhow::Error::msg);
        }
        let reply = window.update(cx, |_, window, cx| {
            let workspace = window
                .root::<Workspace>()
                .flatten()
                .context("No workspace is open")?;
            workspace.update(cx, |workspace, cx| {
                workspace.debug_browser(argument, window, cx)
            })
        })??;
        return Ok(Some(reply));
    }
    perform(command, argument, window, dir, cx)
        .await
        .map(|()| None)
}

async fn perform(
    command: &str,
    argument: &str,
    window: AnyWindowHandle,
    dir: &Path,
    cx: &mut AsyncApp,
) -> Result<()> {
    match command {
        "wait" => {
            let millis: u64 = argument.trim().parse().context("wait takes milliseconds")?;
            cx.background_executor()
                .timer(Duration::from_millis(millis))
                .await;
            Ok(())
        }
        "shot" => {
            let name = match argument.trim() {
                "" => "shot",
                name => name,
            };
            let path = dir.join(format!("{name}.png"));
            // A hidden or covered window gets no frames from the system, so
            // draw one here: the picture shows the current state.
            let image = window.update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                window.render_to_image()
            })??;
            image
                .save(&path)
                .with_context(|| format!("cannot save {}", path.display()))
        }
        "key" => window.update(cx, |_, window, cx| {
            for keystroke in argument.split_whitespace() {
                press(keystroke, window, cx)?;
            }
            Ok(())
        })?,
        "type" => window.update(cx, |_, window, cx| {
            for character in argument.chars() {
                press(&keystroke_for(character), window, cx)?;
            }
            Ok(())
        })?,
        "click" => {
            let position = coordinates(argument)?;
            window.update(cx, |_, window, cx| click(position, window, cx))
        }
        "pointer" => {
            let (phase, rest) = argument
                .split_once(' ')
                .context("pointer needs phase x y")?;
            let position = coordinates(rest)?;
            window.update(cx, |_, window, cx| {
                let modifiers = Modifiers::default();
                let event = match phase {
                    "down" => PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    "move" => PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        modifiers,
                        pressed_button: Some(MouseButton::Left),
                    }),
                    "up" => PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                    }),
                    _ => return Err(anyhow!("pointer phase must be down, move or up")),
                };
                let _ = window.dispatch_event(event, cx);
                Ok(())
            })??;
            Ok(())
        }
        "scroll" => {
            let mut values = argument.split_whitespace();
            let x: f32 = values.next().context("scroll needs x y delta")?.parse()?;
            let y: f32 = values.next().context("scroll needs x y delta")?.parse()?;
            let delta: f32 = values.next().context("scroll needs x y delta")?.parse()?;
            window.update(cx, |_, window, cx| {
                let _ = window.dispatch_event(
                    PlatformInput::Scroll(gpui::ScrollEvent {
                        position: point(px(x), px(y)),
                        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(delta))),
                        modifiers: Modifiers::default(),
                        touch_phase: gpui::TouchPhase::Moved,
                        source: gpui::ScrollSource::Pointer,
                    }),
                    cx,
                );
            })
        }
        "move" => {
            let position = coordinates(argument)?;
            window.update(cx, |_, window, cx| {
                let _ = window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        modifiers: Modifiers::default(),
                        pressed_button: None,
                    }),
                    cx,
                );
            })
        }
        other => Err(anyhow!("unknown command {other}")),
    }
}

fn press(keystroke: &str, window: &mut Window, cx: &mut App) -> Result<()> {
    let parsed = Keystroke::parse_with_os(keystroke, cx.platform_info().os)
        .map_err(|error| anyhow!("{error:?}"))?;
    window.dispatch_keystroke(parsed, cx);
    Ok(())
}

/// The keystroke that types `character`.
fn keystroke_for(character: char) -> String {
    match character {
        ' ' => "space".to_string(),
        upper if upper.is_ascii_uppercase() => format!("shift-{}", upper.to_ascii_lowercase()),
        other => other.to_string(),
    }
}

fn coordinates(argument: &str) -> Result<Point<gpui::Pixels>> {
    let mut parts = argument.split_whitespace().map(str::parse::<f32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(x)), Some(Ok(y))) => Ok(point(px(x), px(y))),
        _ => bail!("expected two numbers"),
    }
}

fn click(position: Point<gpui::Pixels>, window: &mut Window, cx: &mut App) {
    let modifiers = Modifiers::default();
    let _ = window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            modifiers,
            pressed_button: None,
        }),
        cx,
    );
    let _ = window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    let _ = window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        }),
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_become_keystrokes() {
        assert_eq!(keystroke_for('a'), "a");
        assert_eq!(keystroke_for('A'), "shift-a");
        assert_eq!(keystroke_for(' '), "space");
        assert_eq!(keystroke_for('/'), "/");
        assert!(coordinates("10 20.5").is_ok());
        assert!(coordinates("10").is_err());
    }
}
