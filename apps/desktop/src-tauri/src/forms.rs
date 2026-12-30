//! The shapes the settings window edits, and their conversion to and from the core types (pure functions).
//!
//! The form keeps every field of every command type, so switching the type in the form does not lose
//! what was typed. Only the fields of the chosen type end up in the command.

use flintkey_core::chat::{self, Provider, QuickChat};
use flintkey_core::launch::TerminalApp;
use flintkey_core::modifier::Modifiers;
use flintkey_core::send::{self, SendTo, Target};
use flintkey_core::settings::{self, Display, Settings};
use flintkey_core::translate::{self, KeySource, QuickTranslate, Translator};
use flintkey_core::{Action, Command, Os, Output, Param};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsForm {
    pub hotkey: String,
    /// `cursor` / `primary`.
    pub display: String,
    /// Launcher background opacity in percent.
    pub opacity: u8,
    /// A terminal name, or `None` for the OS default.
    pub terminal: Option<String>,
    pub quick_translate: QuickTranslateForm,
    pub quick_chat: QuickChatForm,
    /// The destinations of `send_to`, in order.
    pub send_to: Vec<SendToForm>,
}

/// One destination of `send_to`. The address and the command are both kept, so switching the kind does not lose what
/// was typed; only the one of the chosen kind is saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendToForm {
    pub title: String,
    /// `url` / `run` / `spotlight`.
    pub kind: String,
    pub url: String,
    pub run: String,
    /// The keys that send to it with Enter, as the file writes them. Empty means none.
    pub modifier: String,
}

impl SendToForm {
    fn from_settings(destination: &SendTo) -> Self {
        let (kind, url, run) = match &destination.target {
            Target::Url(url) => ("url", url.clone(), String::new()),
            Target::Run(run) => ("run", String::new(), run.clone()),
            Target::Spotlight => ("spotlight", String::new(), String::new()),
        };
        Self {
            title: destination.title.clone(),
            kind: kind.to_string(),
            url,
            run,
            modifier: destination.modifier.map(|modifier| modifier.name()).unwrap_or_default(),
        }
    }

    /// What is allowed but likely a mistake in the destination as typed (see [`SendTo::warnings`]); nothing for
    /// one that cannot be saved yet.
    pub fn warnings(&self) -> Vec<String> {
        self.to_settings()
            .map(|destination| destination.warnings())
            .unwrap_or_default()
    }

    fn to_settings(&self) -> Result<SendTo, Vec<String>> {
        SendTo::checked(&send::Written {
            title: &self.title,
            url: (self.kind == "url").then_some(self.url.as_str()),
            run: (self.kind == "run").then_some(self.run.as_str()),
            spotlight: self.kind == "spotlight",
            modifier: Some(self.modifier.as_str()),
        })
    }
}

/// `quick_translate`. The file has no key for "off" (the section is absent), so the form keeps the fields while it
/// is off: turning it off and on again does not lose what was typed. They are saved only while it is on.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickTranslateForm {
    pub enabled: bool,
    /// The keys held with Enter, as the file writes them (`alt`, `shift+right-meta`).
    pub modifier: String,
    pub languages: [String; 2],
    /// `anthropic` / `claude` / `codex` / `fm` / `script`.
    pub provider: String,
    /// Empty for a script, which has none.
    pub model: String,
    /// Where the API key comes from (`op://…` or `env:NAME`). Empty means none; only `anthropic` needs one.
    pub api_key: String,
    /// The shell command of `script`. Empty means none.
    pub run: String,
}

/// `quick_chat`. Its fields are kept while it is off, like [`QuickTranslateForm`]'s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickChatForm {
    pub enabled: bool,
    /// The keys held with Enter, as the file writes them (`meta`, `ctrl+left-shift`).
    pub modifier: String,
    /// `claude` / `codex` / `fm`.
    pub provider: String,
    pub model: String,
    /// Empty means the default folder.
    pub directory: String,
    pub inherit: bool,
    pub sandbox: bool,
}

// Someone can type the key itself where its source belongs. The save refuses it; this keeps it out of any output
// of the form on the way there.
impl fmt::Debug for QuickTranslateForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuickTranslateForm")
            .field("enabled", &self.enabled)
            .field("modifier", &self.modifier)
            .field("languages", &self.languages)
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("api_key", &"<hidden>")
            .field("run", &self.run)
            .finish()
    }
}

/// Off, with what a section takes when its keys are not written.
impl Default for QuickTranslateForm {
    fn default() -> Self {
        Self {
            enabled: false,
            modifier: translate::DEFAULT_MODIFIER.name(),
            languages: translate::DEFAULT_LANGUAGES.map(str::to_string),
            provider: Translator::unwritten(false).name().to_string(),
            model: Translator::unwritten(false).default_model().to_string(),
            api_key: String::new(),
            run: String::new(),
        }
    }
}

