//! Event loop, agent turn execution, command dispatch, and host/remote plumbing.

use crate::app;
use crate::app::App;
use crate::app::Outcome;
use crate::background;
use crate::commands::Applied;
use crate::commands::Commands;
use crate::commands::Listings;
use crate::event;
use crate::external_editor::external_editor;
use crate::screen::leave;
use crate::screen::Screen;
use crate::theme;
use crate::Theme;
use crate::TuiMode;
use crate::TuiOptions;
use anyhow::Result;
use crossterm::event::Event;
use crossterm::event::EventStream;
use futures::StreamExt;
use micro_agent::Agent;
use micro_commands::CommandOutcome;
use micro_commands::MessageKind;
use micro_types::AgentEvent;
use micro_types::Message;
use serde_json::Value;
use std::future::Future;
use std::path::Path;
use std::time::Duration;
use std::time::Instant;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::MissedTickBehavior;

/// Shortest gap between repaints.
const FRAME: Duration = Duration::from_millis(33);
/// How often the spinner advances and a running turn is repainted.
const TICK: Duration = Duration::from_millis(80);

/// How long a replaced input stream is given to stop reading before the terminal is asked about
/// its colors.
const INPUT_SETTLE: Duration = Duration::from_millis(20);

/// Ensures remote observers see an interrupted turn as settled even if rendering returns an error.
struct RemoteTurnGuard(Option<tokio::sync::mpsc::UnboundedSender<crate::remote::ToPhone>>);

impl Drop for RemoteTurnGuard {
    fn drop(&mut self) {
        if let Some(outgoing) = self.0.as_ref() {
            let _ = outgoing.send(crate::remote::ToPhone::Running(false));
        }
    }
}

/// Run the interface, and hand back the conversation as it was left on screen.
pub(crate) async fn drive(
    screen: &mut Screen,
    agent: &mut Agent,
    history: &[Message],
    mut options: TuiOptions,
    said: &mut Vec<String>,
) -> Result<()> {
    let mut questions = options.questions.take();
    let mut commands = options.commands.take();
    let terminal_input = options.terminal_input.take();
    let host_asker = options.host_asker.take();
    let mut remote = options.remote.take();
    let mut app = App::new(history, options);
    app.set_thinking_levels(agent.model().thinking_levels());
    app.set_thinking(agent.model().thinking);
    let mut interface = Interface {
        screen,
        agent,
        app: &mut app,
        questions: &mut questions,
        commands: &mut commands,
        terminal_input: &terminal_input,
        host_asker: &host_asker,
        remote: &mut remote,
    };
    let outcome = run_loop(&mut interface).await;
    *said = app.plain_lines();
    outcome
}

/// The shared state needed to drive the interactive interface.
struct Interface<'a> {
    screen: &'a mut Screen,
    agent: &'a mut Agent,
    app: &'a mut App,
    questions: &'a mut Option<crate::ui::UiRequests>,
    commands: &'a mut Option<Box<dyn Commands + 'static>>,
    terminal_input: &'a Option<crate::ui::TerminalInputAsker>,
    host_asker: &'a Option<crate::ui::HostAsker>,
    remote: &'a mut Option<crate::remote::Remote>,
}

/// Work that can complete while the interface is waiting for an event.
#[derive(Default)]
struct PendingWork {
    refreshing: Option<tokio::sync::oneshot::Receiver<Listings>>,
    suggesting: Option<(String, tokio::sync::oneshot::Receiver<Value>)>,
    completing: Option<tokio::sync::oneshot::Receiver<Value>>,
}

