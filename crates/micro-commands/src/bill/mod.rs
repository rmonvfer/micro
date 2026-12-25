//! What a session cost, and what the money went on.
//!
//! Separated into [`model`] (ledger parsing, pricing math, and activity timestamps) and
//! [`format`] (CLI/Markdown report formatting and `/bill` command execution).

mod format;
mod model;

#[cfg(test)]
mod tests;

pub(crate) use format::command;
pub use model::bill;
pub use model::bill_with_activity;
pub use model::Bill;
pub use model::BillActivity;
pub use model::BillLine;
pub use model::CompactionBill;
pub use model::DetailedBill;
pub use model::ModelCallBill;
pub use model::Side;
pub use model::ToolCostBill;
pub use model::TurnBill;
pub use model::UnknownAttempt;
