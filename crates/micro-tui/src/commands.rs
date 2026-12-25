//! The seam between a slash command and the state it changes.
//!
//! Host-facing command traits and results live in `micro-commands::host`; this module keeps
//! terminal-specific preferences alongside re-exports for compatibility.

pub use micro_commands::host::{Applied, BashRun, Commands, ConversationState, Listings};

/// What a second escape does when the prompt is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DoubleEscape {
    /// Show the conversation's branches, to go back to one.
    #[default]
    Tree,
    /// Branch from an earlier message.
    Fork,
    /// Nothing at all.
    None,
}

/// The preferences the interface honours, as it needs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scrollbar {
    #[default]
    Auto,
    Always,
    Hidden,
}

/// What is left on the terminal after a full-screen session ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExitOutput {
    #[default]
    Transcript,

    ResumeHint,
}

/// Whether a diagram written in a code block is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mermaid {
    Off,
    Final,
    #[default]
    Streaming,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Preferences {
    pub steer_all_at_once: bool,
    /// When the conversation shows how far through it you are.
    pub scrollbar: Scrollbar,
    /// Whether a diagram written in a code block is drawn.
    pub mermaid: Mermaid,
    /// What a full screen leaves behind when it goes.
    pub exit_output: ExitOutput,
    /// Whether rows the inline region gives up are cleared as it shrinks.
    pub clear_on_shrink: bool,

    pub hide_thinking: bool,
    /// Draw images in the terminal, where the terminal can.
    pub show_images: bool,
    /// The widest an image may be drawn, in cells.
    pub image_width_cells: u16,
    /// Shrink an image that would be wider than the room it has.
    pub auto_resize_images: bool,
    /// Refuse to attach images at all.
    pub block_images: bool,
    /// Columns of breathing room on each side of the input and lower interface components.
    pub content_padding: u16,
    /// Columns and rows kept clear between the terminal's edges and the interface.
    pub interface_padding: u16,
    /// Columns of ground either side of the transcript's text.
    pub output_pad: u16,
    /// How many completions the command menu offers at once.
    pub autocomplete_max_items: usize,
    /// Let the terminal draw its own cursor.
    pub show_hardware_cursor: bool,
    /// Report progress to the terminal while a turn runs.
    pub terminal_progress: bool,
    /// Open without the introduction, or with only its header.
    pub quiet_startup: micro_config::QuietStartup,
    /// Show warnings at all.
    pub warnings: bool,
    /// Say when a request paid to write a cache it could have read.
    pub cache_miss_notices: bool,
    /// What a second escape does when the prompt is empty.
    pub double_escape: DoubleEscape,
    /// Send a prompt written mid-answer straight away, interrupting what is running.
    pub follow_up_interrupts: bool,
    /// What the user said the terminal supports, in place of what it is detected to.
    pub terminal: crate::capabilities::Overrides,
    /// The command ctrl+g opens the prompt in, ahead of `$VISUAL` and `$EDITOR`.
    pub external_editor: Option<String>,
    /// Put text on the clipboard as soon as the mouse selects it.
    pub copy_on_select: bool,
    /// The theme asked for: `system`, a built-in or user theme's name, or a `light/dark` pair.
    pub theme: String,
    /// Move the conversation half a page at a time with the page keys.
    pub half_page_scroll: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            steer_all_at_once: false,
            scrollbar: Scrollbar::default(),
            mermaid: Mermaid::default(),
            exit_output: ExitOutput::default(),
            clear_on_shrink: false,
            hide_thinking: true,
            show_images: true,
            image_width_cells: 60,
            auto_resize_images: true,
            block_images: false,
            content_padding: 1,
            interface_padding: 0,
            output_pad: crate::render::transcript::PADDING as u16,
            autocomplete_max_items: crate::menu::MAX_VISIBLE,
            show_hardware_cursor: false,
            terminal_progress: true,
            quiet_startup: micro_config::QuietStartup::Off,
            warnings: true,
            cache_miss_notices: false,
            double_escape: DoubleEscape::Tree,
            follow_up_interrupts: false,
            terminal: crate::capabilities::Overrides::default(),
            external_editor: None,
            copy_on_select: true,
            theme: crate::theme::SYSTEM.to_string(),
            half_page_scroll: false,
        }
    }
}

impl From<&micro_config::Settings> for Preferences {
    fn from(settings: &micro_config::Settings) -> Self {
        Preferences {
            hide_thinking: settings.hide_thinking,
            show_images: settings.show_images,
            image_width_cells: settings.image_width_cells,
            auto_resize_images: settings.auto_resize_images,
            block_images: settings.block_images,
            content_padding: settings.content_padding,
            interface_padding: settings.interface_padding,
            output_pad: settings.output_pad,
            autocomplete_max_items: settings.autocomplete_max_items,
            show_hardware_cursor: settings.show_hardware_cursor,
            terminal_progress: settings.terminal_progress,
            quiet_startup: settings.quiet_startup,
            warnings: settings.warnings,
            cache_miss_notices: settings.cache_miss_notices,
            double_escape: match settings.double_escape {
                micro_config::DoubleEscape::Tree => DoubleEscape::Tree,
                micro_config::DoubleEscape::Fork => DoubleEscape::Fork,
                micro_config::DoubleEscape::None => DoubleEscape::None,
            },
            follow_up_interrupts: matches!(
                settings.follow_up_mode,
                micro_config::FollowUpMode::Interrupt
            ),
            steer_all_at_once: matches!(settings.steering_mode, micro_config::SteeringMode::All),
            scrollbar: match settings.fullscreen_scrollbar {
                micro_config::Scrollbar::Auto => Scrollbar::Auto,
                micro_config::Scrollbar::Always => Scrollbar::Always,
                micro_config::Scrollbar::Hidden => Scrollbar::Hidden,
            },
            mermaid: match settings.mermaid {
                micro_config::Mermaid::Off => Mermaid::Off,
                micro_config::Mermaid::Final => Mermaid::Final,
                micro_config::Mermaid::Streaming => Mermaid::Streaming,
            },
            exit_output: match settings.fullscreen_exit_output {
                micro_config::ExitOutput::Transcript => ExitOutput::Transcript,
                micro_config::ExitOutput::ResumeHint => ExitOutput::ResumeHint,
            },
            clear_on_shrink: settings.clear_on_shrink,
            terminal: crate::capabilities::Overrides::from_settings(settings),
            external_editor: settings.external_editor.clone(),
            copy_on_select: settings.copy_on_select,
            theme: settings.theme.clone(),
            half_page_scroll: settings.half_page_scroll,
        }
    }
}
