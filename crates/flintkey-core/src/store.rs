//! The config folder on disk.
//!
//! ```text
//! ~/.config/flintkey/
//! ├── settings.yaml
//! └── commands/
//!     ├── open-github.yaml     one file per command; the file name is the id
//!     └── deploy-blog.yaml
//! ```
//!
//! With one file per command, two machines adding commands separately never touch the same
//! file. Merging the folder in Git leaves nothing to resolve.

use crate::atomic::write_atomically;
use crate::command::{Command, parse_command};
use crate::diagnostic::Diagnostic;
use crate::document;
use crate::icon::{ICONS_FILE, IconConfig, parse_icons};
use crate::settings::{Settings, parse_settings};
use std::io;
use std::path::{Path, PathBuf};

const COMMANDS_DIR: &str = "commands";
const SETTINGS_FILE: &str = "settings.yaml";
const EXTENSION: &str = "yaml";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCommand {
    /// The file name without `.yaml`.
    pub id: String,
    pub command: Command,
    /// Other names an installed app is found by ([`crate::apps::InstalledApp::aliases`]). Unlike keywords, they rank
    /// no higher than a title, so an app never takes over a keyword of a command. Empty for everything but apps.
    pub aliases: Vec<String>,
}

/// A command file that could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenCommand {
    pub id: String,
    pub path: PathBuf,
    pub problems: Vec<Diagnostic>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct LoadedCommands {
    /// Sorted by id.
    pub commands: Vec<StoredCommand>,
    /// Sorted by id. A broken file does not hide the valid ones.
    pub broken: Vec<BrokenCommand>,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("`{0}` cannot be used as a command id")]
    InvalidId(String),
    #[error("the command is not valid: {}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    Invalid(Vec<Diagnostic>),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// What saving a command did to its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saved {
    /// The file already meant the same thing, so nothing was written.
    Unchanged,
    Created,
    /// Only the changed keys were rewritten. Comments and formatting are kept.
    Edited,
    /// The whole file was rewritten in the fixed format. Comments are lost.
    Rewritten,
}

pub struct Store {
    root: PathBuf,
}

