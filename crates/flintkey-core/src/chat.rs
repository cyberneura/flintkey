//! Quick chat: the launcher's text, sent as the first message of a chat in a window of its own, with an AI coding
//! agent's CLI (Claude Code or Codex) or with the model on the Mac (`fm`, Apple Foundation Models).
//!
//! Turned on by `quick_chat` in `settings.yaml`. Holding the modifier key and pressing Enter opens the chat window
//! with what is typed. The app starts the CLI in the configured directory and relays its standard input and output;
//! the conversation itself is read by the shared chat engine in the page.

use crate::modifier::{Key, Modifiers};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// The key held with Enter when `quick_chat.modifier` is not written (Command on macOS).
pub const DEFAULT_MODIFIER: Modifiers = Modifiers::only(Key::Meta);
/// The folder under the state folder the agent runs in when `quick_chat.directory` is not written.
pub const DEFAULT_DIRECTORY_NAME: &str = "chat";

/// The CLI the chat runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    /// Claude Code (`claude`), in stream-json mode.
    Claude,
    /// Codex (`codex app-server`).
    Codex,
    /// Apple Foundation Models (`fm respond`, part of macOS 27 and later): the model on the Mac. It only answers
    /// with text; it has no tools.
    Fm,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Claude, Provider::Codex, Provider::Fm];

    pub fn name(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
            Provider::Fm => "fm",
        }
    }

    pub fn from_name(name: &str) -> Option<Provider> {
        Provider::ALL
            .into_iter()
            .find(|provider| provider.name().eq_ignore_ascii_case(name))
    }

    /// The name shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex",
            Provider::Fm => "Apple Foundation Models",
        }
    }

    /// The model used when `quick_chat.model` is not written.
    pub fn default_model(self) -> &'static str {
        match self {
            Provider::Claude => "claude-sonnet-5-5",
            Provider::Codex => "gpt-6.2-sol",
            Provider::Fm => "system",
        }
    }

    /// Whether the chat runs commands and reads files, so the folder it runs in and `inherit` mean something.
    pub fn is_agent(self) -> bool {
        self != Provider::Fm
    }

    /// Whether this OS has it at all. `fm` is a command of macOS.
    pub fn runs_on(self, os: crate::Os) -> bool {
        self != Provider::Fm || os == crate::Os::Macos
    }
}

/// `quick_chat` in `settings.yaml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickChat {
    /// The keys held with Enter to start a chat.
    pub modifier: Modifiers,
    pub provider: Provider,
    /// The model, as the CLI names it. The provider's default when not written.
    pub model: String,
    /// Where the agent runs, as written (`~` is expanded when used). `None`: a folder in Flintkey's state folder.
    pub directory: Option<String>,
    /// Whether the CLI may load the user's own settings, skills, MCP servers and hooks. Off by default: those run
    /// outside the sandbox the chat starts the CLI in.
    pub inherit: bool,
    /// Whether Claude Code runs its shell commands inside its sandbox (on by default). Off, commands run with the
    /// user's own permissions, still asking in the window first. Codex is always started in its read-only sandbox, and
    /// fm runs nothing, so neither uses it.
    pub sandbox: bool,
}

/// Whether a written `directory` says where it is without depending on the app's current folder: `~`, `~/…`, or an
/// absolute path on macOS / Linux (`/…`) or Windows (`C:\…`, `C:/…`, `\\server\…`).
pub fn is_anchored(directory: &str) -> bool {
    let bytes = directory.as_bytes();
    let home = directory == "~" || directory.starts_with("~/") || directory.starts_with("~\\");
    let drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'\\' | b'/');
    home || directory.starts_with('/') || directory.starts_with("\\\\") || drive
}

/// The folder the agent runs in: `directory` with `~` expanded, or [`DEFAULT_DIRECTORY_NAME`] in the state folder.
pub fn working_directory(directory: Option<&str>, home: &Path, state_dir: &Path) -> PathBuf {
    match directory {
        Some(directory) => crate::paths::expand_home(directory, home),
        None => state_dir.join(DEFAULT_DIRECTORY_NAME),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_are_read_by_name() {
        for provider in Provider::ALL {
            assert_eq!(Provider::from_name(provider.name()), Some(provider));
        }
        assert_eq!(Provider::from_name("Codex"), Some(Provider::Codex));
        assert_eq!(Provider::from_name("fm"), Some(Provider::Fm));
        assert_eq!(Provider::from_name("gemini"), None);
    }

    #[test]
    fn each_provider_has_a_default_model() {
        assert_eq!(Provider::Claude.default_model(), "claude-sonnet-5-5");
        assert_eq!(Provider::Codex.default_model(), "gpt-6.2-sol");
        assert_eq!(Provider::Fm.default_model(), "system");
    }

    #[test]
    fn fm_is_not_an_agent_and_only_macos_has_it() {
        assert!(Provider::Claude.is_agent() && Provider::Codex.is_agent());
        assert!(!Provider::Fm.is_agent());
        assert!(Provider::Fm.runs_on(crate::Os::Macos));
        assert!(!Provider::Fm.runs_on(crate::Os::Windows));
        assert!(!Provider::Fm.runs_on(crate::Os::Linux));
        assert!(Provider::Codex.runs_on(crate::Os::Windows));
    }

    #[test]
    fn a_directory_must_not_depend_on_the_current_folder() {
        for anchored in [
            "~",
            "~/notes",
            "~\\notes",
            "/srv/notes",
            "C:\\notes",
            "d:/notes",
            "\\\\server\\share",
        ] {
            assert!(is_anchored(anchored), "{anchored}");
        }
        for relative in ["notes", "./notes", "~user/notes", "C:notes", ""] {
            assert!(!is_anchored(relative), "{relative}");
        }
    }

    #[test]
    fn the_working_directory_expands_home_or_defaults_to_the_state_folder() {
        let home = Path::new("/home/me");
        let state = Path::new("/home/me/.local/state/flintkey");
        assert_eq!(
            working_directory(Some("~/notes"), home, state),
            Path::new("/home/me/notes")
        );
        assert_eq!(
            working_directory(Some("/srv/notes"), home, state),
            Path::new("/srv/notes")
        );
        assert_eq!(
            working_directory(None, home, state),
            Path::new("/home/me/.local/state/flintkey/chat")
        );
    }
}