async fn run_loop(interface: &mut Interface<'_>) -> Result<()> {
    let mut input = EventStream::new();
    let mut pending = PendingWork::default();

    loop {
        interface.screen.render(interface.app)?;
        if interface.app.should_quit {
            return Ok(());
        }

        let retired = interface.app.take_retired_tools();
        if !retired.is_empty() {
            interface.agent.remove_tools(&retired);
        }

        if let Some((provider, key)) = interface.app.take_key_prompt() {
            if let Some(commands) = interface.commands.as_mut() {
                interface.app.busy("signing in");
                let stored = commands.store_api_key(provider, key);
                let applied =
                    await_host(interface.screen, interface.app, &mut input, stored).await?;
                interface.app.idle();
                if let Some(applied) = applied {
                    apply_applied(interface.app, interface.agent, applied);
                }
            }
            continue;
        }

        if let Some(question) = interface
            .questions
            .as_mut()
            .and_then(|questions| questions.try_recv())
        {
            interface.app.ask_question(question);
            continue;
        }

        match interface.app.take_submission() {
            Some(line) => submit(interface, &mut input, line).await?,
            None => match next_event(interface, &mut input, &mut pending).await {
                Next::Redrawn => continue,
                Next::Remote(action) => {
                    let _ = handle_remote(interface.app, action);
                }
                Next::Event(Event::FocusGained) => {
                    let setting = interface.app.settings().theme.clone();
                    if background::needs_terminal(Some(&setting)) {
                        // The terminal may have switched between light and dark while it was
                        // away. Its input is read here and nowhere else until the stream is
                        // replaced, so the replies cannot reach the editor.
                        drop(std::mem::replace(&mut input, EventStream::new()));
                        std::thread::sleep(INPUT_SETTLE);
                        interface
                            .app
                            .refresh_theme(background::refresh_theme(Some(&setting)));
                    }
                }
                Next::Event(event) => {
                    if offer_component_input(interface.host_asker, interface.app, &event).await {
                        continue;
                    }
                    if offer_terminal_input(interface.terminal_input, interface.app, &event).await {
                        continue;
                    }
                    if offer_editor_component_input(interface.host_asker, interface.app, &event)
                        .await
                    {
                        continue;
                    }
                    if offer_shortcut(interface.commands, &event).await {
                        continue;
                    }
                    match handle(interface.app, event) {
                        Outcome::Quit => return Ok(()),
                        Outcome::ExternalEditor => {
                            external_editor(interface.screen, interface.app)?
                        }
                        Outcome::ThinkingChanged(level) => {
                            interface.agent.set_thinking(level);
                            if let Some(commands) = interface.commands.as_mut() {
                                commands.thinking_changed(level, false).await;
                            }
                        }

                        Outcome::CycleModel(forward) => {
                            interface.app.queue_line(match forward {
                                true => "/model next",
                                false => "/model previous",
                            });
                        }
                        Outcome::Suspend => suspend(interface.screen, interface.app)?,
                        _ => {}
                    }
                }

                Next::Ended => return Ok(()),
            },
        }
    }
}

/// Shell integration: the markers a terminal uses to tell a prompt from its output.
mod osc133 {
    /// A prompt begins here.
    pub const PROMPT: &str = "\x1b]133;A\x07";
    /// The prompt ends and what was typed begins.
    pub const INPUT: &str = "\x1b]133;B\x07";
    /// The command was accepted; its output follows.
    pub const OUTPUT: &str = "\x1b]133;C\x07";
}

/// Progress, as a terminal that shows it in the tab or the dock expects to be told.
mod osc94 {
    pub const BUSY: &str = "\x1b]9;4;3;0\x07";
    pub const DONE: &str = "\x1b]9;4;0;0\x07";
}

/// Say whether something is running, for a terminal that draws progress of its own.
fn report_progress(enabled: bool, running: bool) {
    if !enabled {
        return;
    }
    use std::io::Write as _;
    let mut out = std::io::stdout();
    let _ = out.write_all(
        match running {
            true => osc94::BUSY,
            false => osc94::DONE,
        }
        .as_bytes(),
    );
    let _ = out.flush();
}

/// Set the terminal's window/tab title.
pub(crate) fn set_terminal_title(title: &str) {
    use std::io::Write as _;
    let title: String = title
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]0;{title}\x07");
    let _ = out.flush();
}

pub(crate) fn workspace_title(workspace: &Path) -> String {
    let name = workspace
        .file_name()
        .map(|name| name.to_string_lossy())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "workspace".into());
    format!("micro — {name}")
}

/// Tell the terminal a prompt was submitted and its answer is about to arrive.
fn mark_prompt_submitted() {
    use std::io::Write as _;
    let mut out = std::io::stdout();
    let _ = write!(out, "{}{}{}", osc133::PROMPT, osc133::INPUT, osc133::OUTPUT);
    let _ = out.flush();
}

/// Drop to the shell, and pick the interface back up when the user returns.
#[cfg(unix)]
fn suspend(screen: &mut Screen, app: &mut App) -> Result<()> {
    leave();
    // SAFETY: raising SIGTSTP on our own process is what ctrl+z does in any shell job.
    unsafe {
        libc::raise(libc::SIGTSTP);
    }
    screen.reopen()?;
    let _ = app;
    Ok(())
}

/// Suspending is a job-control idea, and Windows has no equivalent to raise.
#[cfg(not(unix))]
fn suspend(_screen: &mut Screen, app: &mut App) -> Result<()> {
    app.notice(
        "Suspending is not supported on this platform.",
        MessageKind::Info,
    );
    Ok(())
}

/// The next thing the loop has to answer: a key, or a refresh coming back.
pub(crate) enum Next {
    /// Something the user did.
    Event(Event),
    /// Something finished behind the interface.
    Redrawn,
    /// An action sent from a paired phone.
    Remote(crate::remote::FromPhone),
    /// The input ended, so the session is over.
    Ended,
}

