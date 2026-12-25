//! The interactive terminal interface.

mod app;
mod background;
mod capabilities;
mod clipboard;
mod commands;
mod diff;
mod event;
mod external_editor;
mod fork_selector;
mod images;
mod latex;
mod layout;
mod markdown;
mod menu;
pub use menu::MenuItem;
mod picker;
pub mod remote;
mod render;
mod runtime;
mod screen;
mod search;
mod session_selector;
mod tools;
mod typeset;
pub mod ui;
mod wrap;

pub mod editor;
pub mod theme;
pub mod transcript;

#[cfg(test)]
mod lib_tests;

pub use app::ResourceSection;
pub use app::Resources;
pub use app::TuiOptions;
pub use commands::Applied;
pub use commands::BashRun;
pub use commands::Commands;
pub use commands::ConversationState;
pub use commands::DoubleEscape;
pub use commands::Listings;
pub use commands::Preferences;
pub use screen::TuiMode;
pub use theme::Theme;
pub use ui::host_ask_channel;
pub use ui::terminal_input_channel;
pub use ui::ui_channel;
pub use ui::HostAsk;
pub use ui::HostAsker;
pub use ui::HostAsks;
pub use ui::TerminalInputAsker;
pub use ui::TerminalInputAsks;
pub use ui::UiAsker;
pub use ui::UiRequest;
pub use ui::UiRequests;

use anyhow::Result;
use micro_agent::Agent;
use micro_types::Message;

/// Run the interface with default options.
pub async fn run(agent: Agent, history: Vec<Message>) -> Result<Vec<Message>> {
    run_with(agent, history, TuiOptions::default()).await
}

/// Run the interface, returning the agent's conversation as it stands when the user leaves.
pub async fn run_with(
    mut agent: Agent,
    history: Vec<Message>,
    mut options: TuiOptions,
) -> Result<Vec<Message>> {
    screen::install_panic_hook();
    let mut screen = screen::Screen::enter(options.tui_mode)?;
    runtime::set_terminal_title(&runtime::workspace_title(&options.cwd));

    let _ = screen::IMAGES_IN_USE.set(capabilities::detect(&options.settings.terminal).images);
    background::prime();
    options.theme = Some(
        options
            .theme
            .unwrap_or_else(|| background::detect_theme(Some(&options.settings.theme))),
    );
    let mode = options.tui_mode;
    let exit_output = options.settings.exit_output;
    let mut said = Vec::new();
    let result = runtime::drive(&mut screen, &mut agent, &history, options, &mut said).await;
    screen.leave();

    if mode == TuiMode::Fullscreen && exit_output == commands::ExitOutput::Transcript {
        use std::io::Write as _;
        let mut out = std::io::stdout();
        for line in said {
            let _ = writeln!(out, "{line}");
        }
    }
    result?;

    Ok(agent.messages().to_vec())
}