/// Off, with what a section takes when its keys are not written.
impl Default for QuickChatForm {
    fn default() -> Self {
        Self {
            enabled: false,
            modifier: chat::DEFAULT_MODIFIER.name(),
            provider: Provider::Claude.name().to_string(),
            model: Provider::Claude.default_model().to_string(),
            directory: String::new(),
            inherit: false,
            sandbox: true,
        }
    }
}

fn modifier_named(name: &str, key: &str, problems: &mut Vec<String>) -> Option<Modifiers> {
    match Modifiers::parse(name) {
        Ok(found) => Some(found),
        Err(problem) => {
            problems.push(format!("`{key}`: {problem}"));
            None
        }
    }
}

/// A model name as the file would give it (trimmed), or a problem if nothing is typed.
fn model_named(model: &str, key: &str, problems: &mut Vec<String>) -> Option<String> {
    let model = model.trim();
    if model.is_empty() {
        problems.push(format!("`{key}` must not be empty"));
        return None;
    }
    Some(model.to_string())
}

impl QuickTranslateForm {
    fn from_settings(settings: Option<&QuickTranslate>) -> Self {
        match settings {
            None => Self::default(),
            Some(settings) => Self {
                enabled: true,
                modifier: settings.modifier.name(),
                languages: settings.languages.clone(),
                provider: settings.provider.name().to_string(),
                model: settings.model.clone(),
                api_key: settings.api_key.clone().unwrap_or_default(),
                run: settings.run.clone().unwrap_or_default(),
            },
        }
    }

    /// `None` while it is off, or when a field cannot be saved (then `problems` says why).
    fn to_settings(&self, problems: &mut Vec<String>) -> Option<QuickTranslate> {
        if !self.enabled {
            return None;
        }
        let modifier = modifier_named(&self.modifier, "quick_translate.modifier", problems);
        let languages = translate::language_pair(&self.languages);
        if languages.is_none() {
            problems.push("`quick_translate.languages` must be two different languages".into());
        }
        let provider = Translator::from_name(self.provider.trim());
        if provider.is_none() {
            problems.push(format!(
                "`quick_translate.provider`: unknown provider `{}`",
                self.provider
            ));
        }
        // A script has no model; what the field still holds from another provider is not asked for.
        let model = if provider == Some(Translator::Script) {
            Some(self.model.trim().to_string())
        } else {
            model_named(&self.model, "quick_translate.model", problems)
        };
        // A source typed for another provider is kept, and checked: the key itself must never reach the file.
        // As typed when it is a source: a file whose source has spaces around it is not rewritten for that.
        let api_key = if self.api_key.trim().is_empty() {
            ""
        } else {
            self.api_key.as_str()
        };
        let key_usable = api_key.is_empty() || KeySource::parse(api_key).is_some();
        if !key_usable {
            // The value is not repeated: it may be the key itself.
            problems.push(format!("`quick_translate.api_key` {}", translate::API_KEY_FORMAT));
        } else if api_key.is_empty() && provider == Some(Translator::Anthropic) {
            problems.push(translate::NEEDS_API_KEY.to_string());
        }
        let has_run = !self.run.trim().is_empty();
        if !has_run && provider == Some(Translator::Script) {
            problems.push(translate::NEEDS_RUN.to_string());
        }
        let provider = provider?;
        let complete = key_usable
            && (provider != Translator::Anthropic || !api_key.is_empty())
            && (provider != Translator::Script || has_run);
        complete.then_some(())?;
        Some(QuickTranslate {
            modifier: modifier?,
            languages: languages?,
            provider,
            model: model?,
            api_key: (!api_key.is_empty()).then(|| api_key.to_string()),
            run: has_run.then(|| self.run.clone()),
        })
    }
}

impl QuickChatForm {
    fn from_settings(settings: Option<&QuickChat>) -> Self {
        match settings {
            None => Self::default(),
            Some(settings) => Self {
                enabled: true,
                modifier: settings.modifier.name(),
                provider: settings.provider.name().to_string(),
                model: settings.model.clone(),
                directory: settings.directory.clone().unwrap_or_default(),
                inherit: settings.inherit,
                sandbox: settings.sandbox,
            },
        }
    }