/// The id becomes a file name, so it must be exactly one harmless path component.
fn validate_id(id: &str) -> Result<(), StoreError> {
    let harmless = !id.is_empty()
        && !id.starts_with('.')
        && !id.contains(['/', '\\', ':', '\0'])
        && Path::new(id).components().count() == 1;
    if harmless {
        Ok(())
    } else {
        Err(StoreError::InvalidId(id.to_string()))
    }
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn command_path(&self, id: &str) -> Result<PathBuf, StoreError> {
        validate_id(id)?;
        Ok(self.root.join(COMMANDS_DIR).join(format!("{id}.{EXTENSION}")))
    }

    /// Reads every `commands/*.yaml`. A missing folder is treated as an empty config.
    pub fn load_commands(&self) -> io::Result<LoadedCommands> {
        let entries = match std::fs::read_dir(self.root.join(COMMANDS_DIR)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(LoadedCommands::default()),
            Err(error) => return Err(error),
        };
        let mut loaded = LoadedCommands::default();
        for entry in entries {
            let path = entry?.path();
            let is_command_file = path.extension().is_some_and(|extension| extension == EXTENSION) && path.is_file();
            let Some(id) = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()) else {
                continue;
            };
            if !is_command_file || id.starts_with('.') {
                continue;
            }
            let parsed = match std::fs::read_to_string(&path) {
                Ok(source) => parse_command(&source),
                Err(error) => Err(vec![Diagnostic::file(format!("could not read the file: {error}"))]),
            };
            match parsed {
                Ok(command) => loaded.commands.push(StoredCommand {
                    id,
                    command,
                    aliases: Vec::new(),
                }),
                Err(problems) => loaded.broken.push(BrokenCommand { id, path, problems }),
            }
        }
        loaded.commands.sort_by(|a, b| a.id.cmp(&b.id));
        loaded.broken.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(loaded)
    }

    /// The raw text of a command file, for the YAML view in the settings UI.
    pub fn read_command_source(&self, id: &str) -> Result<String, StoreError> {
        Ok(std::fs::read_to_string(self.command_path(id)?)?)
    }

    /// Saves a command edited in the form. In an existing file, everything unrelated to the change
    /// is kept as is.
    pub fn save_command(&self, id: &str, command: &Command) -> Result<Saved, StoreError> {
        let (path, text, saved) = self.prepare_command(id, command)?;
        if saved != Saved::Unchanged {
            write_atomically(&path, &text)?;
        }
        Ok(saved)
    }

    /// The text [`Store::save_command`] would write, without writing it. For showing the YAML of a form
    /// that has not been saved yet.
    pub fn preview_command(&self, id: &str, command: &Command) -> Result<String, StoreError> {
        Ok(self.prepare_command(id, command)?.1)
    }

    fn prepare_command(&self, id: &str, command: &Command) -> Result<(PathBuf, String, Saved), StoreError> {
        let path = self.command_path(id)?;
        let (text, saved) = match std::fs::read_to_string(&path) {
            Ok(source) => {
                let updated = document::update(&source, command);
                let saved = if updated.text == source {
                    Saved::Unchanged
                } else if updated.kept_formatting {
                    Saved::Edited
                } else {
                    Saved::Rewritten
                };
                (updated.text, saved)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (document::render(command), Saved::Created),
            Err(error) => return Err(error.into()),
        };
        // A `Command` can be built with invalid values such as an empty title. Writing it as is would
        // make the command vanish from the list on the next load. Check that it reads back before writing.
        // Check even when the text is unchanged: rewriting an invalid command can produce the same text
        // as an already broken file.
        match parse_command(&text) {
            Ok(written) if written == *command => {}
            Ok(_) => {
                return Err(StoreError::Invalid(vec![Diagnostic::file(
                    "the command would not read back unchanged from its file",
                )]));
            }
            Err(problems) => return Err(StoreError::Invalid(problems)),
        }
        Ok((path, text, saved))
    }

    /// Saves a command edited as raw YAML. Text that is not a valid command is rejected,
    /// so a typo cannot make a working command vanish from the launcher.
    pub fn save_command_source(&self, id: &str, source: &str) -> Result<Command, StoreError> {
        let path = self.command_path(id)?;
        let command = parse_command(source).map_err(StoreError::Invalid)?;
        write_atomically(&path, source)?;
        Ok(command)
    }

    /// Deletes a command file. Deleting a missing file is not an error.
    pub fn delete_command(&self, id: &str) -> Result<(), StoreError> {
        match std::fs::remove_file(self.command_path(id)?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Saves settings edited in a form. Like [`Store::save_command`], only keys whose meaning changed are
    /// rewritten, and the text is read back before writing.
    pub fn save_settings(&self, settings: &Settings) -> Result<Saved, StoreError> {
        let path = self.root.join(SETTINGS_FILE);
        let (text, saved) = match std::fs::read_to_string(&path) {
            Ok(source) => {
                let updated = document::update_settings(&source, settings);
                let saved = if updated.text == source {
                    Saved::Unchanged
                } else if updated.kept_formatting {
                    Saved::Edited
                } else {
                    Saved::Rewritten
                };
                (updated.text, saved)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                (document::render_settings(settings), Saved::Created)
            }
            Err(error) => return Err(error.into()),
        };
        match parse_settings(&text) {
            Ok(written) if written == *settings => {}
            Ok(_) => {
                return Err(StoreError::Invalid(vec![Diagnostic::file(
                    "the settings would not read back unchanged from settings.yaml",
                )]));
            }
            Err(problems) => return Err(StoreError::Invalid(problems)),
        }
        if saved != Saved::Unchanged {
            std::fs::create_dir_all(&self.root)?;
            write_atomically(&path, &text)?;
        }
        Ok(saved)
    }

    /// The raw text of `settings.yaml`, for the settings UI. Empty if the file does not exist.
    pub fn read_settings_source(&self) -> io::Result<String> {
        match std::fs::read_to_string(self.root.join(SETTINGS_FILE)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            result => result,
        }
    }

    /// Saves `settings.yaml` edited as raw YAML. Text that is not valid settings is refused.
    pub fn save_settings_source(&self, source: &str) -> Result<Settings, StoreError> {
        let settings = parse_settings(source).map_err(StoreError::Invalid)?;
        std::fs::create_dir_all(&self.root)?;
        write_atomically(&self.root.join(SETTINGS_FILE), source)?;
        Ok(settings)
    }

    /// Reads `settings.yaml`. Defaults if the file is missing.
    pub fn load_settings(&self) -> io::Result<Result<Settings, Vec<Diagnostic>>> {
        match std::fs::read_to_string(self.root.join(SETTINGS_FILE)) {
            Ok(source) => Ok(parse_settings(&source)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Ok(Settings::default())),
            Err(error) => Err(error),
        }
    }

    /// Reads `icons.yaml`. Empty if the file is missing.
    pub fn load_icons(&self) -> io::Result<Result<IconConfig, Vec<Diagnostic>>> {
        match std::fs::read_to_string(self.root.join(ICONS_FILE)) {
            Ok(source) => Ok(parse_icons(&source)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Ok(IconConfig::default())),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Action;
    use crate::settings::Display;

    fn url_command(title: &str, url: &str) -> Command {
        Command {
            title: title.into(),
            enabled: true,
            keywords: vec![],
            params: Vec::new(),
            help: None,
            help_run: None,
            hotkey: None,
            pin: false,
            icon: None,
            tags: vec![],
            os: [].into(),
            output: None,
            action: Action::Url { url: url.into() },
        }
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        (dir, store)
    }

    fn write(store: &Store, relative: &str, text: &str) {
        let path = store.root().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn files_in_commands(store: &Store) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(store.root().join("commands"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn missing_folder_is_an_empty_configuration() {
        // Arrange
        let (_dir, store) = store();

        // Act
        let loaded = store.load_commands().unwrap();
        let settings = store.load_settings().unwrap();

        // Assert
        assert_eq!(loaded, LoadedCommands::default());
        assert_eq!(settings, Ok(Settings::default()));
    }

    #[test]
    fn commands_are_loaded_sorted_and_a_broken_file_does_not_hide_the_others() {
        // Arrange
        let (_dir, store) = store();
        write(
            &store,
            "commands/zeta.yaml",
            "title: Z\ntype: url\nurl: https://z.example\n",
        );
        write(
            &store,
            "commands/alpha.yaml",
            "title: A\ntype: url\nurl: https://a.example\n",
        );
        write(&store, "commands/broken.yaml", "title: B\ntype: nope\n");

        // Act
        let loaded = store.load_commands().unwrap();

        // Assert
        assert_eq!(
            loaded.commands,
            [
                StoredCommand {
                    id: "alpha".into(),
                    command: url_command("A", "https://a.example"),
                    aliases: vec![],
                },
                StoredCommand {
                    id: "zeta".into(),
                    command: url_command("Z", "https://z.example"),
                    aliases: vec![],
                },
            ]
        );
        assert_eq!(loaded.broken.len(), 1);
        assert_eq!(loaded.broken[0].id, "broken");
        assert_eq!(loaded.broken[0].path, store.root().join("commands/broken.yaml"));
        assert_eq!(loaded.broken[0].problems[0].line, Some(2));
    }

    #[test]
    fn files_that_are_not_commands_are_ignored() {
        // Arrange
        let (_dir, store) = store();
        write(
            &store,
            "commands/real.yaml",
            "title: R\ntype: url\nurl: https://r.example\n",
        );
        write(&store, "commands/README.md", "notes");
        write(&store, "commands/old.yml", "title: O\ntype: nope\n");
        write(&store, "commands/.hidden.yaml", "title: H\ntype: nope\n");
        write(&store, "commands/folder.yaml/inner.yaml", "title: I\ntype: nope\n");

        // Act
        let loaded = store.load_commands().unwrap();

        // Assert
        assert_eq!(
            loaded.commands.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["real"]
        );
        assert!(loaded.broken.is_empty(), "{:?}", loaded.broken);
    }

    #[test]
    fn file_that_is_not_text_is_reported_as_broken() {
        // Arrange
        let (_dir, store) = store();
        std::fs::create_dir_all(store.root().join("commands")).unwrap();
        std::fs::write(store.root().join("commands/binary.yaml"), [0xff, 0xfe, 0x00]).unwrap();

        // Act
        let loaded = store.load_commands().unwrap();

        // Assert
        assert_eq!(loaded.broken.len(), 1);
        assert!(
            loaded.broken[0].problems[0]
                .message
                .starts_with("could not read the file")
        );
    }

    #[test]
    fn new_command_is_created_and_loads_back() {
        // Arrange
        let (_dir, store) = store();
        let command = url_command("GitHub", "https://github.com");

        // Act
        let saved = store.save_command("open-github", &command).unwrap();

        // Assert
        assert_eq!(saved, Saved::Created);
        assert_eq!(
            store.read_command_source("open-github").unwrap(),
            "title: GitHub\ntype: url\nurl: https://github.com\n"
        );
        assert_eq!(
            store.load_commands().unwrap().commands,
            [StoredCommand {
                id: "open-github".into(),
                command,
                aliases: vec![],
            }]
        );
        assert_eq!(files_in_commands(&store), ["open-github.yaml"]);
    }

    #[test]
    fn saving_an_unchanged_command_does_not_write_the_file() {
        // Arrange
        let (_dir, store) = store();
        let source = "# mine\ntitle: \"GitHub\"\ntype: url\nurl: https://github.com\n";
        write(&store, "commands/gh.yaml", source);
        let path = store.command_path("gh").unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();

        // Act
        let saved = store
            .save_command("gh", &url_command("GitHub", "https://github.com"))
            .unwrap();

        // Assert
        assert_eq!(saved, Saved::Unchanged);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), before);
    }

    #[test]
    fn preview_shows_the_text_a_save_would_write_without_writing_it() {
        // Arrange
        let (_dir, store) = store();
        let source = "# mine\ntitle: GitHub\ntype: url\nurl: https://github.com\n";
        write(&store, "commands/gh.yaml", source);

        // Act
        let preview = store
            .preview_command("gh", &url_command("GitHub", "https://github.com/pulls"))
            .unwrap();
        let invalid = store.preview_command("gh", &url_command("", "https://github.com"));

        // Assert
        assert_eq!(
            preview,
            "# mine\ntitle: GitHub\ntype: url\nurl: https://github.com/pulls\n"
        );
        assert_eq!(store.read_command_source("gh").unwrap(), source);
        assert!(matches!(invalid, Err(StoreError::Invalid(_))), "{invalid:?}");
    }

    #[test]
    fn saving_a_changed_command_edits_the_file_in_place() {
        // Arrange
        let (_dir, store) = store();
        write(
            &store,
            "commands/gh.yaml",
            "# mine\ntitle: \"GitHub\"\ntype: url\nurl: https://github.com   # home\n",
        );

        // Act
        let saved = store
            .save_command("gh", &url_command("GitHub", "https://github.com/pulls"))
            .unwrap();

        // Assert
        assert_eq!(saved, Saved::Edited);
        assert_eq!(
            store.read_command_source("gh").unwrap(),
            "# mine\ntitle: \"GitHub\"\ntype: url\nurl: https://github.com/pulls   # home\n"
        );
        assert_eq!(files_in_commands(&store), ["gh.yaml"]);
    }

    #[test]
    fn saving_over_a_broken_file_rewrites_it() {
        // Arrange
        let (_dir, store) = store();
        write(&store, "commands/gh.yaml", "title: GitHub\ntype: nope\n");

        // Act
        let saved = store
            .save_command("gh", &url_command("GitHub", "https://github.com"))
            .unwrap();

        // Assert
        assert_eq!(saved, Saved::Rewritten);
        assert!(store.load_commands().unwrap().broken.is_empty());
    }

    #[test]
    fn command_that_would_not_load_again_is_refused_and_nothing_is_written() {
        // Arrange: the fields are public, so values that fail validation can be built.
        let (_dir, store) = store();
        let original = "# mine\ntitle: GitHub\ntype: url\nurl: https://github.com\n";
        write(&store, "commands/existing.yaml", original);
        write(&store, "commands/broken.yaml", "title: GitHub\ntype: nope\n");
        let invalid = [
            url_command("", "https://github.com"),
            url_command("GitHub", "github.com"),
        ];

        for command in &invalid {
            for id in ["new", "existing", "broken"] {
                // Act
                let saved = store.save_command(id, command);

                // Assert
                assert!(
                    matches!(saved, Err(StoreError::Invalid(_))),
                    "saved {command:?} as {id}: {saved:?}"
                );
            }
        }
        assert_eq!(store.read_command_source("existing").unwrap(), original);
        assert_eq!(
            store.read_command_source("broken").unwrap(),
            "title: GitHub\ntype: nope\n"
        );
        assert_eq!(files_in_commands(&store), ["broken.yaml", "existing.yaml"]);
    }

    #[test]
    fn saving_an_invalid_command_over_identical_invalid_text_is_still_refused() {
        // Arrange: the rewrite equals the original text, so it looks like "no change".
        let (_dir, store) = store();
        let source = "title: GitHub\ntype: url\nurl: github.com\n";
        write(&store, "commands/gh.yaml", source);

        // Act
        let saved = store.save_command("gh", &url_command("GitHub", "github.com"));

        // Assert
        assert!(matches!(saved, Err(StoreError::Invalid(_))), "{saved:?}");
    }

    #[test]
    fn raw_yaml_is_saved_verbatim_when_valid_and_refused_when_not() {
        // Arrange
        let (_dir, store) = store();
        let valid = "# hand written\ntitle:   Spaced\ntype: url\nurl: https://example.com\n";
        let invalid = "title: Spaced\ntype: url\n";

        // Act
        let accepted = store.save_command_source("raw", valid).unwrap();
        let refused = store.save_command_source("raw", invalid);

        // Assert
        assert_eq!(accepted, url_command("Spaced", "https://example.com"));
        let Err(StoreError::Invalid(problems)) = refused else {
            panic!("expected a refusal")
        };
        assert_eq!(problems[0].to_string(), "line 2, column 7: type `url` needs `url`");
        assert_eq!(store.read_command_source("raw").unwrap(), valid);
    }

    #[test]
    fn deleting_removes_the_file_and_is_harmless_when_repeated() {
        // Arrange
        let (_dir, store) = store();
        store
            .save_command("gone", &url_command("X", "https://example.com"))
            .unwrap();

        // Act
        store.delete_command("gone").unwrap();
        store.delete_command("gone").unwrap();

        // Assert
        assert!(files_in_commands(&store).is_empty());
    }

    #[test]
    fn ids_that_would_escape_the_commands_folder_are_refused() {
        // Arrange
        let (_dir, store) = store();
        let command = url_command("X", "https://example.com");

        for id in [
            "",
            ".",
            "..",
            "../settings",
            "a/b",
            "a\\b",
            ".hidden",
            "C:evil",
            "nul\0byte",
        ] {
            // Act
            let saved = store.save_command(id, &command);
            let deleted = store.delete_command(id);

            // Assert
            assert!(matches!(saved, Err(StoreError::InvalidId(_))), "save accepted {id:?}");
            assert!(
                matches!(deleted, Err(StoreError::InvalidId(_))),
                "delete accepted {id:?}"
            );
        }
        assert!(!store.root().join("commands").exists());
    }

    #[test]
    fn ids_with_spaces_dots_and_japanese_are_accepted() {
        // Arrange
        let (_dir, store) = store();
        let command = url_command("X", "https://example.com");

        for id in ["open github", "v1.2", "ブログ", "a-b_c"] {
            // Act
            let saved = store.save_command(id, &command).unwrap();

            // Assert
            assert_eq!(saved, Saved::Created, "id {id:?}");
        }
        assert_eq!(store.load_commands().unwrap().commands.len(), 4);
    }

    #[test]
    fn settings_saved_from_a_form_keep_comments_and_change_one_line() {
        // Arrange
        let (_dir, store) = store();
        let source = "# my machine\nhotkey: alt+space   # the launcher\nwindow:\n  display: cursor\n";
        write(&store, "settings.yaml", source);
        let mut settings = store.load_settings().unwrap().unwrap();
        settings.hotkey = "shift+ctrl+space".into();

        // Act
        let saved = store.save_settings(&settings).unwrap();

        // Assert
        assert_eq!(saved, Saved::Edited);
        assert_eq!(
            store.read_settings_source().unwrap(),
            "# my machine\nhotkey: shift+ctrl+space   # the launcher\nwindow:\n  display: cursor\n"
        );
    }

    #[test]
    fn settings_without_a_file_are_created_with_every_key() {
        // Arrange
        let (_dir, store) = store();
        let settings = Settings {
            hotkey: "cmd+space".into(),
            display: Display::Primary,
            opacity: 100,
            terminal: Some(crate::launch::TerminalApp::Terminal),
            quick_translate: None,
            quick_chat: None,
            send_to: crate::send::defaults(),
        };

        // Act
        let saved = store.save_settings(&settings).unwrap();

        // Assert
        assert_eq!(saved, Saved::Created);
        assert_eq!(
            store.read_settings_source().unwrap(),
            "hotkey: cmd+space\nwindow:\n  display: primary\n  opacity: 100\nterminal:\n  app: terminal\n"
        );
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
    }

    #[test]
    fn quick_translate_is_written_and_kept_when_other_keys_change() {
        // Arrange
        let (_dir, store) = store();
        let mut settings = Settings {
            quick_translate: Some(crate::translate::QuickTranslate {
                modifier: crate::translate::DEFAULT_MODIFIER,
                languages: ["ja".into(), "en".into()],
                model: crate::translate::DEFAULT_MODEL.into(),
                provider: crate::translate::Translator::Anthropic,
                api_key: Some("op://Private/Example/credential".into()),
                run: None,
            }),
            ..Settings::default()
        };

        // Act
        let created = store.save_settings(&settings).unwrap();
        settings.opacity = 80;
        let edited = store.save_settings(&settings).unwrap();

        // Assert
        assert_eq!((created, edited), (Saved::Created, Saved::Edited));
        let source = store.read_settings_source().unwrap();
        assert!(source.contains("quick_translate:\n  modifier: alt\n"), "{source}");
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
    }

    #[test]
    fn quick_chat_is_written_and_kept_when_other_keys_change() {
        // Arrange
        let (_dir, store) = store();
        let mut settings = Settings {
            quick_chat: Some(crate::chat::QuickChat {
                modifier: crate::chat::DEFAULT_MODIFIER,
                provider: crate::chat::Provider::Codex,
                model: "gpt-6.2-sol".into(),
                directory: Some("~/notes".into()),
                inherit: false,
                sandbox: true,
            }),
            ..Settings::default()
        };

        // Act
        let created = store.save_settings(&settings).unwrap();
        settings.opacity = 80;
        let edited = store.save_settings(&settings).unwrap();

        // Assert
        assert_eq!((created, edited), (Saved::Created, Saved::Edited));
        let source = store.read_settings_source().unwrap();
        assert!(
            source.contains("quick_chat:\n  modifier: meta\n  provider: codex\n  model: gpt-6.2-sol\n  directory: ~/notes\n  inherit: false\n  sandbox: true\n"),
            "{source}"
        );
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
    }

    const HAND_WRITTEN_SETTINGS: &str = "\
# my machine
hotkey: alt+space   # the launcher
window:
  display: cursor

# chat with the agent in my notes
quick_chat:
  provider: codex   # the other one is not installed here
  directory: ~/notes
";

    #[test]
    fn turning_the_chat_sandbox_off_and_on_edits_only_that_key() {
        // Arrange: a hand-written file without `sandbox` (on, as when it is not written).
        let (_dir, store) = store();
        std::fs::write(store.root.join(SETTINGS_FILE), HAND_WRITTEN_SETTINGS).unwrap();
        let mut settings = store.load_settings().unwrap().unwrap();
        assert!(settings.quick_chat.as_ref().unwrap().sandbox);

        // Act
        settings.quick_chat.as_mut().unwrap().sandbox = false;
        let off = store.save_settings(&settings).unwrap();
        let off_source = store.read_settings_source().unwrap();
        settings.quick_chat.as_mut().unwrap().sandbox = true;
        let on = store.save_settings(&settings).unwrap();
        let on_source = store.read_settings_source().unwrap();

        // Assert
        assert_eq!((off, on), (Saved::Edited, Saved::Edited));
        assert!(off_source.contains("sandbox: false"), "{off_source}");
        assert!(off_source.contains("# chat with the agent in my notes"), "{off_source}");
        assert!(
            off_source.contains("provider: codex   # the other one is not installed here"),
            "{off_source}"
        );
        assert!(!on_source.contains("sandbox: false"), "{on_source}");
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
    }

    #[test]
    fn turning_a_quick_section_on_adds_it_and_keeps_the_rest_of_the_file() {
        // Arrange
        let (_dir, store) = store();
        write(&store, "settings.yaml", HAND_WRITTEN_SETTINGS);
        let mut settings = store.load_settings().unwrap().unwrap();
        settings.quick_translate = Some(crate::translate::QuickTranslate {
            modifier: crate::translate::DEFAULT_MODIFIER,
            languages: ["ja".into(), "en".into()],
            model: crate::translate::DEFAULT_MODEL.into(),
            provider: crate::translate::Translator::Anthropic,
            api_key: Some("env:EXAMPLE_KEY".into()),
            run: None,
        });

        // Act
        let saved = store.save_settings(&settings).unwrap();

        // Assert: the section goes where a new file has it, with its keys in the same order.
        assert_eq!(saved, Saved::Edited);
        let section = "\
quick_translate:
  modifier: alt
  languages:
    - ja
    - en
  provider: anthropic
  model: claude-haiku-5-5
  api_key: env:EXAMPLE_KEY
";
        assert_eq!(
            store.read_settings_source().unwrap(),
            HAND_WRITTEN_SETTINGS.replace(
                "\n# chat with the agent in my notes\n",
                &format!("{section}\n# chat with the agent in my notes\n")
            )
        );
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
    }

    #[test]
    fn turning_off_the_only_section_written_keeps_the_comments_and_writes_the_keys_of_a_new_file() {
        // Arrange
        let (_dir, store) = store();
        write(
            &store,
            "settings.yaml",
            "# Shared settings\n# see the wiki\nquick_translate:\n  # my key\n  api_key: op://Private/Example/credential   # ref\n# end\n",
        );
        let mut settings = store.load_settings().unwrap().unwrap();
        settings.quick_translate = None;

        // Act
        let removed = store.save_settings(&settings).unwrap();
        let after_removal = store.read_settings_source().unwrap();
        settings.opacity = 80;
        let later = store.save_settings(&settings).unwrap();

        // Assert: not `{}`, which a later save would keep as a one-line file.
        assert_eq!((removed, later), (Saved::Edited, Saved::Edited));
        assert_eq!(
            after_removal,
            "# Shared settings\n# see the wiki\n# end\nhotkey: alt+space\nwindow:\n  display: cursor\n"
        );
        assert_eq!(
            store.read_settings_source().unwrap(),
            "# Shared settings\n# see the wiki\n# end\nhotkey: alt+space\nwindow:\n  display: cursor\n  opacity: 80\n"
        );
    }

    #[test]
    fn changing_one_key_of_a_quick_section_keeps_its_other_lines_and_comments() {
        // Arrange
        let (_dir, store) = store();
        write(&store, "settings.yaml", HAND_WRITTEN_SETTINGS);
        let mut settings = store.load_settings().unwrap().unwrap();
        settings.quick_chat.as_mut().unwrap().directory = Some("~/work".into());

        // Act
        let saved = store.save_settings(&settings).unwrap();

        // Assert
        assert_eq!(saved, Saved::Edited);
        assert_eq!(
            store.read_settings_source().unwrap(),
            HAND_WRITTEN_SETTINGS.replace("directory: ~/notes", "directory: ~/work")
        );
    }

    #[test]
    fn a_translation_section_written_before_provider_existed_gains_it_only_when_the_translator_changes() {
        // Arrange: the API, by its key alone.
        let (_dir, store) = store();
        let written = "quick_translate:\n  # my key\n  api_key: env:EXAMPLE_KEY   # set in the shell\n";
        write(&store, "settings.yaml", written);
        let mut settings = store.load_settings().unwrap().unwrap();

        // Act: another model, then another translator.
        settings.quick_translate.as_mut().unwrap().model = "claude-sonnet-5-5".into();
        store.save_settings(&settings).unwrap();
        let after_model = store.read_settings_source().unwrap();
        let translate = settings.quick_translate.as_mut().unwrap();
        translate.provider = crate::translate::Translator::Script;
        translate.model = String::new();
        translate.run = Some("~/bin/translate".into());
        store.save_settings(&settings).unwrap();
        let after_provider = store.read_settings_source().unwrap();

        // Assert: the key and its comments stay; `provider` appears only with the second save, and `model` goes.
        assert_eq!(
            after_model,
            "quick_translate:\n  # my key\n  api_key: env:EXAMPLE_KEY   # set in the shell\n  model: claude-sonnet-5-5\n"
        );
        assert!(
            after_provider.contains("  # my key\n  api_key: env:EXAMPLE_KEY   # set in the shell\n"),
            "{after_provider}"
        );
        assert!(after_provider.contains("  provider: script\n"), "{after_provider}");
        assert!(after_provider.contains("  run: ~/bin/translate\n"), "{after_provider}");
        assert!(!after_provider.contains("model"), "{after_provider}");
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
    }

    #[test]
    fn send_to_is_written_only_when_it_differs_from_the_defaults() {
        // Arrange
        let (_dir, store) = store();
        write(&store, "settings.yaml", HAND_WRITTEN_SETTINGS);
        let mut settings = store.load_settings().unwrap().unwrap();

        // Act: another key first, then the destinations.
        settings.opacity = 80;
        store.save_settings(&settings).unwrap();
        let without = store.read_settings_source().unwrap();
        settings.send_to.truncate(1);
        settings.send_to[0].modifier = Some(crate::modifier::Modifiers::parse("right-ctrl").unwrap());
        store.save_settings(&settings).unwrap();
        let with = store.read_settings_source().unwrap();
        settings.send_to.clear();
        store.save_settings(&settings).unwrap();
        let off = store.read_settings_source().unwrap();

        // Assert
        assert!(!without.contains("send_to"), "{without}");
        assert!(
            with.starts_with("# my machine\nhotkey: alt+space   # the launcher\n"),
            "{with}"
        );
        assert!(with.contains("send_to:\n"), "{with}");
        assert!(with.contains("title: Search Google"), "{with}");
        assert!(with.contains("modifier: right-ctrl"), "{with}");
        assert!(!with.contains("ChatGPT"), "{with}");
        assert!(off.contains("send_to: []"), "{off}");
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
        // The keys of a destination in the order of a new file, not alphabetical.
        assert!(
            with.ends_with(
                "send_to:\n- title: Search Google\n  url: https://www.google.com/search?q={query}\n  modifier: right-ctrl\n"
            ),
            "{with}"
        );
    }

    #[test]
    fn changing_one_destination_keeps_the_others_and_their_comments() {
        // Arrange
        let (_dir, store) = store();
        let written = "\
send_to:
  # the team wiki
  - title: Wiki   # ours
    url: https://wiki.example.com/?q={query}
  # notes
  - title: Note
    run: ~/bin/note {query}
";
        write(&store, "settings.yaml", written);
        let mut settings = store.load_settings().unwrap().unwrap();

        // Act: keys for the second, then a third added, then the last two removed.
        settings.send_to[1].modifier = Some(crate::modifier::Modifiers::parse("ctrl").unwrap());
        store.save_settings(&settings).unwrap();
        let keyed = store.read_settings_source().unwrap();
        settings.send_to.push(crate::send::defaults().remove(3));
        store.save_settings(&settings).unwrap();
        let added = store.read_settings_source().unwrap();
        settings.send_to.pop();
        settings.send_to.pop();
        let saved = store.save_settings(&settings).unwrap();
        let removed = store.read_settings_source().unwrap();

        // Assert
        assert_eq!(keyed, format!("{written}    modifier: ctrl\n"));
        assert_eq!(
            added,
            format!("{written}    modifier: ctrl\n  - title: Send to Spotlight\n    spotlight: true\n")
        );
        assert_eq!(
            removed,
            "send_to:\n  # the team wiki\n  - title: Wiki   # ours\n    url: https://wiki.example.com/?q={query}\n  # notes\n"
        );
        assert_eq!(saved, Saved::Edited);
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
    }

    #[test]
    fn turning_a_quick_section_off_removes_it_and_keeps_the_rest_of_the_file() {
        // Arrange
        let (_dir, store) = store();
        write(&store, "settings.yaml", HAND_WRITTEN_SETTINGS);
        let mut settings = store.load_settings().unwrap().unwrap();
        settings.quick_chat = None;

        // Act
        let saved = store.save_settings(&settings).unwrap();

        // Assert
        assert_eq!(saved, Saved::Edited);
        let text = store.read_settings_source().unwrap();
        assert!(
            text.starts_with("# my machine\nhotkey: alt+space   # the launcher\nwindow:\n  display: cursor\n"),
            "{text}"
        );
        assert!(!text.contains("quick_chat") && !text.contains("provider"), "{text}");
        assert_eq!(store.load_settings().unwrap(), Ok(settings));
    }

    #[test]
    fn changing_only_the_opacity_edits_that_line_and_keeps_comments() {
        // Arrange
        let (_dir, store) = store();
        write(
            &store,
            "settings.yaml",
            "# mine\nwindow:\n  display: cursor   # follow the pointer\n  opacity: 95\n",
        );
        let mut settings = store.load_settings().unwrap().unwrap();
        settings.opacity = 100;

        // Act
        let saved = store.save_settings(&settings).unwrap();

        // Assert
        assert_eq!(saved, Saved::Edited);
        assert_eq!(
            store.read_settings_source().unwrap(),
            "# mine\nwindow:\n  display: cursor   # follow the pointer\n  opacity: 100\n"
        );
    }

    #[test]
    fn settings_keys_missing_from_the_file_are_added_and_unchanged_settings_are_not_written() {
        // Arrange: the file only sets the hotkey; `window` is at its default.
        let (_dir, store) = store();
        write(&store, "settings.yaml", "hotkey: alt+space\n");
        let unchanged = store.load_settings().unwrap().unwrap();
        let mut moved = unchanged.clone();
        moved.display = Display::Primary;
        moved.terminal = Some(crate::launch::TerminalApp::WindowsTerminal);

        // Act
        let first = store.save_settings(&unchanged).unwrap();
        let second = store.save_settings(&moved).unwrap();

        // Assert
        assert_eq!(first, Saved::Unchanged);
        assert_eq!(second, Saved::Edited);
        assert_eq!(store.load_settings().unwrap(), Ok(moved));
        let text = store.read_settings_source().unwrap();
        assert!(text.starts_with("hotkey: alt+space\n"), "{text}");
        assert!(!text.contains("opacity"), "an unchanged opacity was written: {text}");
    }

    #[test]
    fn broken_settings_file_is_rewritten_and_raw_settings_are_validated() {
        // Arrange
        let (_dir, store) = store();
        write(&store, "settings.yaml", "window:\n  display: sideways\n");

        // Act
        let saved = store.save_settings(&Settings::default()).unwrap();
        let refused = store.save_settings_source("hotkey: [not, text]\n");
        let accepted = store.save_settings_source("# raw\nhotkey: ctrl+alt+k\n").unwrap();

        // Assert
        assert_eq!(saved, Saved::Rewritten);
        assert!(matches!(refused, Err(StoreError::Invalid(_))), "{refused:?}");
        assert_eq!(accepted.hotkey, "ctrl+alt+k");
        assert_eq!(store.read_settings_source().unwrap(), "# raw\nhotkey: ctrl+alt+k\n");
    }

    #[test]
    fn settings_file_is_read_and_its_problems_are_returned() {
        // Arrange
        let (_dir, store) = store();
        write(&store, "settings.yaml", "window:\n  display: primary\n");

        // Act
        let good = store.load_settings().unwrap();
        write(&store, "settings.yaml", "window:\n  display: sideways\n");
        let bad = store.load_settings().unwrap();

        // Assert
        assert_eq!(good.unwrap().display, Display::Primary);
        assert_eq!(bad.unwrap_err()[0].line, Some(2));
    }
}
