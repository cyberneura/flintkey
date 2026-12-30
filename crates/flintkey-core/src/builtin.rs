//! Built-in commands for Flintkey itself: its settings window, adding a command, its configuration folder. They
//! work on every OS without a command file.
//!
//! Like apps, they are listed only once something is typed. The app does what they ask itself ([`request`]); they
//! launch nothing.

use crate::command::{Action, Command, Param};
use crate::params;
use crate::store::StoredCommand;

/// The prefix of these commands' ids. No command file can have it (`:` is not in file names Flintkey writes).
pub const ID_PREFIX: &str = "flintkey:";

/// What the row shows as its type.
pub const KIND: &str = "flintkey";

/// A pane of the settings window, by the name the window's page knows it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    General,
    Commands,
    Translate,
    Chat,
    Send,
    About,
    /// Flintkey's license and the third-party notices, opened from About and the menus.
    Licenses,
}

impl Pane {
    pub fn name(self) -> &'static str {
        match self {
            Pane::General => "general",
            Pane::Commands => "commands",
            Pane::Translate => "translate",
            Pane::Chat => "chat",
            Pane::Send => "send",
            Pane::About => "about",
            Pane::Licenses => "licenses",
        }
    }
}

/// What a built-in command asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// Show the settings window on this pane.
    Settings(Pane),
    /// Show the Commands pane with a new command started. `title` is what was typed after the keyword, or empty.
    NewCommand { title: String },
    /// Open the configuration folder in the file manager.
    ConfigFolder,
}

struct Entry {
    id: &'static str,
    title: &'static str,
    keywords: &'static [&'static str],
    /// The one line under the title.
    detail: &'static str,
    /// The name of the value typed after the keyword, for a command that takes one.
    param: Option<&'static str>,
}

const ENTRIES: &[Entry] = &[
    Entry {
        id: "settings",
        title: "Flintkey Settings",
        keywords: &["flintkey", "flintkey settings", "config"],
        detail: "Open the settings window",
        param: None,
    },
    Entry {
        id: "commands",
        title: "Flintkey Commands",
        keywords: &["commands", "edit commands"],
        detail: "Open the list of commands in the settings window",
        param: None,
    },
    Entry {
        id: "new-command",
        title: "Add New Command…",
        keywords: &["new command", "add command"],
        detail: "Start a new command in the settings window",
        param: Some("title"),
    },
    Entry {
        id: "quick-translation",
        title: "Quick Translation Settings",
        keywords: &["quick translation"],
        detail: "Open the quick translation settings",
        param: None,
    },
    Entry {
        id: "quick-chat",
        title: "Quick Chat Settings",
        keywords: &["quick chat"],
        detail: "Open the quick chat settings",
        param: None,
    },
    Entry {
        id: "send-to",
        title: "Send To Settings",
        // Not `send to`: `se` would then put this above System Settings, as keyword prefix matches with equal use
        // are ordered by title. The title still matches `send`.
        keywords: &["destinations"],
        detail: "Open the settings of where typed text can be sent",
        param: None,
    },
    Entry {
        id: "about",
        title: "About Flintkey",
        keywords: &["about flintkey", "version"],
        detail: "Show the version",
        param: None,
    },
    Entry {
        id: "config-folder",
        title: "Open Flintkey Config Folder",
        keywords: &["config folder"],
        detail: "Open the folder of settings.yaml and the command files",
        param: None,
    },
];

fn find(id: &str) -> Option<&'static Entry> {
    let name = id.strip_prefix(ID_PREFIX)?;
    ENTRIES.iter().find(|entry| entry.id == name)
}

/// The built-in commands, for searching. Their action is a placeholder that is never run: the app asks [`request`]
/// what to do instead.
pub fn commands() -> Vec<StoredCommand> {
    ENTRIES
        .iter()
        .map(|entry| StoredCommand {
            id: format!("{ID_PREFIX}{}", entry.id),
            aliases: Vec::new(),
            command: Command {
                title: entry.title.to_string(),
                enabled: true,
                keywords: entry.keywords.iter().map(|keyword| keyword.to_string()).collect(),
                params: entry
                    .param
                    .iter()
                    .map(|name| Param {
                        name: name.to_string(),
                        required: false,
                        raw: false,
                    })
                    .collect(),
                help: None,
                help_run: None,
                hotkey: None,
                pin: false,
                icon: None,
                tags: Vec::new(),
                os: [].into(),
                output: None,
                action: Action::Url {
                    url: format!("{ID_PREFIX}{}", entry.id),
                },
            },
        })
        .collect()
}