async fn next_event(
    interface: &mut Interface<'_>,
    input: &mut EventStream,
    pending: &mut PendingWork,
) -> Next {
    if pending.refreshing.is_none()
        && interface
            .app
            .picker_mut()
            .is_some_and(|open| open.refreshes())
    {
        if let Some(commands) = interface.commands.as_deref_mut() {
            pending.refreshing = commands.begin_model_refresh();
        }
    }

    if pending.suggesting.is_none() {
        if let (Some(request), Some(asker)) = (
            interface.app.take_pending_suggestion_request(),
            interface.host_asker,
        ) {
            pending.suggesting = Some(ask_for_suggestions(asker.clone(), request));
        }
    }

    if pending.completing.is_none() {
        if let (Some(request), Some(asker)) = (
            interface.app.take_pending_completion_request(),
            interface.host_asker,
        ) {
            pending.completing = Some(ask_to_apply_completion(asker.clone(), request));
        }
    }

    tokio::select! {
        biased;
        event = input.next() => arrived(event),
        listings = async { pending.refreshing.as_mut().unwrap().await }, if pending.refreshing.is_some() => {
            pending.refreshing = None;
            let listings = listings.unwrap_or_default();
            let errors = listings.errors.clone();
            let rebuilt = match interface.commands.as_deref_mut() {
                Some(commands) => commands.apply_model_refresh(listings).await,
                None => None,
            };
            if let Some(open) = interface.app.picker_mut() {

                if let Some(rebuilt) = rebuilt {
                    open.replace_items(rebuilt);
                }
                match errors.len() {
                    0 => open.set_status("Model catalogs refreshed.", true),
                    1 => open.set_status(
                        format!("Could not refresh: {}; showing what is known.", errors[0]),
                        false,
                    ),
                    count => open.set_status(
                        format!("Could not refresh {count} model catalogs; showing what is known."),
                        false,
                    ),
                }
            }
            Next::Redrawn
        }
        answer = async {
            let (_, receiver) = pending.suggesting.as_mut().unwrap();
            receiver.await
        }, if pending.suggesting.is_some() => {

            let (prefix, _) = pending.suggesting.take().expect("guarded by is_some");
            if let Ok(answer) = answer {
                let items = answer
                    .get("items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                interface.app.apply_extension_suggestions(&prefix, items);
            }
            Next::Redrawn
        }
        answer = async { pending.completing.as_mut().unwrap().await }, if pending.completing.is_some() => {
            pending.completing = None;
            if let Ok(answer) = answer {
                apply_extension_completion_answer(interface.app, &answer);
            }
            Next::Redrawn
        }
        action = async { interface.remote.as_mut().unwrap().incoming.recv().await }, if interface.remote.is_some() => {
            match action {
                Some(action) => Next::Remote(action),
                None => {
                    *interface.remote = None;
                    Next::Redrawn
                }
            }
        }
    }
}

/// Start the `getSuggestions` question `sync_menu` raised, off the render path.
fn ask_for_suggestions(
    asker: crate::ui::HostAsker,
    request: crate::app::SuggestionRequest,
) -> (String, tokio::sync::oneshot::Receiver<Value>) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let prefix = request.prefix.clone();
    tokio::spawn(async move {
        let answer = asker
            .ask(
                "get_suggestions",
                serde_json::json!({
                    "lines": request.lines,
                    "cursorLine": request.cursor_line,
                    "cursorCol": request.cursor_col,
                }),
            )
            .await;
        let _ = sender.send(answer);
    });
    (prefix, receiver)
}

/// Start the `applyCompletion` question committing an extension's menu item raised, off the render
/// path.
fn ask_to_apply_completion(
    asker: crate::ui::HostAsker,
    request: crate::app::CompletionRequest,
) -> tokio::sync::oneshot::Receiver<Value> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let answer = asker
            .ask(
                "apply_completion",
                serde_json::json!({
                    "lines": request.lines,
                    "cursorLine": request.cursor_line,
                    "cursorCol": request.cursor_col,
                    "item": request.item,
                    "prefix": request.prefix,
                }),
            )
            .await;
        let _ = sender.send(answer);
    });
    receiver
}

/// Carry out what `applyCompletion` answered, when it is shaped the way one should be.
fn apply_extension_completion_answer(app: &mut App, answer: &Value) {
    let (Some(lines), Some(cursor_line), Some(cursor_col)) = (
        answer.get("lines").and_then(Value::as_array),
        answer.get("cursorLine").and_then(Value::as_u64),
        answer.get("cursorCol").and_then(Value::as_u64),
    ) else {
        return;
    };
    let lines = lines
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    app.apply_extension_completion(lines, cursor_line as usize, cursor_col as usize);
}

/// What the event stream handed back, as the loop reads it.
pub(crate) fn arrived(event: Option<std::result::Result<Event, std::io::Error>>) -> Next {
    match event {
        Some(Ok(event)) => Next::Event(event),
        Some(Err(_)) | None => Next::Ended,
    }
}

/// Send one submitted line where it belongs: to the shell, to a command, or to the model.
struct Turn<'a> {
    screen: &'a mut Screen,
    app: &'a mut App,
    agent: &'a mut Agent,
    input: &'a mut EventStream,
    questions: &'a mut Option<crate::ui::UiRequests>,
    commands: &'a mut Option<Box<dyn Commands + 'static>>,
    terminal_input: &'a Option<crate::ui::TerminalInputAsker>,
    host_asker: &'a Option<crate::ui::HostAsker>,
    remote: &'a mut Option<crate::remote::Remote>,
}

