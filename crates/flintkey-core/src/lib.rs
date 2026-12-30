//! The core of the Flintkey launcher, independent of any rendering engine.
//!
//! Everything here runs without a window: reading and writing the config folder, deciding what a
//! command launches, resolving secrets, and ranking search results. The desktop app is a thin layer on top.

pub mod alfred;
pub mod apps;
pub mod builtin;
pub mod calc;
pub mod chat;
pub mod clipboard;
pub mod command;
pub mod diagnostic;
pub mod favicon;
pub mod hotkey;
pub mod icon;
pub mod launch;
pub mod login_item;
pub mod modifier;
pub mod params;
pub mod paths;
pub mod search;
pub mod secrets;
pub mod send;
pub mod settings;
pub mod store;
pub mod system;
pub mod translate;
pub mod units;
pub mod usage;

mod atomic;
mod document;

pub use command::{Action, Command, Os, Output, Param, parse_command};
pub use diagnostic::Diagnostic;
