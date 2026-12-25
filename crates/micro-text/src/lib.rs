//! Presentation-neutral text utilities: Myers diff, fuzzy matching, and formatting.

pub mod diff;
pub mod format;
pub mod fuzzy;

pub use diff::diff_lines;
pub use diff::Change;
pub use format::format_duration;
pub use format::format_tokens;
pub use format::normalize_fence_lang;
pub use format::shorten_home;
pub use fuzzy::match_strings;
pub use fuzzy::CharBag;
pub use fuzzy::StringMatch;
pub use fuzzy::StringMatchCandidate;