async fn submit(
    interface: &mut Interface<'_>,
    input: &mut EventStream,
    line: String,
) -> Result<()> {
    let mut turn = Turn {
        screen: interface.screen,
        app: interface.app,
        agent: interface.agent,
        input,
        questions: interface.questions,
        commands: interface.commands,
        terminal_input: interface.terminal_input,
        host_asker: interface.host_asker,
        remote: interface.remote,
    };

    let line = match turn.commands.as_mut() {
        Some(commands) => match commands.submitted(line).await {
            Some(line) => line,
            None => return Ok(()),
        },
        None => line,
    };

    if let Some(rest) = line.strip_prefix('!') {
        let (command, shared) = match rest.strip_prefix('!') {
            Some(private) => (private, false),
            None => (rest, true),
        };
        return run_bash(
            turn.screen,
            turn.app,
            turn.agent,
            turn.commands.as_deref_mut(),
            command.trim(),
            shared,
        )
        .await;
    }

    if turn.commands.is_none() {
        mark_prompt_submitted();
        let prompt = turn.app.begin_turn(&line);
        return run_turn(&mut turn, prompt).await;
    }

    let outcome = {
        let state = turn.app.conversation_state();
        turn.app.busy("running");
        let dispatched = turn
            .commands
            .as_mut()
            .expect("checked above")
            .dispatch(&line, state);
        let outcome = await_command(turn.screen, turn.app, turn.input, dispatched).await?;
        turn.app.idle();
        outcome
    };

    match outcome {
        None => Ok(()),
        Some(None) => {
            mark_prompt_submitted();
            let prompt = turn.app.begin_turn(&line);
            run_turn(&mut turn, prompt).await
        }

        Some(Some(CommandOutcome::Send { prompt })) => {
            mark_prompt_submitted();
            let prompt = turn.app.begin_turn(&prompt);
            run_turn(&mut turn, prompt).await
        }
        Some(Some(outcome)) => {
            apply_outcome(
                turn.screen,
                turn.app,
                turn.agent,
                turn.input,
                turn.commands.as_deref_mut().expect("checked above"),
                outcome,
            )
            .await
        }
    }
}

