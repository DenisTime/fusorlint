//! Core of fusorlint: discovery, parsing, rules and findings.

pub mod cfg;
pub mod config;
pub mod data;
pub mod discover;
mod finding;
mod guard;
mod lines;
mod redact;
mod rules;
mod scan;
pub mod sol;
pub mod suppress;
pub mod ts;

pub use finding::{shown_path, Finding, Position, Severity, Source};
pub use lines::LineIndex;
pub use redact::{is_hidden, redact};
pub use rules::{rules, RuleMeta};
pub use scan::{scan, sort_findings, RuleSwitches, Scanner};