    /// `None` while it is off, or when a field cannot be saved (then `problems` says why).
    fn to_settings(&self, problems: &mut Vec<String>) -> Option<QuickChat> {
        if !self.enabled {
            return None;
        }
        let modifier = modifier_named(&self.modifier, "quick_chat.modifier", problems);
        let provider = Provider::from_name(self.provider.trim());
        if provider.is_none() {
            problems.push(format!("`quick_chat.provider`: unknown provider `{}`", self.provider));
        }
        let model = model_named(&self.model, "quick_chat.model", problems);
        let directory = self.directory.trim();
        let anchored = directory.is_empty() || chat::is_anchored(directory);
        if !anchored {
            problems.push("`quick_chat.directory` must be an absolute path or start with `~`".into());
        }
        Some(QuickChat {
            modifier: modifier?,
            provider: provider?,
            model: model?,
            directory: anchored.then(|| Some(directory.to_string()).filter(|directory| !directory.is_empty()))?,
            inherit: self.inherit,
            sandbox: self.sandbox,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandForm {
    pub title: String,
    pub enabled: bool,
    pub keywords: Vec<String>,
    /// In order. A row whose name is blank is one being typed and is not saved.
    pub params: Vec<FormParam>,
    /// Empty means none. Kept as typed, newlines included.
    pub help: String,
    pub help_run: String,
    pub hotkey: String,
    /// `url` / `app` / `script` / `terminal`.
    pub kind: String,
    pub url: String,
    pub app: String,
    pub args: Vec<String>,
    pub run: String,
    pub cwd: String,
    /// Environment variables in the order shown. A list rather than a map so that a row being typed
    /// (empty or repeated name) survives until it is saved.
    pub env: Vec<(String, String)>,
    /// `show` / `copy`. Empty means the output is discarded.
    pub output: String,
    pub pin: bool,
    /// Empty means no icon of its own.
    pub icon: String,
    pub tags: Vec<String>,
    /// OS names. Empty means every OS.
    pub os: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormParam {
    pub name: String,
    pub required: bool,
    pub raw: bool,
}

impl Default for CommandForm {
    fn default() -> Self {
        Self {
            title: String::new(),
            enabled: true,
            keywords: Vec::new(),
            params: Vec::new(),
            help: String::new(),
            help_run: String::new(),
            hotkey: String::new(),
            kind: String::new(),
            url: String::new(),
            app: String::new(),
            args: Vec::new(),
            run: String::new(),
            cwd: String::new(),
            env: Vec::new(),
            output: String::new(),
            pin: false,
            icon: String::new(),
            tags: Vec::new(),
            os: Vec::new(),
        }
    }
}

impl SettingsForm {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            hotkey: settings.hotkey.clone(),
            display: settings.display.name().to_string(),
            opacity: settings.opacity,
            terminal: settings.terminal.map(|app| app.name().to_string()),
            quick_translate: QuickTranslateForm::from_settings(settings.quick_translate.as_ref()),
            quick_chat: QuickChatForm::from_settings(settings.quick_chat.as_ref()),
            send_to: settings.send_to.iter().map(SendToForm::from_settings).collect(),
        }
    }

    /// The settings the form describes, or every reason it cannot be saved. Text is trimmed where reading the
    /// file trims it, so a form that was only loaded gives back the settings it was loaded from.
    pub fn to_settings(&self) -> Result<Settings, Vec<String>> {
        let mut problems = Vec::new();
        let display = Display::from_name(&self.display);
        if display.is_none() {
            problems.push(format!("unknown display `{}`", self.display));
        }
        let terminal = match self.terminal.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(name) => {
                let found = TerminalApp::from_name(name);
                if found.is_none() {
                    problems.push(format!("unknown terminal `{name}`"));
                }
                found
            }
        };
        let quick_translate = self.quick_translate.to_settings(&mut problems);
        let quick_chat = self.quick_chat.to_settings(&mut problems);
        if let (Some(translate), Some(chat)) = (&quick_translate, &quick_chat)
            && let Some(conflict) = settings::modifier_conflict(&chat.modifier, &translate.modifier)
        {
            problems.push(conflict);
        }
        let mut send_to = Vec::new();
        for (index, destination) in self.send_to.iter().enumerate() {
            match destination.to_settings() {
                Ok(destination) => send_to.push(destination),
                // Named by its place and title: two may have the same problem, and a title may be the problem.
                Err(found) => {
                    problems.extend(found.into_iter().map(|problem| {
                        format!("`send_to` {} (\"{}\"): {problem}", index + 1, destination.title.trim())
                    }))
                }
            }
        }
        let Some(display) = display.filter(|_| problems.is_empty()) else {
            return Err(problems);
        };
        let settings = Settings {
            hotkey: self.hotkey.trim().to_string(),
            display,
            opacity: self.opacity,
            terminal,
            quick_translate,
            quick_chat,
            send_to,
        };
        let conflicts = send::modifier_conflicts(&settings.send_to, &settings::quick_modifiers(&settings));
        if conflicts.is_empty() {
            Ok(settings)
        } else {
            Err(conflicts
                .into_iter()
                .map(|(_, conflict)| format!("`send_to`: {conflict}"))
                .collect())
        }
    }
}

impl CommandForm {
    pub fn from_command(command: &Command) -> Self {
        let mut form = CommandForm {
            title: command.title.clone(),
            enabled: command.enabled,
            keywords: command.keywords.clone(),
            params: command
                .params
                .iter()
                .map(|param| FormParam {
                    name: param.name.clone(),
                    required: param.required,
                    raw: param.raw,
                })
                .collect(),
            help: command.help.clone().unwrap_or_default(),
            help_run: command.help_run.clone().unwrap_or_default(),
            hotkey: command.hotkey.clone().unwrap_or_default(),
            kind: command.action.type_name().to_string(),
            output: command
                .output
                .map(|output| output.name().to_string())
                .unwrap_or_default(),
            pin: command.pin,
            icon: command.icon.clone().unwrap_or_default(),
            tags: command.tags.clone(),
            os: command.os.iter().map(|os| os.name().to_string()).collect(),
            ..CommandForm::default()
        };
        match &command.action {
            Action::Url { url } => form.url = url.clone(),
            Action::App { app, args } => {
                form.app = app.clone();
                form.args = args.clone();
            }
            Action::Script { run, cwd, env } => {
                form.run = run.clone();
                form.cwd = cwd.clone().unwrap_or_default();
                form.env = env.iter().map(|(name, value)| (name.clone(), value.clone())).collect();
            }
            Action::Terminal { run, cwd } => {
                form.run = run.clone();
                form.cwd = cwd.clone().unwrap_or_default();
            }
        }
        form
    }

    /// The command the form describes. Rules the core checks (empty title, URL without a scheme, …) are left
    /// to the save, which reports them with the rest; only what cannot be expressed as a command is refused here.
    pub fn to_command(&self) -> Result<Command, String> {
        // Values are kept as typed: a path or URL may have meaningful spaces at either end, and trimming would change
        // a command the user did not edit. Only entries that are entirely blank count as "nothing typed".
        let optional = |value: &str| Some(value.to_string()).filter(|value| !value.trim().is_empty());
        let list = |items: &[String]| -> Vec<String> {
            items.iter().filter(|item| !item.trim().is_empty()).cloned().collect()
        };
        let action = match self.kind.as_str() {
            "url" => Action::Url { url: self.url.clone() },
            "app" => Action::App {
                app: self.app.clone(),
                // Arguments are kept exactly: an empty or repeated argument can be meaningful.
                args: self.args.clone(),
            },
            "script" => {
                let mut env = BTreeMap::new();
                for (name, value) in &self.env {
                    let name = name.trim();
                    if name.is_empty() && value.is_empty() {
                        continue;
                    }
                    if name.is_empty() {
                        return Err("an environment variable has no name".into());
                    }
                    if env.insert(name.to_string(), value.clone()).is_some() {
                        return Err(format!("the environment variable `{name}` is listed twice"));
                    }
                }
                Action::Script {
                    run: self.run.clone(),
                    cwd: optional(&self.cwd),
                    env,
                }
            }
            "terminal" => Action::Terminal {
                run: self.run.clone(),
                cwd: optional(&self.cwd),
            },
            other => return Err(format!("unknown type `{other}`")),
        };
        // Kept in the form when the type changes, like the fields of the other types, but only a script has it.
        let output = match (&action, self.output.as_str()) {
            (Action::Script { .. }, name) if !name.is_empty() => {
                Some(Output::from_name(name).ok_or_else(|| format!("unknown output `{name}`"))?)
            }
            _ => None,
        };
        let mut os = std::collections::BTreeSet::new();
        for name in &self.os {
            os.insert(Os::from_name(name).ok_or_else(|| format!("unknown os `{name}`"))?);
        }
        Ok(Command {
            title: self.title.clone(),
            enabled: self.enabled,
            keywords: list(&self.keywords),
            params: self
                .params
                .iter()
                .filter(|param| !param.name.trim().is_empty())
                .map(|param| Param {
                    name: param.name.trim().to_string(),
                    required: param.required,
                    raw: param.raw,
                })
                .collect(),
            help: optional(&self.help),
            help_run: optional(&self.help_run),
            hotkey: optional(&self.hotkey),
            pin: self.pin,
            icon: optional(&self.icon),
            tags: list(&self.tags),
            os,
            output,
            action,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flintkey_core::parse_command;

    #[test]
    fn every_command_type_survives_a_trip_through_the_form() {
        // Arrange
        let sources = [
            "title: Site\nkeyword: [s, site]\nhotkey: ctrl+alt+cmd+s\ntype: url\nurl: https://example.com\npin: true\ntags: [web]\n",
            "title: Editor\ntype: app\napp: Zed\nargs: [--new, ~/work]\nwhen:\n  os: [macos, linux]\n",
            "title: Deploy\ntype: script\nrun: |\n  fab deploy\ncwd: ~/blog\nenv:\n  A: op://Private/A/token\n  B: ''\noutput: show\n",
            "title: Logs\ntype: terminal\nrun: tail -f log\ncwd: /var/log\n",
            "title: Off\nenabled: false\ntype: url\nurl: https://example.com\n",
            "title: GitHub\nkeyword: gh\nparams:\n  - name: repo\n    required: true\n  - name: path\n    raw: true\ntype: url\nurl: https://github.com/x/{repo}/{path}\nhelp: |\n  Opens a repository.\n  Path is optional.\nhelp_run: gh repo list x\n",
        ];

        for source in sources {
            let command = parse_command(source).unwrap();

            // Act
            let back = CommandForm::from_command(&command).to_command();

            // Assert
            assert_eq!(back, Ok(command), "{source}");
        }
    }

    #[test]
    fn blank_entries_are_dropped_but_typed_values_are_kept_as_they_are() {
        // Arrange: a path with a meaningful trailing space must survive an unrelated save.
        let form = CommandForm {
            title: "Build".into(),
            keywords: vec!["b".into(), " ".into(), " build ".into()],
            hotkey: "  ".into(),
            kind: "script".into(),
            run: "make".into(),
            cwd: "/tmp/build ".into(),
            tags: vec!["".into(), "work".into()],
            url: "kept for when the type changes".into(),
            ..CommandForm::default()
        };

        // Act
        let command = form.to_command().unwrap();

        // Assert
        assert_eq!(command.keywords, ["b", " build "]);
        assert_eq!(command.hotkey, None);
        assert_eq!(command.tags, ["work"]);
        assert_eq!(
            command.action,
            Action::Script {
                run: "make".into(),
                cwd: Some("/tmp/build ".into()),
                env: BTreeMap::new()
            }
        );
    }

    #[test]
    fn arguments_keep_empty_and_repeated_entries() {
        // Arrange
        let form = CommandForm {
            title: "T".into(),
            kind: "app".into(),
            app: "Tool".into(),
            args: vec!["".into(), "-v".into(), "-v".into(), "--password".into(), "".into()],
            ..CommandForm::default()
        };

        // Act
        let command = form.to_command().unwrap();

        // Assert
        assert_eq!(
            command.action,
            Action::App {
                app: "Tool".into(),
                args: vec!["".into(), "-v".into(), "-v".into(), "--password".into(), "".into()]
            }
        );
    }

    #[test]
    fn environment_rows_need_distinct_names_but_an_empty_row_is_ignored() {
        // Arrange
        let form = |env: &[(&str, &str)]| CommandForm {
            title: "T".into(),
            kind: "script".into(),
            run: "x".into(),
            env: env.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
            ..CommandForm::default()
        };

        // Act
        let empty_row = form(&[("A", "1"), ("", "")]).to_command();
        let nameless = form(&[("", "1")]).to_command();
        let twice = form(&[("A", "1"), (" A", "2")]).to_command();

        // Assert
        assert!(empty_row.is_ok(), "{empty_row:?}");
        assert_eq!(nameless, Err("an environment variable has no name".into()));
        assert_eq!(twice, Err("the environment variable `A` is listed twice".into()));
    }

    #[test]
    fn settings_survive_a_trip_through_the_form_and_bad_names_are_refused() {
        // Arrange
        let settings = Settings {
            hotkey: "shift+ctrl+space".into(),
            display: Display::Primary,
            opacity: 100,
            terminal: Some(TerminalApp::Terminal),
            quick_translate: None,
            quick_chat: None,
            send_to: send::defaults(),
        };
        let mut bad = SettingsForm::from_settings(&settings);
        bad.display = "left".into();

        // Act
        let back = SettingsForm::from_settings(&settings).to_settings();

        // Assert
        assert_eq!(back, Ok(settings));
        assert_eq!(bad.to_settings(), Err(vec!["unknown display `left`".to_string()]));
        let default_terminal = SettingsForm {
            terminal: Some(String::new()),
            ..plain_form()
        };
        assert_eq!(default_terminal.to_settings().unwrap().terminal, None);
    }

    fn plain_form() -> SettingsForm {
        SettingsForm::from_settings(&Settings::default())
    }

    fn translate_on() -> QuickTranslateForm {
        QuickTranslateForm {
            enabled: true,
            provider: "anthropic".into(),
            api_key: "env:EXAMPLE_KEY".into(),
            ..QuickTranslateForm::default()
        }
    }

    fn chat_on() -> QuickChatForm {
        QuickChatForm {
            enabled: true,
            ..QuickChatForm::default()
        }
    }

    #[test]
    fn the_quick_sections_survive_a_trip_through_the_form_as_the_file_reads_them() {
        // Arrange: what the parser gives for sections with every key, with defaults only, and without the sections.
        let sources = [
            "quick_translate:\n  modifier: cmd\n  languages: [en, French]\n  model: example-model\n  api_key: op://Private/Example/credential\nquick_chat:\n  modifier: ctrl\n  provider: codex\n  model: example-chat-model\n  directory: ~/notes\n  inherit: true\n",
            "quick_translate:\n  api_key: env:EXAMPLE_KEY\nquick_chat: {}\n",
            "quick_translate: {}\n",
            "quick_translate:\n  provider: codex\n  api_key: env:EXAMPLE_KEY\n",
            "quick_translate:\n  provider: fm\n",
            "quick_translate:\n  provider: script\n  run: ~/bin/translate\n",
            "quick_translate:\n  provider: script\n  model: kept-as-written\n  run: |\n    tr a-z A-Z\n",
            "quick_chat:\n  provider: codex\n",
            "hotkey: alt+space\n",
        ];

        for source in sources {
            let settings = flintkey_core::settings::parse_settings(source).unwrap();

            // Act
            let back = SettingsForm::from_settings(&settings).to_settings();

            // Assert
            assert_eq!(back, Ok(settings), "{source}");
        }
    }

    #[test]
    fn a_section_that_is_off_is_not_saved_and_its_fields_are_not_read() {
        // Arrange: fields that could not be saved if the sections were on.
        let form = SettingsForm {
            quick_translate: QuickTranslateForm {
                enabled: false,
                modifier: "fn".into(),
                languages: ["ja".into(), "ja".into()],
                provider: "other".into(),
                model: String::new(),
                api_key: "sk-secret-value".into(),
                run: String::new(),
            },
            quick_chat: QuickChatForm {
                enabled: false,
                modifier: "fn".into(),
                provider: "other".into(),
                model: String::new(),
                directory: "notes".into(),
                inherit: true,
                sandbox: true,
            },
            ..plain_form()
        };

        // Act
        let settings = form.to_settings().unwrap();

        // Assert
        assert_eq!((settings.quick_translate, settings.quick_chat), (None, None));
    }

    #[test]
    fn turning_a_section_on_saves_what_its_fields_say() {
        // Arrange
        let form = SettingsForm {
            quick_translate: QuickTranslateForm {
                languages: [" en ".into(), "fr".into()],
                model: " example-model ".into(),
                ..translate_on()
            },
            quick_chat: QuickChatForm {
                directory: " ~/notes ".into(),
                ..chat_on()
            },
            ..plain_form()
        };
        let default_folder = SettingsForm {
            quick_chat: QuickChatForm {
                directory: "  ".into(),
                ..chat_on()
            },
            ..plain_form()
        };

        // Act
        let settings = form.to_settings().unwrap();
        let default_folder = default_folder.to_settings().unwrap();

        // Assert
        assert_eq!(
            settings.quick_translate,
            Some(QuickTranslate {
                modifier: translate::DEFAULT_MODIFIER,
                languages: ["en".into(), "fr".into()],
                provider: Translator::Anthropic,
                model: "example-model".into(),
                api_key: Some("env:EXAMPLE_KEY".into()),
                run: None,
            })
        );
        assert_eq!(
            settings.quick_chat,
            Some(QuickChat {
                modifier: chat::DEFAULT_MODIFIER,
                provider: Provider::Claude,
                model: "claude-sonnet-5-5".into(),
                directory: Some("~/notes".into()),
                inherit: false,
                sandbox: true,
            })
        );
        assert_eq!(default_folder.quick_chat.unwrap().directory, None);
    }

    #[test]
    fn every_problem_of_the_quick_sections_is_reported_and_the_key_is_never_repeated() {
        // Arrange
        let form = SettingsForm {
            quick_translate: QuickTranslateForm {
                enabled: true,
                modifier: "fn".into(),
                languages: ["ja".into(), "Japanese".into()],
                provider: "anthropic".into(),
                model: " ".into(),
                api_key: "sk-secret-value".into(),
                run: String::new(),
            },
            quick_chat: QuickChatForm {
                enabled: true,
                modifier: "hyper".into(),
                provider: "other".into(),
                model: String::new(),
                directory: "notes".into(),
                inherit: false,
                sandbox: true,
            },
            ..plain_form()
        };

        // Act
        let problems = form.to_settings().unwrap_err();

        // Assert
        assert_eq!(
            problems,
            [
                "`quick_translate.modifier`: unknown modifier `fn` (expected `alt`, `ctrl`, `shift` or `meta`, each optionally with `left-` or `right-`, joined with `+`)",
                "`quick_translate.languages` must be two different languages",
                "`quick_translate.model` must not be empty",
                "`quick_translate.api_key` must be a 1Password reference (`op://vault/item/field`) or `env:NAME`, not the key itself",
                "`quick_chat.modifier`: unknown modifier `hyper` (expected `alt`, `ctrl`, `shift` or `meta`, each optionally with `left-` or `right-`, joined with `+`)",
                "`quick_chat.provider`: unknown provider `other`",
                "`quick_chat.model` must not be empty",
                "`quick_chat.directory` must be an absolute path or start with `~`",
            ]
        );
        assert!(!format!("{form:?}").contains("sk-secret-value"));
    }

    #[test]
    fn destinations_survive_a_trip_through_the_form_and_only_the_chosen_kind_is_saved() {
        // Arrange: the defaults, a list of the user's own, and none.
        let sources = [
            "hotkey: alt+space\n",
            "send_to:\n  - title: Wiki\n    url: ' https://wiki.example.com/?q={query} '\n    modifier: right-ctrl\n  - title: Note\n    run: |\n      ~/bin/note {query}\n  - title: Spotlight\n    spotlight: true\n",
            "send_to: []\n",
        ];
        let mut switched = SettingsForm::from_settings(&Settings::default());
        // What was typed for the other kind stays in the form and is not saved.
        switched.send_to[0].kind = "run".into();
        switched.send_to[0].run = "open -a Notes {query}".into();

        // Act / Assert
        for source in sources {
            let settings = settings::parse_settings(source).unwrap();
            assert_eq!(
                SettingsForm::from_settings(&settings).to_settings(),
                Ok(settings),
                "{source}"
            );
        }
        let switched = switched.to_settings().unwrap();
        assert_eq!(switched.send_to[0].target, Target::Run("open -a Notes {query}".into()));
        assert_eq!(switched.send_to[1..], send::defaults()[1..]);
    }

    #[test]
    fn every_problem_of_the_destinations_is_reported_by_place_and_overlapping_keys_are_refused() {
        // Arrange
        let mut broken = SettingsForm::from_settings(&Settings::default());
        broken.send_to[0].title = " ".into();
        broken.send_to[1].url = "https://chatgpt.com/".into();
        broken.send_to[2].kind = "mail".into();
        let mut overlapping = SettingsForm {
            quick_translate: translate_on(),
            ..plain_form()
        };
        overlapping.send_to[0].modifier = "right-alt".into();
        overlapping.send_to[1].modifier = "ctrl".into();
        overlapping.send_to[3].modifier = "left-ctrl".into();
        let mut apart = overlapping.clone();
        apart.send_to[0].modifier = "alt+shift".into();
        apart.send_to[3].modifier = "meta".into();

        // Act / Assert
        assert_eq!(
            broken.to_settings(),
            Err(vec![
                "`send_to` 1 (\"\"): `title` must not be empty".to_string(),
                "`send_to` 2 (\"Send to ChatGPT\"): `url` must contain `{query}`, where the typed text goes"
                    .to_string(),
                "`send_to` 3 (\"Send to Claude\"): needs exactly one of `url`, `run` and `spotlight: true`".to_string(),
            ])
        );
        assert_eq!(
            overlapping.to_settings(),
            Err(vec![
                "`send_to`: the `modifier` of \"Search Google\" (`right-alt`) would also start `quick_translate.modifier` (`alt`); give one of them another key or the other side".to_string(),
                "`send_to`: the `modifier` of \"Send to Spotlight\" (`left-ctrl`) would also start \"Send to ChatGPT\" (`ctrl`); give one of them another key or the other side".to_string(),
            ])
        );
        assert!(apart.to_settings().is_ok());
        // Quick chat's keys are taken too, while it is on.
        let mut chat = SettingsForm {
            quick_chat: chat_on(),
            ..plain_form()
        };
        chat.send_to[2].modifier = "left-cmd".into();
        assert_eq!(
            chat.to_settings(),
            Err(vec![
                "`send_to`: the `modifier` of \"Send to Claude\" (`left-meta`) would also start `quick_chat.modifier` (`meta`); give one of them another key or the other side".to_string(),
            ])
        );
        chat.quick_chat.enabled = false;
        assert!(chat.to_settings().is_ok());
    }

    #[test]
    fn only_the_api_needs_a_key_and_only_a_script_needs_a_command() {
        // Arrange
        let with = |provider: &str, api_key: &str, run: &str| SettingsForm {
            quick_translate: QuickTranslateForm {
                enabled: true,
                provider: provider.into(),
                api_key: api_key.into(),
                run: run.into(),
                ..QuickTranslateForm::default()
            },
            ..plain_form()
        };
        let saved = |form: SettingsForm| form.to_settings().unwrap().quick_translate.unwrap();

        // Act
        let claude = saved(with("claude", "", ""));
        let key_kept = saved(with("codex", "env:EXAMPLE_KEY", ""));
        let script = saved(SettingsForm {
            quick_translate: QuickTranslateForm {
                // Left in the field from the provider chosen before.
                model: String::new(),
                ..with("script", "", "~/bin/translate --to en").quick_translate
            },
            ..plain_form()
        });
        let api_without_key = with("anthropic", "", "").to_settings();
        let script_without_command = with("script", "", "  ").to_settings();
        let key_written_out = with("fm", "sk-secret-value", "").to_settings();
        let unknown = with("google", "", "").to_settings();

        // Assert
        assert_eq!(
            (claude.provider, claude.api_key, claude.run),
            (Translator::Claude, None, None)
        );
        assert_eq!(
            (key_kept.provider, key_kept.api_key.as_deref()),
            (Translator::Codex, Some("env:EXAMPLE_KEY"))
        );
        assert_eq!(
            (script.provider, script.model.as_str(), script.run.as_deref()),
            (Translator::Script, "", Some("~/bin/translate --to en"))
        );
        assert_eq!(api_without_key, Err(vec![translate::NEEDS_API_KEY.to_string()]));
        assert_eq!(script_without_command, Err(vec![translate::NEEDS_RUN.to_string()]));
        assert_eq!(
            key_written_out,
            Err(vec![format!("`quick_translate.api_key` {}", translate::API_KEY_FORMAT)])
        );
        assert_eq!(
            unknown,
            Err(vec![
                "`quick_translate.provider`: unknown provider `google`".to_string()
            ])
        );
    }

    #[test]
    fn the_two_sections_need_different_modifiers_only_while_both_are_on() {
        // Arrange
        let both = |translate_enabled: bool| SettingsForm {
            quick_translate: QuickTranslateForm {
                enabled: translate_enabled,
                modifier: "cmd".into(),
                ..translate_on()
            },
            quick_chat: chat_on(),
            ..plain_form()
        };

        // Act
        let both_on = both(true).to_settings();
        let translate_off = both(false).to_settings();

        // Assert
        assert_eq!(
            both_on,
            Err(vec![
                "`quick_chat.modifier` must differ from `quick_translate.modifier` (both are `meta`)".to_string()
            ])
        );
        assert!(translate_off.is_ok(), "{translate_off:?}");
    }

    #[test]
    fn several_keys_and_sides_are_saved_and_overlapping_ones_are_refused() {
        // Arrange
        let with = |translate: &str, chat: &str| SettingsForm {
            quick_translate: QuickTranslateForm {
                modifier: translate.into(),
                ..translate_on()
            },
            quick_chat: QuickChatForm {
                modifier: chat.into(),
                ..chat_on()
            },
            ..plain_form()
        };

        // Act
        let apart = with("Right-Option", "cmd + shift").to_settings().unwrap();
        let overlapping = with("right-alt", "alt").to_settings();
        let none = with("", "meta").to_settings();

        // Assert
        assert_eq!(apart.quick_translate.unwrap().modifier.name(), "right-alt");
        assert_eq!(apart.quick_chat.unwrap().modifier.name(), "shift+meta");
        assert_eq!(
            overlapping,
            Err(vec![
                "`quick_chat.modifier` (`alt`) and `quick_translate.modifier` (`right-alt`) would both start with \
                 the same keys held; give one of them another key or the other side"
                    .to_string()
            ])
        );
        assert_eq!(
            none,
            Err(vec![
                "`quick_translate.modifier`: needs at least one key (`alt`, `ctrl`, `shift` or `meta`)".to_string()
            ])
        );
    }

    #[test]
    fn what_is_typed_as_the_source_of_the_key_never_appears_in_debug_output() {
        // Arrange: a key typed where the source belongs, alone and after the start of a reference.
        for typed in ["sk-secret-value", "op://sk-secret-value"] {
            let form = SettingsForm {
                quick_translate: QuickTranslateForm {
                    api_key: typed.into(),
                    ..translate_on()
                },
                ..plain_form()
            };

            // Act
            let (shown, saved) = (format!("{form:?}"), form.to_settings());

            // Assert
            assert!(!shown.contains("sk-secret-value"), "{shown}");
            assert!(saved.is_err(), "{typed} was accepted");
        }
    }
}