/// Run a shell command on the user's behalf and put what it printed into the conversation.
async fn run_bash(
    screen: &mut Screen,
    app: &mut App,
    agent: &mut Agent,
    commands: Option<&mut (dyn Commands + 'static)>,
    command: &str,
    shared: bool,
) -> Result<()> {
    if command.is_empty() {
        return Ok(());
    }

    app.push_bash(command, shared);
    app.busy("running");
    screen.render(app)?;

    let overridden = match commands {
        Some(commands) => {
            commands
                .before_bash(command, !shared, &app.workspace.display().to_string())
                .await
        }
        None => None,
    };

    let (output, failed) = match overridden {
        Some(run) => (run.output, run.failed),
        None => {
            let mut sandbox = micro_sandbox::Sandbox::new(
                micro_sandbox::SandboxPolicy::default(),
                &app.workspace,
            );
            if let Some(config_dir) = micro_dirs::config_dir() {
                sandbox = sandbox.with_micro_home(config_dir);
            }
            if let Some(data_dir) = micro_dirs::data_dir() {
                sandbox = sandbox.with_micro_home(data_dir);
            }
            let wrapped = sandbox.wrap("sh", ["-c", command], &app.workspace);
            let mut cmd = tokio::process::Command::new(&wrapped.program);
            cmd.args(&wrapped.args)
                .current_dir(&wrapped.cwd)
                .stdin(std::process::Stdio::null());
            for (name, value) in &wrapped.env {
                cmd.env(name, value);
            }
            let finished = cmd.output().await;

            match finished {
                Ok(result) => {
                    let mut text = String::from_utf8_lossy(&result.stdout).into_owned();
                    let errors = String::from_utf8_lossy(&result.stderr);
                    if !errors.is_empty() {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str(&errors);
                    }
                    (text.trim_end().to_string(), !result.status.success())
                }
                Err(error) => (format!("cannot run the command: {error}"), true),
            }
        }
    };
    app.idle();

    let shown = match output.is_empty() {
        true => "(no output)".to_string(),
        false => output.clone(),
    };
    app.notice(
        shown,
        match failed {
            true => MessageKind::Error,
            false => MessageKind::Info,
        },
    );

    if shared {
        agent.record(Message::user(format!(
            "<bash command=\"{command}\">\n{output}\n</bash>"
        )));
    }
    Ok(())
}

/// Carry out one command outcome, drawing whatever the interface owns and handing the rest to the
/// host.
async fn apply_outcome(
    screen: &mut Screen,
    app: &mut App,
    agent: &mut Agent,
    input: &mut EventStream,
    commands: &mut (dyn Commands + 'static),
    outcome: CommandOutcome,
) -> Result<()> {
    match outcome {
        CommandOutcome::Message { kind, text } => app.notice(text, kind),
        CommandOutcome::Inspect { title, text, items } => app.open_inspection(title, text, items),
        CommandOutcome::Quit => app.should_quit = true,
        CommandOutcome::ChooseForkPoint { points } => app.open_fork_selector(points),
        CommandOutcome::ChooseSession(choices) => app.open_session_selector(choices),
        CommandOutcome::Choose(picker) => {
            let asks = picker.refreshes;
            app.open_picker(picker);
            if asks {
                if let Some(open) = app.picker_mut() {
                    open.set_status("Refreshing model catalogs…", false);
                }
            }
        }
        CommandOutcome::PromptForApiKey {
            provider,
            env_names,
        } => app.open_key_prompt(provider, env_names),

        CommandOutcome::DeviceLogin { pending } => {
            app.notice(
                format!(
                    "Open {} and enter the code: {}",
                    pending.verification_uri(),
                    pending.user_code()
                ),
                MessageKind::Info,
            );
            app.busy("waiting for authorization");
            screen.render(app)?;

            let work = commands.finish_device_login(pending);
            let applied = await_host(screen, app, input, work).await?;
            app.idle();
            match applied {
                Some(applied) => apply_applied(app, agent, applied),
                None => app.notice("Sign-in cancelled", MessageKind::Error),
            }
        }

        CommandOutcome::BrowserLogin { pending } => {
            if let Some(note) = pending.note() {
                app.notice(note.to_string(), MessageKind::Info);
            }
            let opened = micro_auth::oauth::open_browser(pending.url());
            app.notice(
                format!(
                    "{} {}\n{}",
                    match opened {
                        true => "Opened your browser at",
                        false => "Open this page to sign in:",
                    },
                    pending.url(),
                    pending.instructions()
                ),
                MessageKind::Info,
            );
            app.open_input(
                pending.prompt().to_string(),
                Some(pending.placeholder().to_string()),
            );
            app.busy("waiting for sign-in");
            screen.render(app)?;

            let (pasted, receiver) = tokio::sync::oneshot::channel();
            let work = commands.finish_browser_login(pending, receiver);
            let applied = await_browser_login(screen, app, input, work, pasted).await?;
            app.dismiss_key_prompt();
            app.idle();
            match applied {
                Some(applied) => apply_applied(app, agent, applied),
                None => app.notice("Sign-in cancelled", MessageKind::Error),
            }
        }

        CommandOutcome::SetThinking { level, save } => {
            agent.set_thinking(level);
            let level = agent.model().thinking;
            app.set_thinking(level);
            commands.thinking_changed(level, save).await;
            if save {
                app.notice(
                    format!(
                        "Thinking level {} saved as the default",
                        app::thinking_name(level)
                    ),
                    MessageKind::Info,
                );
            }
        }

        CommandOutcome::CopyLastAnswer => app.copy_last_answer(),
        CommandOutcome::Export { path }
            if path.as_deref().is_none_or(|path| path.ends_with(".md")) =>
        {
            app.export(path.as_deref());
        }

        CommandOutcome::Compact { .. } if !commands.compacting().await => {
            app.notice("An extension stopped the compaction", MessageKind::Error);
        }
        CommandOutcome::Compact { instructions } => {
            app.begin_compaction();
            let compacted = await_work(
                screen,
                app,
                input,
                agent.compact_now_with_instructions(instructions.as_deref()),
            )
            .await?;
            app.finish_compaction();
            match compacted {
                Some(Ok(summary)) => {
                    commands.compacted(&summary_text(&summary)).await;
                    app.apply_result(Applied::Conversation {
                        draft: None,
                        model: None,
                        messages: agent.messages().to_vec(),
                        note: None,
                    });
                }
                Some(Err(refusal)) => app.notice(refusal.to_string(), MessageKind::Error),
                None => app.notice("Compaction cancelled", MessageKind::Error),
            }
        }

        CommandOutcome::SetTheme { theme } => {
            let setting = match &theme {
                micro_commands::ThemeChoice::Dark => "dark",
                micro_commands::ThemeChoice::Light => "light",
                micro_commands::ThemeChoice::Auto => "light/dark",
                micro_commands::ThemeChoice::System => theme::SYSTEM,
                micro_commands::ThemeChoice::Named(name) => {
                    if Theme::named(name).is_none() && Theme::from_user_file(name).is_err() {
                        app.notice(format!("Unknown theme \"{name}\""), MessageKind::Error);
                        return Ok(());
                    }
                    name
                }
            };
            app.set_theme_setting(setting);
            app.set_theme(background::detect_theme(Some(setting)));
        }

        CommandOutcome::SetTuiMode { mode } => {
            let mode = match mode {
                micro_config::TuiMode::Regular => TuiMode::Inline,
                micro_config::TuiMode::Fullscreen => TuiMode::Fullscreen,
            };
            screen.set_mode(mode)?;
            app.set_tui_mode(mode);
            app.notice(
                match mode {
                    TuiMode::Inline => "tui_mode is now regular.",
                    TuiMode::Fullscreen => "tui_mode is now fullscreen.",
                },
                MessageKind::Info,
            );
        }

        outcome => {
            let reloading = matches!(outcome, CommandOutcome::Reload);
            app.busy(label_for(&outcome));
            let work = commands.apply(outcome);
            let applied = await_host(screen, app, input, work).await?;
            app.idle();
            if let Some(applied) = applied {
                let switched = matches!(applied, Applied::Conversation { .. });
                apply_applied(app, agent, applied);
                if reloading {
                    if let Some(menu) = commands.command_menu() {
                        app.replace_extension_commands(menu);
                    }
                }
                if switched {
                    let observed = commands.session_observability().await;
                    app.set_session_observability(observed);
                }
            }
        }
    }
    Ok(())
}

/// Take in what the host did.
fn apply_applied(app: &mut App, agent: &mut Agent, applied: Applied) {
    match applied {
        Applied::Conversation {
            messages,
            note,
            draft,
            model,
        } => {
            if let Some(swap) = model {
                take_model(app, agent, swap);
            }
            app.forget_scrolled_out();
            agent.set_messages(messages.clone());
            app.apply_result(Applied::Conversation {
                messages,
                note,
                draft,
                model: None,
            });
        }

        Applied::SystemPrompt { note, .. } => {
            app.forget_workspace_files();
            if let Some(note) = note {
                app.notice(note, MessageKind::Info);
            }
        }
        Applied::Model { swap, note } => {
            take_model(app, agent, swap);
            if let Some(note) = note {
                app.notice(note, MessageKind::Info);
            }
        }
        other => app.apply_result(other),
    }
}

/// Run this model from now on, and show it.
fn take_model(app: &mut App, agent: &mut Agent, swap: Box<micro_agent::ModelSwap>) {
    app.set_model_label(swap.model.id.clone());
    app.context_window = swap.context_window as u32;
    app.set_price(swap.cost.clone());
    app.set_thinking_levels(swap.model.thinking_levels());
    app.set_thinking(swap.model.thinking);
    agent.set_model(*swap);
}

/// What a summary says, for whoever is told the conversation was compacted.
fn summary_text(message: &Message) -> String {
    match message {
        Message::Assistant(assistant) => assistant.text(),
        Message::User { content, .. } => content
            .iter()
            .map(micro_types::ContentBlock::as_text)
            .collect::<Vec<_>>()
            .join(""),
        Message::ToolResult { .. } => String::new(),
    }
}

/// What the activity line says while the host is carrying an outcome out.
fn label_for(outcome: &CommandOutcome) -> &'static str {
    match outcome {
        CommandOutcome::Resume { .. } | CommandOutcome::Fork { .. } => "loading",
        CommandOutcome::DeviceLogin { .. } | CommandOutcome::BrowserLogin { .. } => {
            "waiting for sign-in"
        }
        _ => "working",
    }
}

/// Await the host while the interface keeps painting and ctrl+c stays live.
async fn await_host<F>(
    screen: &mut Screen,
    app: &mut App,
    input: &mut EventStream,
    work: F,
) -> Result<Option<Applied>>
where
    F: Future<Output = Applied>,
{
    await_work(screen, app, input, work).await
}

/// Await a browser sign-in while the prompt for a pasted code stays live: what the user submits is
/// handed to the sign-in, and dismissing the prompt leaves the browser to finish it.
async fn await_browser_login<F>(
    screen: &mut Screen,
    app: &mut App,
    input: &mut EventStream,
    work: F,
    pasted: tokio::sync::oneshot::Sender<String>,
) -> Result<Option<Applied>>
where
    F: Future<Output = Applied>,
{
    let mut work = Box::pin(work);
    let mut pasted = Some(pasted);
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut painted = Instant::now() - FRAME;

    loop {
        if painted.elapsed() >= FRAME {
            screen.render(app)?;
            painted = Instant::now();
        }

        tokio::select! {
            biased;
            event = input.next() => match event {
                Some(Ok(event)) => match handle(app, event) {
                    Outcome::Quit => {
                        app.should_quit = true;
                        return Ok(None);
                    }
                    Outcome::Interrupt => return Ok(None),
                    _ => {
                        if let Some((_, text)) = app.take_key_prompt() {
                            if let Some(sender) = pasted.take() {
                                let _ = sender.send(text);
                            }
                        } else if app.key_prompt().is_none() {
                            pasted = None;
                        }
                    }
                },
                Some(Err(_)) | None => {
                    app.should_quit = true;
                    return Ok(None);
                }
            },
            done = &mut work => return Ok(Some(done)),
            _ = ticker.tick() => {
                app.tick = app.tick.wrapping_add(1);
                app.poll_branch();
            }
        }
    }
}

async fn await_command<F>(
    screen: &mut Screen,
    app: &mut App,
    input: &mut EventStream,
    work: F,
) -> Result<Option<Option<CommandOutcome>>>
where
    F: Future<Output = Option<CommandOutcome>>,
{
    await_work(screen, app, input, work).await
}

async fn await_work<T, F>(
    screen: &mut Screen,
    app: &mut App,
    input: &mut EventStream,
    work: F,
) -> Result<Option<T>>
where
    F: Future<Output = T>,
{
    let mut work = Box::pin(work);
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut painted = Instant::now() - FRAME;

    loop {
        if painted.elapsed() >= FRAME {
            screen.render(app)?;
            painted = Instant::now();
        }

        tokio::select! {
            biased;
            event = input.next() => match event {
                Some(Ok(event)) => match handle(app, event) {

                    Outcome::ExternalEditor => {}

                    Outcome::ThinkingChanged(_) => {}

                    Outcome::CycleModel(_) | Outcome::Suspend => {}
                    Outcome::Quit => {
                        app.should_quit = true;
                        return Ok(None);
                    }
                    Outcome::Interrupt => return Ok(None),
                    Outcome::Handled => {}
                },
                Some(Err(_)) | None => {
                    app.should_quit = true;
                    return Ok(None);
                }
            },
            done = &mut work => return Ok(Some(done)),
            _ = ticker.tick() => {
                app.tick = app.tick.wrapping_add(1);
                app.poll_branch();
            }
        }
    }
}

/// Drive one exchange, keeping the interface live while the agent works.
async fn run_turn(turn: &mut Turn<'_>, prompt: Message) -> Result<()> {
    if let Some(remote) = turn.remote.as_ref() {
        remote.report_running(true);
    }
    let _remote_turn = RemoteTurnGuard(turn.remote.as_ref().map(|remote| remote.outgoing.clone()));
    let (sender, mut receiver) = unbounded_channel::<AgentEvent>();
    let progress = turn.app.settings().terminal_progress;
    report_progress(progress, true);
    let mut agent_turn = Box::pin(turn.agent.run(prompt, &sender));
    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);

    let mut painted = Instant::now() - FRAME;
    let mut aborted = false;

    let mut suggesting: Option<(String, tokio::sync::oneshot::Receiver<Value>)> = None;
    let mut completing: Option<tokio::sync::oneshot::Receiver<Value>> = None;

    loop {
        if painted.elapsed() >= FRAME {
            turn.screen.render(turn.app)?;
            painted = Instant::now();
        }
        if suggesting.is_none() {
            if let (Some(request), Some(asker)) =
                (turn.app.take_pending_suggestion_request(), turn.host_asker)
            {
                suggesting = Some(ask_for_suggestions(asker.clone(), request));
            }
        }
        if completing.is_none() {
            if let (Some(request), Some(asker)) =
                (turn.app.take_pending_completion_request(), turn.host_asker)
            {
                completing = Some(ask_to_apply_completion(asker.clone(), request));
            }
        }

        tokio::select! {
            biased;
            event = turn.input.next() => match event {
                Some(Ok(event)) if offer_component_input(turn.host_asker, turn.app, &event).await => {}
                Some(Ok(event)) if offer_terminal_input(turn.terminal_input, turn.app, &event).await => {}
                Some(Ok(event)) if offer_editor_component_input(turn.host_asker, turn.app, &event).await => {}
                Some(Ok(event)) => match handle(turn.app, event) {
                    Outcome::ExternalEditor => {}
                    Outcome::ThinkingChanged(_) => {}
                    Outcome::CycleModel(_) | Outcome::Suspend => {}
                    Outcome::Quit => {
                        turn.app.should_quit = true;
                        aborted = true;
                        break;
                    }
                    Outcome::Interrupt => {
                        aborted = true;
                        break;
                    }
                    Outcome::Handled => {}
                },
                Some(Err(_)) | None => {
                    turn.app.should_quit = true;
                    aborted = true;
                    break;
                }
            },
            Some(question) = next_question(turn.questions) => {
                turn.app.ask_question(question);

                if turn.app.is_interrupting() {
                    aborted = true;
                    break;
                }
            }
            Some(event) = receiver.recv() => {
                turn.app.apply_event(event);
                while let Ok(next) = receiver.try_recv() {
                    turn.app.apply_event(next);
                }
            }
            action = async { turn.remote.as_mut().unwrap().incoming.recv().await }, if turn.remote.is_some() => {
                match action {
                    Some(action) => match handle_remote(turn.app, action) {
                        Outcome::Interrupt => {
                            aborted = true;
                            break;
                        }
                        Outcome::Quit => {
                            turn.app.should_quit = true;
                            aborted = true;
                            break;
                        }
                        _ => {}
                    },
                    None => *turn.remote = None,
                }
            }
            answer = async {
                let (_, receiver) = suggesting.as_mut().unwrap();
                receiver.await
            }, if suggesting.is_some() => {
                let (prefix, _) = suggesting.take().expect("guarded by is_some");
                if let Ok(answer) = answer {
                    let items = answer
                        .get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    turn.app.apply_extension_suggestions(&prefix, items);
                }
            }
            answer = async { completing.as_mut().unwrap().await }, if completing.is_some() => {
                completing = None;
                if let Ok(answer) = answer {
                    apply_extension_completion_answer(turn.app, &answer);
                }
            }
            _ = &mut agent_turn => break,
            _ = ticker.tick() => {
                turn.app.tick = turn.app.tick.wrapping_add(1);
                turn.app.poll_branch();
            }
        }
    }

    drop(agent_turn);
    while let Ok(event) = receiver.try_recv() {
        turn.app.apply_event(event);
    }
    turn.app.finish_turn(aborted);
    if let Some(commands) = turn.commands.as_mut() {
        let observed = commands.session_observability().await;
        turn.app.set_session_observability(observed);
    }
    report_progress(progress, false);
    Ok(())
}

