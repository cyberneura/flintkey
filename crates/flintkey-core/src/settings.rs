//! `settings.yaml`: the few settings that apply to the whole app.

use crate::chat::{self, Provider, QuickChat};
use crate::diagnostic::Diagnostic;
use crate::launch::TerminalApp;
use crate::modifier::Modifiers;
use crate::send::{self, SendTo};
use crate::translate::{self, KeySource, QuickTranslate, Translator};
use serde::Deserialize;
use serde_saphyr::Spanned;

pub const DEFAULT_HOTKEY: &str = "alt+space";
/// The launcher background is slightly see-through unless the settings say otherwise.
pub const DEFAULT_OPACITY: u8 = 95;
/// Below this the results become hard to read over a busy screen.
pub const MIN_OPACITY: u8 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Global shortcut that shows the launcher, e.g. `alt+space`.
    pub hotkey: String,
    pub display: Display,
    /// Opacity of the launcher background in percent, `MIN_OPACITY..=100`.
    pub opacity: u8,
    /// `None` uses the OS default terminal.
    pub terminal: Option<TerminalApp>,
    /// `None`: quick translation is off.
    pub quick_translate: Option<QuickTranslate>,
    /// `None`: quick chat is off.
    pub quick_chat: Option<QuickChat>,
    /// Where the launcher's text can be sent (see [`send`]). Not written: [`send::defaults`]. Empty: nowhere.
    pub send_to: Vec<SendTo>,
}

/// The screen the launcher window appears on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Display {
    /// The screen with the mouse pointer when the hotkey is pressed.
    #[default]
    Cursor,
    /// The main screen.
    Primary,
}

impl Display {
    pub const ALL: [Display; 2] = [Display::Cursor, Display::Primary];

