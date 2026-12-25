//! UI-neutral contracts shared by command handlers, TUI, CLI, and desktop frontends.

pub mod browser;
pub mod menu;
pub mod tasks;
pub mod ui;

pub use browser::browser_channel;
pub use browser::BrowserAction;
pub use browser::BrowserReceiver;
pub use browser::BrowserRequest;
pub use browser::BrowserSender;
pub use menu::MenuItem;
pub use tasks::accepted_task_input;
pub use tasks::is_task_tool;
pub use tasks::parse_task_list;
pub use tasks::TaskItem;
pub use tasks::TaskList;
pub use tasks::TaskStatus;
pub use tasks::UPDATE_PLAN_TOOL;
pub use ui::host_ask_channel;
pub use ui::terminal_input_channel;
pub use ui::ui_channel;
pub use ui::HostAsk;
pub use ui::HostAsker;
pub use ui::HostAsks;
pub use ui::QuestionAnswer;
pub use ui::QuestionOption;
pub use ui::QuestionSpec;
pub use ui::TerminalInputAsk;
pub use ui::TerminalInputAsker;
pub use ui::TerminalInputAsks;
pub use ui::UiAsker;
pub use ui::UiRequest;
pub use ui::UiRequests;