/// Apply a paired phone's request with the same queueing semantics as the local interface.
pub(crate) fn handle_remote(app: &mut App, action: crate::remote::FromPhone) -> Outcome {
    match action {
        crate::remote::FromPhone::Submit(text) => {
            app.queue_line(text);
            Outcome::Handled
        }
        crate::remote::FromPhone::Steer(text) => {
            app.queue_line(text);
            if app.is_running() {
                app.handle(event::Action::Interrupt)
            } else {
                Outcome::Handled
            }
        }
        crate::remote::FromPhone::FollowUp(text) => app.queue_follow_up_line(text),
        crate::remote::FromPhone::Abort => app.handle(event::Action::Interrupt),
    }
}

/// The next question from an extension.
async fn next_question(
    requests: &mut Option<crate::ui::UiRequests>,
) -> Option<crate::ui::UiRequest> {
    match requests {
        Some(requests) => requests.recv().await,
        None => std::future::pending().await,
    }
}

fn handle(app: &mut App, event: Event) -> Outcome {
    app.handle(event::action_for(&event))
}

/// A key nothing built in wanted, offered to whatever registered shortcuts.
async fn offer_shortcut(commands: &mut Option<Box<dyn Commands + 'static>>, event: &Event) -> bool {
    if event::action_for(event) != event::Action::Ignored {
        return false;
    }
    let Some(name) = event::key_name(event) else {
        return false;
    };
    match commands {
        Some(commands) => commands.shortcut(&name).await,
        None => false,
    }
}