/// The line a built-in command's row shows under its title. `None` for any other id.
pub fn detail(id: &str) -> Option<&'static str> {
    find(id).map(|entry| entry.detail)
}

/// What the built-in command `id` asks for, with `typed` being the launcher's input. `None` for any other id.
pub fn request(id: &str, typed: &str) -> Option<Request> {
    let entry = find(id)?;
    Some(match entry.id {
        "settings" => Request::Settings(Pane::General),
        "commands" => Request::Settings(Pane::Commands),
        "quick-translation" => Request::Settings(Pane::Translate),
        "quick-chat" => Request::Settings(Pane::Chat),
        "send-to" => Request::Settings(Pane::Send),
        "about" => Request::Settings(Pane::About),
        "config-folder" => Request::ConfigFolder,
        "new-command" => {
            let keywords: Vec<String> = entry.keywords.iter().map(|keyword| keyword.to_string()).collect();
            Request::NewCommand {
                title: params::after_keyword(&keywords, typed).unwrap_or_default().to_string(),
            }
        }
        other => unreachable!("built-in command `{other}` has no request"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_command_has_an_id_a_keyword_a_detail_and_a_request() {
        // Act
        let commands = commands();

        // Assert
        assert_eq!(commands.len(), ENTRIES.len());
        for stored in &commands {
            assert!(stored.id.starts_with(ID_PREFIX), "{}", stored.id);
            assert!(!stored.command.keywords.is_empty(), "{}", stored.id);
            assert!(detail(&stored.id).is_some(), "{}", stored.id);
            assert!(request(&stored.id, "").is_some(), "{}", stored.id);
        }
        let mut ids: Vec<&str> = commands.iter().map(|stored| stored.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), commands.len());
    }

    #[test]
    fn the_settings_commands_name_their_pane() {
        assert_eq!(
            request("flintkey:settings", "flintkey"),
            Some(Request::Settings(Pane::General))
        );
        assert_eq!(
            request("flintkey:commands", ""),
            Some(Request::Settings(Pane::Commands))
        );
        assert_eq!(
            request("flintkey:quick-translation", ""),
            Some(Request::Settings(Pane::Translate))
        );
        assert_eq!(request("flintkey:quick-chat", ""), Some(Request::Settings(Pane::Chat)));
        assert_eq!(request("flintkey:send-to", ""), Some(Request::Settings(Pane::Send)));
        assert_eq!(request("flintkey:about", ""), Some(Request::Settings(Pane::About)));
        assert_eq!(request("flintkey:config-folder", ""), Some(Request::ConfigFolder));
    }

    #[test]
    fn a_new_command_takes_what_was_typed_after_the_keyword_as_its_title() {
        // Act
        let with_title = request("flintkey:new-command", "Add Command  Team Wiki ");
        let keyword_only = request("flintkey:new-command", "new command");
        // Chosen from the list after typing something that is not a keyword.
        let fuzzy = request("flintkey:new-command", "add new");

        // Assert
        assert_eq!(
            with_title,
            Some(Request::NewCommand {
                title: "Team Wiki".to_string()
            })
        );
        assert_eq!(keyword_only, Some(Request::NewCommand { title: String::new() }));
        assert_eq!(fuzzy, Some(Request::NewCommand { title: String::new() }));
    }

    #[test]
    fn other_ids_are_not_built_in_commands() {
        assert_eq!(request("settings", ""), None);
        assert_eq!(request("flintkey:unknown", ""), None);
        assert_eq!(request("system:settings", ""), None);
        assert_eq!(detail("calc:result"), None);
    }

    #[test]
    fn only_adding_a_command_takes_a_value() {
        for stored in commands() {
            let takes_value = stored.id == "flintkey:new-command";
            assert_eq!(!stored.command.params.is_empty(), takes_value, "{}", stored.id);
        }
    }
}