    pub fn name(self) -> &'static str {
        match self {
            Display::Cursor => "cursor",
            Display::Primary => "primary",
        }
    }

    pub fn from_name(name: &str) -> Option<Display> {
        Display::ALL.into_iter().find(|display| display.name() == name)
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: DEFAULT_HOTKEY.to_string(),
            display: Display::default(),
            opacity: DEFAULT_OPACITY,
            terminal: None,
            quick_translate: None,
            quick_chat: None,
            send_to: send::defaults(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSettings {
    hotkey: Option<Spanned<String>>,
    window: Option<RawWindow>,
    terminal: Option<RawTerminal>,
    quick_translate: Option<Spanned<RawQuickTranslate>>,
    quick_chat: Option<Spanned<RawQuickChat>>,
    send_to: Option<Vec<Spanned<RawSendTo>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSendTo {
    title: Option<String>,
    url: Option<String>,
    run: Option<String>,
    spotlight: Option<bool>,
    modifier: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawQuickChat {
    modifier: Option<Spanned<String>>,
    provider: Option<Spanned<String>>,
    model: Option<Spanned<String>>,
    directory: Option<Spanned<String>>,
    inherit: Option<bool>,
    sandbox: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawQuickTranslate {
    modifier: Option<Spanned<String>>,
    languages: Option<Spanned<Vec<String>>>,
    provider: Option<Spanned<String>>,
    model: Option<Spanned<String>>,
    api_key: Option<Spanned<String>>,
    run: Option<Spanned<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWindow {
    display: Option<Spanned<String>>,
    opacity: Option<Spanned<i64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTerminal {
    app: Option<Spanned<String>>,
}

fn problem_at<T>(spanned: &Spanned<T>, message: String) -> Diagnostic {
    Diagnostic::at(spanned.referenced.line(), spanned.referenced.column(), message)
}

/// Reads `settings.yaml`. Missing keys take their defaults. An empty file is valid.
pub fn parse_settings(source: &str) -> Result<Settings, Vec<Diagnostic>> {
    let raw = match serde_saphyr::from_str::<Option<RawSettings>>(source) {
        Ok(Some(raw)) => raw,
        Ok(None) => return Ok(Settings::default()),
        Err(error) => return Err(vec![Diagnostic::from_yaml_error(&error)]),
    };
    let mut settings = Settings::default();
    let mut problems = Vec::new();

    if let Some(hotkey) = raw.hotkey {
        if hotkey.value.trim().is_empty() {
            problems.push(problem_at(&hotkey, "`hotkey` must not be empty".to_string()));
        } else {
            settings.hotkey = hotkey.value;
        }
    }
    let (display, opacity) = raw
        .window
        .map_or((None, None), |window| (window.display, window.opacity));
    if let Some(opacity) = opacity {
        match u8::try_from(opacity.value) {
            Ok(percent) if (MIN_OPACITY..=100).contains(&percent) => settings.opacity = percent,
            _ => problems.push(problem_at(
                &opacity,
                format!("`opacity` must be a percentage from {MIN_OPACITY} to 100"),
            )),
        }
    }
    if let Some(display) = display {
        match Display::from_name(&display.value) {
            Some(found) => settings.display = found,
            None => problems.push(problem_at(
                &display,
                format!("unknown display `{}` (expected one of: cursor, primary)", display.value),
            )),
        }
    }
    if let Some(app) = raw.terminal.and_then(|terminal| terminal.app) {
        match TerminalApp::from_name(&app.value) {
            Some(found) => settings.terminal = Some(found),
            None => {
                let names: Vec<&str> = TerminalApp::ALL.iter().map(|app| app.name()).collect();
                problems.push(problem_at(
                    &app,
                    format!(
                        "unknown terminal `{}` (expected one of: {})",
                        app.value,
                        names.join(", ")
                    ),
                ));
            }
        }
    }

    if let Some(raw) = raw.quick_translate {
        settings.quick_translate = quick_translate(raw, &mut problems);
    }
    if let Some(raw) = raw.quick_chat {
        let translate_modifier = settings.quick_translate.as_ref().map(|translate| translate.modifier);
        settings.quick_chat = quick_chat(raw, translate_modifier, &mut problems);
    }

    if let Some(raw) = raw.send_to {
        settings.send_to = send_to(raw, &settings, &mut problems);
    }

    if problems.is_empty() {
        Ok(settings)
    } else {
        Err(problems)
    }
}

/// The modifier keys of the quick features that are on, by the name of their setting: what a destination of
/// `send_to` must not overlap.
pub fn quick_modifiers(settings: &Settings) -> Vec<(&'static str, Modifiers)> {
    let translate = settings
        .quick_translate
        .as_ref()
        .map(|translate| ("quick_translate.modifier", translate.modifier));
    let chat = settings
        .quick_chat
        .as_ref()
        .map(|chat| ("quick_chat.modifier", chat.modifier));
    translate.into_iter().chain(chat).collect()
}

/// Problems are reported at the destination they are about.
fn send_to(raw: Vec<Spanned<RawSendTo>>, settings: &Settings, problems: &mut Vec<Diagnostic>) -> Vec<SendTo> {
    let before = problems.len();
    let mut destinations = Vec::new();
    let mut places = Vec::new();
    for entry in &raw {
        let written = send::Written {
            title: entry.value.title.as_deref().unwrap_or_default(),
            url: entry.value.url.as_deref(),
            run: entry.value.run.as_deref(),
            spotlight: entry.value.spotlight == Some(true),
            modifier: entry.value.modifier.as_deref(),
        };
        match SendTo::checked(&written) {
            Ok(destination) => {
                destinations.push(destination);
                places.push(entry);
            }
            Err(found) => problems.extend(
                found
                    .into_iter()
                    .map(|problem| problem_at(entry, format!("`send_to`: {problem}"))),
            ),
        }
    }
    // Only among destinations that are all readable: a conflict with one that is about to change says little.
    if problems.len() == before {
        for (index, conflict) in send::modifier_conflicts(&destinations, &quick_modifiers(settings)) {
            problems.push(problem_at(places[index], format!("`send_to`: {conflict}")));
        }
    }
    destinations
}

fn quick_translate(raw: Spanned<RawQuickTranslate>, problems: &mut Vec<Diagnostic>) -> Option<QuickTranslate> {
    let before = problems.len();
    let (line, column) = (raw.referenced.line(), raw.referenced.column());
    let section = raw.value;
    let modifier = match section.modifier {
        None => translate::DEFAULT_MODIFIER,
        Some(name) => Modifiers::parse(&name.value).unwrap_or_else(|problem| {
            problems.push(problem_at(&name, problem));
            translate::DEFAULT_MODIFIER
        }),
    };
    let languages = match section.languages {
        None => Some(translate::DEFAULT_LANGUAGES.map(str::to_string)),
        Some(list) => {
            let pair = translate::language_pair(&list.value);
            if pair.is_none() {
                problems.push(problem_at(
                    &list,
                    "`languages` must be two different languages".to_string(),
                ));
            }
            pair
        }
    };
    let provider = match section.provider {
        None => Translator::unwritten(section.api_key.is_some()),
        Some(name) => Translator::from_name(name.value.trim()).unwrap_or_else(|| {
            let names: Vec<&str> = Translator::ALL.iter().map(|translator| translator.name()).collect();
            problems.push(problem_at(
                &name,
                format!(
                    "unknown provider `{}` (expected one of: {})",
                    name.value,
                    names.join(", ")
                ),
            ));
            // One that needs no other key, so the unknown name is the only problem reported.
            Translator::Claude
        }),
    };
    let model = match section.model {
        None => provider.default_model().to_string(),
        Some(model) if model.value.trim().is_empty() => {
            problems.push(problem_at(&model, "`model` must not be empty".to_string()));
            String::new()
        }
        Some(model) => model.value.trim().to_string(),
    };
    // A key written for another provider is checked too: the key itself must never be in the file.
    let api_key = match section.api_key {
        None => {
            if provider == Translator::Anthropic {
                problems.push(Diagnostic::at(line, column, translate::NEEDS_API_KEY.to_string()));
            }
            None
        }
        Some(key) if KeySource::parse(&key.value).is_none() => {
            // Do not repeat the value: it may be the key itself.
            problems.push(problem_at(&key, format!("`api_key` {}", translate::API_KEY_FORMAT)));
            None
        }
        Some(key) => Some(key.value),
    };
    let run = match section.run {
        None => {
            if provider == Translator::Script {
                problems.push(Diagnostic::at(line, column, translate::NEEDS_RUN.to_string()));
            }
            None
        }
        Some(run) if run.value.trim().is_empty() => {
            problems.push(problem_at(&run, "`run` must not be empty".to_string()));
            None
        }
        Some(run) => Some(run.value),
    };
    (problems.len() == before).then(|| QuickTranslate {
        modifier,
        languages: languages.expect("checked above"),
        provider,
        model,
        api_key,
        run,
    })
}

/// Why quick chat and quick translation cannot both have these keys: one way of holding them would start both
/// ([`Modifiers::overlaps`]). `None` when they are apart.
pub fn modifier_conflict(chat: &Modifiers, translate: &Modifiers) -> Option<String> {
    if !chat.overlaps(translate) {
        return None;
    }
    Some(if chat == translate {
        format!(
            "`quick_chat.modifier` must differ from `quick_translate.modifier` (both are `{}`)",
            chat.name()
        )
    } else {
        format!(
            "`quick_chat.modifier` (`{}`) and `quick_translate.modifier` (`{}`) would both start with the same keys \
             held; give one of them another key or the other side",
            chat.name(),
            translate.name()
        )
    })
}

/// `translate_modifier`: the modifier of quick translation, when it is on. The two must not overlap.
fn quick_chat(
    raw: Spanned<RawQuickChat>,
    translate_modifier: Option<Modifiers>,
    problems: &mut Vec<Diagnostic>,
) -> Option<QuickChat> {
    let before = problems.len();
    let (line, column) = (raw.referenced.line(), raw.referenced.column());
    let section = raw.value;
    let modifier = match &section.modifier {
        None => chat::DEFAULT_MODIFIER,
        Some(name) => Modifiers::parse(&name.value).unwrap_or_else(|problem| {
            problems.push(problem_at(name, problem));
            chat::DEFAULT_MODIFIER
        }),
    };
    let conflict = translate_modifier
        .filter(|_| problems.len() == before)
        .and_then(|translate| modifier_conflict(&modifier, &translate));
    if let Some(message) = conflict {
        problems.push(match &section.modifier {
            Some(name) => problem_at(name, message),
            None => Diagnostic::at(line, column, message),
        });
    }
    let provider = match section.provider {
        None => Provider::Claude,
        Some(name) => Provider::from_name(name.value.trim()).unwrap_or_else(|| {
            let names: Vec<&str> = Provider::ALL.iter().map(|provider| provider.name()).collect();
            problems.push(problem_at(
                &name,
                format!(
                    "unknown provider `{}` (expected one of: {})",
                    name.value,
                    names.join(", ")
                ),
            ));
            Provider::Claude
        }),
    };
    let model = match section.model {
        None => provider.default_model().to_string(),
        Some(model) if model.value.trim().is_empty() => {
            problems.push(problem_at(&model, "`model` must not be empty".to_string()));
            String::new()
        }
        Some(model) => model.value.trim().to_string(),
    };
    let directory = match section.directory {
        None => None,
        Some(directory) if !chat::is_anchored(directory.value.trim()) => {
            problems.push(problem_at(
                &directory,
                "`directory` must be an absolute path or start with `~`".to_string(),
            ));
            None
        }
        Some(directory) => Some(directory.value.trim().to_string()),
    };
    (problems.len() == before).then(|| QuickChat {
        modifier,
        provider,
        model,
        directory,
        inherit: section.inherit.unwrap_or(false),
        sandbox: section.sandbox.unwrap_or(true),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_the_defaults() {
        for source in ["", "# nothing yet\n"] {
            // Act
            let settings = parse_settings(source).unwrap();

            // Assert
            assert_eq!(
                settings,
                Settings {
                    hotkey: "alt+space".into(),
                    display: Display::Cursor,
                    opacity: DEFAULT_OPACITY,
                    terminal: None,
                    quick_translate: None,
                    quick_chat: None,
                    send_to: crate::send::defaults(),
                }
            );
        }
    }

    #[test]
    fn every_key_is_read() {
        // Arrange
        let source =
            "hotkey: ctrl+shift+k\nwindow:\n  display: primary\n  opacity: 100\nterminal:\n  app: windows-terminal\n";

        // Act
        let settings = parse_settings(source).unwrap();

        // Assert
        assert_eq!(
            settings,
            Settings {
                hotkey: "ctrl+shift+k".into(),
                display: Display::Primary,
                opacity: 100,
                terminal: Some(TerminalApp::WindowsTerminal),
                quick_translate: None,
                quick_chat: None,
                send_to: crate::send::defaults(),
            }
        );
    }

    #[test]
    fn partial_file_keeps_the_other_defaults() {
        // Arrange
        let source = "window:\n  display: primary\n";

        // Act
        let settings = parse_settings(source).unwrap();

        // Assert
        assert_eq!(settings.display, Display::Primary);
        assert_eq!(settings.hotkey, DEFAULT_HOTKEY);
    }

    #[test]
    fn opacity_outside_the_range_is_reported() {
        for source in [
            "window:\n  opacity: 29\n",
            "window:\n  opacity: 101\n",
            "window:\n  opacity: -5\n",
        ] {
            // Act
            let problems: Vec<String> = parse_settings(source)
                .unwrap_err()
                .iter()
                .map(ToString::to_string)
                .collect();

            // Assert
            assert_eq!(
                problems,
                vec!["line 2, column 12: `opacity` must be a percentage from 30 to 100"],
                "{source}"
            );
        }
    }

    #[test]
    fn unknown_values_are_reported_with_their_lines() {
        // Arrange
        let source = "hotkey: ''\nwindow:\n  display: left\nterminal:\n  app: konsole\n";

        // Act
        let problems: Vec<String> = parse_settings(source)
            .unwrap_err()
            .iter()
            .map(ToString::to_string)
            .collect();

        // Assert
        assert_eq!(
            problems,
            [
                "line 1, column 9: `hotkey` must not be empty",
                "line 3, column 12: unknown display `left` (expected one of: cursor, primary)",
                "line 5, column 8: unknown terminal `konsole` (expected one of: terminal, astragal, windows-terminal)",
            ]
        );
    }

    #[test]
    fn unknown_key_is_rejected() {
        // Arrange
        let source = "hotkeys: alt+space\n";

        // Act
        let problems = parse_settings(source).unwrap_err();

        // Assert
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, Some(1));
    }

    #[test]
    fn quick_translate_is_off_unless_written_and_takes_defaults() {
        // Arrange
        let source = "quick_translate:\n  api_key: op://Private/Example/credential\n";

        // Act
        let settings = parse_settings(source).unwrap();

        // Assert
        assert_eq!(parse_settings("").unwrap().quick_translate, None);
        assert_eq!(
            settings.quick_translate,
            Some(QuickTranslate {
                modifier: translate::DEFAULT_MODIFIER,
                languages: ["ja".into(), "en".into()],
                provider: Translator::Anthropic,
                model: translate::DEFAULT_MODEL.into(),
                api_key: Some("op://Private/Example/credential".into()),
                run: None,
            })
        );
    }

    #[test]
    fn every_quick_translate_key_is_read() {
        // Arrange
        let source = "quick_translate:\n  modifier: cmd\n  languages: [en, fr]\n  model: claude-sonnet-5-5\n  api_key: env:ANTHROPIC_API_KEY\n";

        // Act
        let found = parse_settings(source).unwrap().quick_translate.unwrap();

        // Assert
        assert_eq!(found.modifier, Modifiers::parse("meta").unwrap());
        assert_eq!(found.languages, ["en".to_string(), "fr".to_string()]);
        assert_eq!(found.model, "claude-sonnet-5-5");
        assert_eq!(found.api_key.as_deref(), Some("env:ANTHROPIC_API_KEY"));
    }

    #[test]
    fn quick_translate_problems_are_reported_without_the_key() {
        // Arrange
        let source =
            "quick_translate:\n  modifier: fn\n  languages: [ja, Japanese]\n  model: ''\n  api_key: sk-secret-value\n";

        // Act
        let problems: Vec<String> = parse_settings(source)
            .unwrap_err()
            .iter()
            .map(ToString::to_string)
            .collect();

        // Assert
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(problems[0].contains("unknown modifier `fn`"));
        assert!(problems[1].contains("two different languages"));
        assert!(problems[2].contains("`model` must not be empty"));
        assert!(problems[3].contains("not the key itself"));
        assert!(problems.iter().all(|problem| !problem.contains("sk-secret-value")));
    }

    #[test]
    fn the_translator_follows_provider_and_without_it_whether_a_key_is_written() {
        // Arrange
        let translator = |section: &str| {
            let settings = parse_settings(&format!("quick_translate:\n{section}")).unwrap();
            let translate = settings.quick_translate.unwrap();
            (translate.provider, translate.model)
        };

        // Act / Assert: no key is needed unless the API is asked for.
        assert_eq!(
            translator("  modifier: alt\n"),
            (Translator::Claude, "claude-haiku-5-5".into())
        );
        assert_eq!(
            translator("  api_key: env:KEY\n"),
            (Translator::Anthropic, "claude-haiku-5-5".into())
        );
        assert_eq!(
            translator("  provider: codex\n"),
            (Translator::Codex, "gpt-6.2-sol".into())
        );
        assert_eq!(translator("  provider: fm\n"), (Translator::Fm, "system".into()));
        assert_eq!(
            translator("  provider: script\n  run: ~/bin/translate\n"),
            (Translator::Script, String::new())
        );
        // A key kept in the file while another provider is chosen does not bring the API back.
        assert_eq!(
            translator("  provider: claude\n  api_key: env:KEY\n  model: claude-sonnet-5-5\n"),
            (Translator::Claude, "claude-sonnet-5-5".into())
        );
        assert_eq!(
            parse_settings("quick_translate: {}\n")
                .unwrap()
                .quick_translate
                .unwrap()
                .provider,
            Translator::Claude
        );
    }

    #[test]
    fn what_a_translator_needs_and_a_key_written_out_are_reported() {
        // Arrange
        let problems = |section: &str| -> Vec<String> {
            parse_settings(&format!("quick_translate:\n{section}"))
                .unwrap_err()
                .iter()
                .map(ToString::to_string)
                .collect()
        };

        // Act / Assert
        assert_eq!(
            problems("  provider: anthropic\n"),
            [
                "line 2, column 3: `quick_translate` with `provider: anthropic` needs `api_key`: a 1Password reference (`op://vault/item/field`) or `env:NAME`"
            ]
        );
        assert_eq!(
            problems("  provider: script\n"),
            [
                "line 2, column 3: `quick_translate` with `provider: script` needs `run`: the shell command that translates"
            ]
        );
        assert_eq!(
            problems("  provider: script\n  run: ' '\n"),
            ["line 3, column 8: `run` must not be empty"]
        );
        assert_eq!(
            problems("  provider: google\n"),
            ["line 2, column 13: unknown provider `google` (expected one of: anthropic, claude, codex, fm, script)"]
        );
        // The key itself is refused whatever the provider, and never repeated.
        let written_out = problems("  provider: claude\n  api_key: sk-secret-value\n");
        assert_eq!(
            written_out,
            [
                "line 3, column 12: `api_key` must be a 1Password reference (`op://vault/item/field`) or `env:NAME`, not the key itself"
            ]
        );
    }

    #[test]
    fn quick_chat_is_off_unless_written_and_takes_defaults() {
        // Arrange
        let source = "quick_chat: {}\n";

        // Act
        let settings = parse_settings(source).unwrap();

        // Assert
        assert_eq!(parse_settings("").unwrap().quick_chat, None);
        assert_eq!(
            settings.quick_chat,
            Some(QuickChat {
                modifier: chat::DEFAULT_MODIFIER,
                provider: Provider::Claude,
                model: "claude-sonnet-5-5".into(),
                directory: None,
                inherit: false,
                sandbox: true,
            })
        );
    }

    #[test]
    fn every_quick_chat_key_is_read() {
        // Arrange
        let source = "quick_chat:\n  modifier: ctrl\n  provider: codex\n  model: gpt-custom\n  directory: ~/notes\n  inherit: true\n  sandbox: false\n";

        // Act
        let found = parse_settings(source).unwrap().quick_chat.unwrap();

        // Assert
        assert_eq!(
            found,
            QuickChat {
                modifier: Modifiers::parse("ctrl").unwrap(),
                provider: Provider::Codex,
                model: "gpt-custom".into(),
                directory: Some("~/notes".into()),
                inherit: true,
                sandbox: false,
            }
        );
    }

    #[test]
    fn the_default_model_follows_the_provider() {
        let found = parse_settings("quick_chat:\n  provider: codex\n")
            .unwrap()
            .quick_chat
            .unwrap();
        assert_eq!(found.model, "gpt-6.2-sol");
    }

    #[test]
    fn quick_chat_problems_are_reported_with_their_lines() {
        // Arrange
        let source = "quick_chat:\n  modifier: fn\n  provider: gemini\n  model: ''\n  directory: notes\n";

        // Act
        let problems: Vec<String> = parse_settings(source)
            .unwrap_err()
            .iter()
            .map(ToString::to_string)
            .collect();

        // Assert
        assert_eq!(
            problems,
            [
                "line 2, column 13: unknown modifier `fn` (expected `alt`, `ctrl`, `shift` or `meta`, each optionally with `left-` or `right-`, joined with `+`)",
                "line 3, column 13: unknown provider `gemini` (expected one of: claude, codex, fm)",
                "line 4, column 10: `model` must not be empty",
                "line 5, column 14: `directory` must be an absolute path or start with `~`",
            ]
        );
    }

    #[test]
    fn quick_chat_and_quick_translate_need_different_modifiers() {
        // Arrange
        let written = "quick_translate:\n  modifier: cmd\n  api_key: env:KEY\nquick_chat:\n  modifier: meta\n";
        let defaulted = "quick_translate:\n  modifier: meta\n  api_key: env:KEY\nquick_chat:\n  provider: claude\n";
        let differ = "quick_translate:\n  api_key: env:KEY\nquick_chat: {}\n";

        // Act
        let written = parse_settings(written).unwrap_err();
        let defaulted = parse_settings(defaulted).unwrap_err();

        // Assert
        assert_eq!(
            written[0].to_string(),
            "line 5, column 13: `quick_chat.modifier` must differ from `quick_translate.modifier` (both are `meta`)"
        );
        assert_eq!(defaulted.len(), 1);
        assert_eq!(defaulted[0].line, Some(5));
        assert!(parse_settings(differ).is_ok());
    }

    #[test]
    fn modifiers_may_be_several_keys_and_name_a_side() {
        // Arrange
        let source = "quick_translate:\n  modifier: right-option\n  api_key: env:KEY\nquick_chat:\n  modifier: cmd + shift\n  provider: fm\n";

        // Act
        let settings = parse_settings(source).unwrap();

        // Assert
        assert_eq!(settings.quick_translate.unwrap().modifier.name(), "right-alt");
        let chat = settings.quick_chat.unwrap();
        assert_eq!(chat.modifier.name(), "shift+meta");
        assert_eq!((chat.provider, chat.model.as_str()), (Provider::Fm, "system"));
    }

    #[test]
    fn modifiers_that_one_way_of_holding_the_keys_would_both_start_are_refused() {
        // Arrange: either Option overlaps the right one; the two sides of Option do not.
        let overlap = "quick_translate:\n  modifier: right-alt\n  api_key: env:KEY\nquick_chat:\n  modifier: alt\n";
        let apart = "quick_translate:\n  modifier: right-alt\n  api_key: env:KEY\nquick_chat:\n  modifier: left-alt\n";
        let more_keys = "quick_translate:\n  modifier: alt\n  api_key: env:KEY\nquick_chat:\n  modifier: alt+shift\n";

        // Act
        let problems = parse_settings(overlap).unwrap_err();

        // Assert
        assert_eq!(
            problems[0].to_string(),
            "line 5, column 13: `quick_chat.modifier` (`alt`) and `quick_translate.modifier` (`right-alt`) would both \
             start with the same keys held; give one of them another key or the other side"
        );
        assert!(parse_settings(apart).is_ok());
        assert!(parse_settings(more_keys).is_ok());
    }

    #[test]
    fn send_to_has_its_defaults_unless_written_and_an_empty_list_turns_it_off() {
        // Arrange
        let written = "send_to:\n  - title: Search the wiki\n    url: https://wiki.example.com/?q={query}\n    modifier: ctrl\n  - title: Note it\n    run: ~/bin/note {query}\n  - title: Spotlight\n    spotlight: true\n";

        // Act
        let defaults = parse_settings("hotkey: alt+space\n").unwrap().send_to;
        let off = parse_settings("send_to: []\n").unwrap().send_to;
        let own = parse_settings(written).unwrap().send_to;

        // Assert
        assert_eq!(defaults, send::defaults());
        assert_eq!(off, []);
        assert_eq!(
            own,
            [
                SendTo {
                    title: "Search the wiki".into(),
                    target: send::Target::Url("https://wiki.example.com/?q={query}".into()),
                    modifier: Some(Modifiers::parse("ctrl").unwrap()),
                },
                SendTo {
                    title: "Note it".into(),
                    target: send::Target::Run("~/bin/note {query}".into()),
                    modifier: None,
                },
                SendTo {
                    title: "Spotlight".into(),
                    target: send::Target::Spotlight,
                    modifier: None,
                },
            ]
        );
    }

    #[test]
    fn send_to_problems_are_reported_at_their_destination() {
        // Arrange: no title and no placeholder; two targets; an unknown key; keys that quick translation has.
        let broken = "send_to:\n  - url: https://example.com/\n  - title: Both\n    url: https://example.com/?q={query}\n    spotlight: true\n";
        let unknown = "send_to:\n  - title: A\n    link: https://example.com/?q={query}\n";
        let overlap = "quick_translate:\n  modifier: alt\nsend_to:\n  - title: A\n    url: https://example.com/?q={query}\n    modifier: right-alt\n";
        let problems = |source: &str| -> Vec<String> {
            parse_settings(source)
                .unwrap_err()
                .iter()
                .map(ToString::to_string)
                .collect()
        };

        // Act / Assert
        assert_eq!(
            problems(broken),
            [
                "line 2, column 5: `send_to`: `title` must not be empty",
                "line 2, column 5: `send_to`: `url` must contain `{query}`, where the typed text goes",
                "line 3, column 5: `send_to`: needs exactly one of `url`, `run` and `spotlight: true`",
            ]
        );
        assert_eq!(problems(unknown).len(), 1);
        assert_eq!(
            problems(overlap),
            [
                "line 4, column 5: `send_to`: the `modifier` of \"A\" (`right-alt`) would also start `quick_translate.modifier` (`alt`); give one of them another key or the other side"
            ]
        );
        let chat_overlap = "quick_chat:\n  provider: codex\nsend_to:\n  - title: A\n    url: https://example.com/?q={query}\n    modifier: cmd\n";
        assert_eq!(
            problems(chat_overlap),
            [
                "line 4, column 5: `send_to`: the `modifier` of \"A\" (`meta`) would also start `quick_chat.modifier` (`meta`); give one of them another key or the other side"
            ]
        );
        // The feature that has the keys is off: nothing to overlap.
        let chat_off = "send_to:\n  - title: A\n    url: https://example.com/?q={query}\n    modifier: cmd\n";
        assert!(parse_settings(chat_off).is_ok());
    }

    #[test]
    fn unknown_quick_chat_keys_are_rejected() {
        let problems = parse_settings("quick_chat:\n  folder: ~/notes\n").unwrap_err();
        assert_eq!(problems.len(), 1);
    }
}