/// Offer a key to `ctx.ui.onTerminalInput` before the interface does anything with it itself.
async fn offer_terminal_input(
    terminal_input: &Option<crate::ui::TerminalInputAsker>,
    app: &App,
    event: &Event,
) -> bool {
    if !app.wants_terminal_input() {
        return false;
    }
    let Some(terminal_input) = terminal_input else {
        return false;
    };
    let Some(data) = event::key_to_data(event) else {
        return false;
    };
    terminal_input
        .ask(data)
        .await
        .get("consume")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// Hand a key to the component a `custom()` overlay has open, and redraw it with what it looked
/// like afterward.
async fn offer_component_input(
    host_asker: &Option<crate::ui::HostAsker>,
    app: &mut App,
    event: &Event,
) -> bool {
    let Some(component_id) = app.component_overlay_id() else {
        return false;
    };
    if matches!(
        event::action_for(event),
        event::Action::Cancel | event::Action::Interrupt
    ) {
        return false;
    }
    let Some(host_asker) = host_asker else {
        return false;
    };
    let Some(data) = event::key_to_data(event) else {
        return false;
    };
    let component_id = component_id.to_string();
    let answer = host_asker
        .ask(
            "component_input",
            serde_json::json!({ "componentId": component_id, "data": data }),
        )
        .await;
    let lines = answer
        .get("lines")
        .and_then(serde_json::Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    app.set_component_overlay_lines(&component_id, lines);
    true
}

/// Offer a key to the component `setEditorComponent` replaced the built-in editor with, before the
/// built-in editor sees it.
pub(crate) async fn offer_editor_component_input(
    host_asker: &Option<crate::ui::HostAsker>,
    app: &mut App,
    event: &Event,
) -> bool {
    let Some(component_id) = app.editor_component_id() else {
        return false;
    };
    let Some(host_asker) = host_asker else {
        return false;
    };
    let Some(data) = event::key_to_data(event) else {
        return false;
    };
    let component_id = component_id.to_string();

    let text = app.editor_text();
    let answer = host_asker
        .ask(
            "component_input",
            serde_json::json!({ "componentId": component_id, "data": data, "text": text }),
        )
        .await;
    let lines = answer
        .get("lines")
        .and_then(serde_json::Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    app.set_editor_component_lines(&component_id, lines);
    answer
        .get("consume")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}
