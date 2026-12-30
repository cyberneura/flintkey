//! The command model and the rules a command file must follow.
//!
//! A command file is flat YAML with common keys (`title` `keyword` `params` `help` `help_run` `hotkey` `pin` `icon`
//! `tags` `when`) and per-`type` keys. It is read into a mirror struct whose fields are all `Option`, so every
//! rule violation is reported with its line number instead of stopping at serde's first error.

use crate::diagnostic::Diagnostic;
use serde::Deserialize;
use serde::de::{self, SeqAccess, Visitor};
use serde_saphyr::Spanned;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub title: String,
    /// A disabled command stays in its file but is not listed in the launcher and its hotkey is not registered.
    pub enabled: bool,
    /// Short words that rank this command first when typed exactly. In written order.
    pub keywords: Vec<String>,
    /// Values typed after the keyword, in order. Each is put where the action writes `{name}` ([`crate::params`]).
    pub params: Vec<Param>,
    /// Text shown below the launcher's input while this command's keyword is typed.
    pub help: Option<String>,
    /// A shell command whose output is shown as help, like `help`.
    pub help_run: Option<String>,
    /// Global shortcut that runs this command directly. The desktop app validates the format.
    pub hotkey: Option<String>,
    /// Pinned commands come first when the search field is empty.
    pub pin: bool,
    /// The icon shown in the launcher, as written: a path, a URL or the name of an icon in `icons.yaml`.
    /// Resolved by [`crate::icon::resolve`].
    pub icon: Option<String>,
    /// Labels for filtering and grouping in the settings UI. In written order. Not searched.
    pub tags: Vec<String>,
    /// The OSes this command appears on. Empty means all.
    pub os: BTreeSet<Os>,
    /// What is done with the output of a `script` command. `None`: it is discarded, and nobody waits for the script.
    /// Always `None` for the other types.
    pub output: Option<Output>,
    pub action: Action,
}

/// What is done with what a script printed, once it has ended (`output`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Shown in the launcher.
    Show,
    /// Copied to the clipboard.
    Copy,
}

impl Output {
    pub const ALL: [Output; 2] = [Output::Show, Output::Copy];

    pub fn name(self) -> &'static str {
        match self {
            Output::Show => "show",
            Output::Copy => "copy",
        }
    }

    pub fn from_name(name: &str) -> Option<Output> {
        Output::ALL.into_iter().find(|output| output.name() == name)
    }
}

/// One value the command takes after its keyword.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    /// A command whose required value is missing does not run.
    pub required: bool,
    /// The value is put in as typed: not quoted in `run`, not percent-encoded in `url`. In `run` the shell then splits
    /// it into words and reads `;`, `*` or `$(…)` in it, which is how several arguments are passed at once.
    pub raw: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Url {
        url: String,
    },
    App {
        app: String,
        args: Vec<String>,
    },
    Script {
        run: String,
        cwd: Option<String>,
        env: BTreeMap<String, String>,
    },
    Terminal {
        run: String,
        cwd: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Os {
    Macos,
    Windows,
    Linux,
}

impl Os {
    pub const ALL: [Os; 3] = [Os::Macos, Os::Windows, Os::Linux];

    pub fn name(self) -> &'static str {
        match self {
            Os::Macos => "macos",
            Os::Windows => "windows",
            Os::Linux => "linux",
        }
    }

    pub fn from_name(name: &str) -> Option<Os> {
        Os::ALL.into_iter().find(|os| os.name() == name)
    }

    /// The OS this binary was built for.
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

impl Action {
    pub fn type_name(&self) -> &'static str {
        match self {
            Action::Url { .. } => "url",
            Action::App { .. } => "app",
            Action::Script { .. } => "script",
            Action::Terminal { .. } => "terminal",
        }
    }
}

impl Command {
    pub fn applies_to(&self, os: Os) -> bool {
        self.os.is_empty() || self.os.contains(&os)
    }
}

const TYPE_NAMES: [&str; 4] = ["url", "app", "script", "terminal"];

/// Keys used only by certain `type`s, and the types that accept them.
pub(crate) const TYPE_KEYS: [(&str, &[&str]); 7] = [
    ("url", &["url"]),
    ("app", &["app"]),
    ("args", &["app"]),
    ("run", &["script", "terminal"]),
    ("cwd", &["script", "terminal"]),
    ("env", &["script"]),
    ("output", &["script"]),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCommand {
    title: Option<Spanned<String>>,
    keyword: Option<Spanned<OneOrMany>>,
    params: Option<Spanned<Vec<Spanned<RawParam>>>>,
    help: Option<Spanned<String>>,
    help_run: Option<Spanned<String>>,
    hotkey: Option<Spanned<String>>,
    icon: Option<Spanned<String>>,
    tags: Option<Spanned<OneOrMany>>,
    #[serde(rename = "type")]
    kind: Option<Spanned<String>>,
    url: Option<Spanned<String>>,
    app: Option<Spanned<String>>,
    args: Option<Spanned<Vec<String>>>,
    run: Option<Spanned<String>>,
    cwd: Option<Spanned<String>>,
    env: Option<Spanned<BTreeMap<String, String>>>,
    output: Option<Spanned<String>>,
    enabled: Option<Spanned<Flag>>,
    pin: Option<Spanned<Flag>>,
    when: Option<RawWhen>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawParam {
    name: Option<String>,
    required: Option<Flag>,
    raw: Option<Flag>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWhen {
    os: Option<Spanned<OneOrMany>>,
}

/// Accepts both `os: macos` and `os: [macos, windows]`.
///
/// One or many is decided by the shape of the value. Read that way, YAML 1.1 would turn `on` and `y`
/// into booleans, so [`parse_command`] reads with a setting that treats only YAML 1.2 booleans
/// (`true` / `false`) as booleans. Even so, `1.0` `+1` `true` arrive as numbers or booleans and lose
/// their written text (`1.0` becomes `1`). Then `typed` is set and the caller re-reads the text from the file.
struct OneOrMany {
    names: Vec<String>,
    typed: bool,
}

impl OneOrMany {
    fn typed(value: impl ToString) -> Self {
        Self {
            names: vec![value.to_string()],
            typed: true,
        }
    }
}

/// Recovers from the file text what was lost by reading the value by its shape.
fn as_written(value: Spanned<OneOrMany>, source: &str) -> Spanned<OneOrMany> {
    if !value.value.typed {
        return value;
    }
    let span = value.referenced.span();
    let written = span.byte_offset().zip(span.byte_len()).and_then(|(start, len)| {
        let start = usize::try_from(start).ok()?;
        let end = start.checked_add(usize::try_from(len).ok()?)?;
        source.get(start..end)
    });
    match written.map(str::trim) {
        Some(text) if !text.is_empty() => Spanned {
            value: OneOrMany {
                names: vec![text.to_string()],
                typed: false,
            },
            ..value
        },
        _ => value,
    }
}

impl<'de> Deserialize<'de> for OneOrMany {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OneOrManyVisitor;

        impl<'de> Visitor<'de> for OneOrManyVisitor {
            type Value = OneOrMany;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a name or a list of names")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<OneOrMany, E> {
                Ok(OneOrMany {
                    names: vec![value.to_string()],
                    typed: false,
                })
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<OneOrMany, E> {
                Ok(OneOrMany::typed(value))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<OneOrMany, E> {
                Ok(OneOrMany::typed(value))
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<OneOrMany, E> {
                Ok(OneOrMany::typed(value))
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<OneOrMany, E> {
                Ok(OneOrMany::typed(value))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<OneOrMany, A::Error> {
                let mut names = Vec::new();
                while let Some(name) = seq.next_element::<String>()? {
                    names.push(name);
                }
                Ok(OneOrMany { names, typed: false })
            }
        }

        deserializer.deserialize_any(OneOrManyVisitor)
    }
}

/// A boolean. Also accepts `yes` / `no` / `on` / `off` and `1` / `0` for people writing by hand.
///
/// Parsing recognizes only YAML 1.2 booleans, so other spellings arrive as strings.
/// A quoted `"true"` also arrives as a string.
struct Flag(bool);

impl<'de> Deserialize<'de> for Flag {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FlagVisitor;

        impl Visitor<'_> for FlagVisitor {
            type Value = Flag;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("true or false")
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Flag, E> {
                Ok(Flag(value))
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Flag, E> {
                match value {
                    1 => Ok(Flag(true)),
                    0 => Ok(Flag(false)),
                    _ => Err(E::invalid_value(de::Unexpected::Unsigned(value), &self)),
                }
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Flag, E> {
                match u64::try_from(value) {
                    Ok(value) => self.visit_u64(value),
                    Err(_) => Err(E::invalid_value(de::Unexpected::Signed(value), &self)),
                }
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Flag, E> {
                match value.to_ascii_lowercase().as_str() {
                    "true" | "yes" | "y" | "on" | "1" => Ok(Flag(true)),
                    "false" | "no" | "n" | "off" | "0" => Ok(Flag(false)),
                    _ => Err(E::invalid_value(de::Unexpected::Str(value), &self)),
                }
            }
        }

        deserializer.deserialize_any(FlagVisitor)
    }
}

fn position<T>(spanned: &Spanned<T>) -> (u64, u64) {
    (spanned.referenced.line(), spanned.referenced.column())
}

fn problem_at<T>(spanned: &Spanned<T>, message: impl Into<String>) -> Diagnostic {
    let (line, column) = position(spanned);
    Diagnostic::at(line, column, message)
}

/// Extracts a string value. Whitespace only is reported as a problem.
fn non_blank(key: &str, value: Option<Spanned<String>>, problems: &mut Vec<Diagnostic>) -> Option<String> {
    let value = value?;
    if value.value.trim().is_empty() {
        problems.push(problem_at(&value, format!("`{key}` must not be empty")));
        return None;
    }
    Some(value.value)
}

/// Extracts a list of strings. Whitespace-only values and duplicates are reported as problems.
fn non_blank_list(key: &str, value: Option<Spanned<OneOrMany>>, problems: &mut Vec<Diagnostic>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for item in &value.value.names {
        if item.trim().is_empty() {
            problems.push(problem_at(&value, format!("`{key}` must not be empty")));
        } else if out.contains(item) {
            problems.push(problem_at(&value, format!("`{key}` lists `{item}` twice")));
        } else {
            out.push(item.clone());
        }
    }
    out
}

/// A parameter name: what `{name}` refers to. Kept to characters that never appear next to braces in shell
/// syntax (`${a:-b}`, `{a,b}`), so ordinary script text is not taken for a placeholder.
pub(crate) fn is_param_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn read_params(params: Spanned<Vec<Spanned<RawParam>>>, problems: &mut Vec<Diagnostic>) -> Vec<Param> {
    let mut out: Vec<Param> = Vec::new();
    for item in params.value {
        let (line, column) = position(&item);
        let at = |message: String| Diagnostic::at(line, column, message);
        let raw = item.value;
        let Some(name) = raw.name else {
            problems.push(at("each parameter needs a `name`".into()));
            continue;
        };
        if !is_param_name(&name) {
            problems.push(at(format!(
                "parameter name `{name}` may only use letters, digits, `-` and `_`"
            )));
            continue;
        }
        if out.iter().any(|param| param.name == name) {
            problems.push(at(format!("`params` lists `{name}` twice")));
            continue;
        }
        let required = raw.required.is_some_and(|required| required.0);
        if required && let Some(optional) = out.iter().find(|param| !param.required) {
            problems.push(at(format!(
                "required parameter `{name}` comes after optional `{}`: values are typed in order",
                optional.name
            )));
        }
        out.push(Param {
            name,
            required,
            raw: raw.raw.is_some_and(|flag| flag.0),
        });
    }
    out
}

pub(crate) fn has_url_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// Parses one command file. Returns every rule violation found, not just the first.
pub fn parse_command(source: &str) -> Result<Command, Vec<Diagnostic>> {
    let mut options = serde_saphyr::Options::default();
    options.strict_booleans = true;
    let raw: RawCommand = match serde_saphyr::from_str_with_options::<Option<RawCommand>>(source, options) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            return Err(vec![Diagnostic::file(
                "the file is empty; a command needs at least `title` and `type`",
            )]);
        }
        Err(error) => return Err(vec![Diagnostic::from_yaml_error(&error)]),
    };
    let mut problems = Vec::new();

    if raw.title.is_none() {
        problems.push(Diagnostic::file("`title` is required"));
    }
    let title = non_blank("title", raw.title, &mut problems);
    let keywords = non_blank_list(
        "keyword",
        raw.keyword.map(|value| as_written(value, source)),
        &mut problems,
    );
    let hotkey_position = raw.hotkey.as_ref().map(position);
    let hotkey = non_blank("hotkey", raw.hotkey, &mut problems);
    let help = non_blank("help", raw.help, &mut problems);
    let help_run = non_blank("help_run", raw.help_run, &mut problems);
    let params_position = raw.params.as_ref().map(position);
    let params = raw
        .params
        .map(|params| read_params(params, &mut problems))
        .unwrap_or_default();
    let icon = non_blank("icon", raw.icon, &mut problems);
    let tags = non_blank_list("tags", raw.tags.map(|value| as_written(value, source)), &mut problems);

    let kind = match &raw.kind {
        None => {
            problems.push(Diagnostic::file(format!(
                "`type` is required (one of: {})",
                TYPE_NAMES.join(", ")
            )));
            None
        }
        Some(kind) if !TYPE_NAMES.contains(&kind.value.as_str()) => {
            problems.push(problem_at(
                kind,
                format!(
                    "unknown type `{}` (expected one of: {})",
                    kind.value,
                    TYPE_NAMES.join(", ")
                ),
            ));
            None
        }
        Some(kind) => Some(kind.value.as_str()),
    };

    if let Some(kind) = kind {
        let present: [(&str, Option<(u64, u64)>); 7] = [
            ("url", raw.url.as_ref().map(position)),
            ("app", raw.app.as_ref().map(position)),
            ("args", raw.args.as_ref().map(position)),
            ("run", raw.run.as_ref().map(position)),
            ("cwd", raw.cwd.as_ref().map(position)),
            ("env", raw.env.as_ref().map(position)),
            ("output", raw.output.as_ref().map(position)),
        ];
        for (key, at) in present {
            let Some((line, column)) = at else { continue };
            let accepted_by = TYPE_KEYS
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, types)| *types)
                .unwrap_or(&[]);
            if !accepted_by.contains(&kind) {
                problems.push(Diagnostic::at(
                    line,
                    column,
                    format!("`{key}` is not used by type `{kind}`"),
                ));
            }
        }
    }

    let kind_position = raw.kind.as_ref().map(position);
    let required = |key: &str, value: Option<Spanned<String>>, problems: &mut Vec<Diagnostic>| {
        if value.is_none() {
            let message = format!("type `{}` needs `{key}`", kind.unwrap_or_default());
            problems.push(match kind_position {
                Some((line, column)) => Diagnostic::at(line, column, message),
                None => Diagnostic::file(message),
            });
        }
        non_blank(key, value, problems)
    };

    let action = match kind {
        Some("url") => {
            let url_position = raw.url.as_ref().map(position);
            required("url", raw.url, &mut problems).and_then(|url| {
                if has_url_scheme(&url) {
                    return Some(Action::Url { url });
                }
                let (line, column) = url_position.unwrap_or((1, 1));
                problems.push(Diagnostic::at(
                    line,
                    column,
                    format!("`url` needs a scheme such as https:// (got `{url}`)"),
                ));
                None
            })
        }
        Some("app") => required("app", raw.app, &mut problems).map(|app| Action::App {
            app,
            args: raw.args.map(|args| args.value).unwrap_or_default(),
        }),
        Some("script") => {
            let env = raw.env.map(|env| {
                for name in env.value.keys() {
                    if name.is_empty() || name.contains('=') {
                        problems.push(problem_at(
                            &env,
                            format!("`{name}` is not a valid environment variable name"),
                        ));
                    }
                }
                env.value
            });
            let run = required("run", raw.run, &mut problems);
            let cwd = non_blank("cwd", raw.cwd, &mut problems);
            run.map(|run| Action::Script {
                run,
                cwd,
                env: env.unwrap_or_default(),
            })
        }
        Some("terminal") => {
            let run = required("run", raw.run, &mut problems);
            let cwd = non_blank("cwd", raw.cwd, &mut problems);
            run.map(|run| Action::Terminal { run, cwd })
        }
        _ => None,
    };

    let output = raw.output.and_then(|name| {
        let found = Output::from_name(&name.value);
        // With another type, the key itself is the problem reported above.
        if found.is_none() && kind == Some("script") {
            problems.push(problem_at(
                &name,
                format!("unknown output `{}` (expected one of: show, copy)", name.value),
            ));
        }
        found
    });

    let mut os = BTreeSet::new();
    if let Some(names) = raw.when.and_then(|when| when.os) {
        for name in &names.value.names {
            match Os::from_name(name) {
                Some(found) => {
                    os.insert(found);
                }
                None => problems.push(problem_at(
                    &names,
                    format!("unknown os `{name}` (expected one of: macos, windows, linux)"),
                )),
            }
        }
    }

    if let Some((line, column)) = params_position {
        if keywords.is_empty() && !params.is_empty() {
            problems.push(Diagnostic::at(
                line,
                column,
                "`params` needs a `keyword`: the values are typed after it",
            ));
        }
        if let Some(action) = &action {
            for param in &params {
                if !crate::params::uses(action, &param.name, &os) {
                    problems.push(Diagnostic::at(
                        line,
                        column,
                        format!(
                            "parameter `{}` is not used: write `{{{}}}` where its value goes",
                            param.name, param.name
                        ),
                    ));
                }
            }
        }
    }
    if let (Some((line, column)), Some(param)) = (hotkey_position, params.iter().find(|param| param.required)) {
        problems.push(Diagnostic::at(
            line,
            column,
            format!(
                "a command with a required parameter (`{}`) cannot have a `hotkey`: the hotkey has no way to type it",
                param.name
            ),
        ));
    }

    match (title, action) {
        (Some(title), Some(action)) if problems.is_empty() => Ok(Command {
            title,
            enabled: raw.enabled.is_none_or(|enabled| enabled.value.0),
            keywords,
            params,
            help,
            help_run,
            hotkey,
            pin: raw.pin.is_some_and(|pin| pin.value.0),
            icon,
            tags,
            os,
            output: output.filter(|_| matches!(action, Action::Script { .. })),
            action,
        }),
        _ => {
            problems.sort_by_key(|problem| (problem.line.unwrap_or(0), problem.column.unwrap_or(0)));
            Err(problems)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(source: &str) -> Vec<String> {
        parse_command(source)
            .expect_err("expected problems")
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn script_command_with_every_field_is_read() {
        // Arrange
        let source = "\
# Deploy the blog
title: Deploy blog   # shown in the list
keyword: [deploy, blog]
hotkey: ctrl+alt+cmd+d
type: script
run: fab deploy
cwd: ~/workspace/blog
env:
  GITHUB_TOKEN: op://Private/GitHub/token
  STAGE: prod
pin: true
tags: [blog, 公開]
when:
  os: [windows, macos]
";

        // Act
        let command = parse_command(source).unwrap();

        // Assert
        assert_eq!(
            command,
            Command {
                title: "Deploy blog".into(),
                enabled: true,
                keywords: vec!["deploy".into(), "blog".into()],
                params: Vec::new(),
                help: None,
                help_run: None,
                hotkey: Some("ctrl+alt+cmd+d".into()),
                pin: true,
                icon: None,
                tags: vec!["blog".into(), "公開".into()],
                os: [Os::Macos, Os::Windows].into(),
                output: None,
                action: Action::Script {
                    run: "fab deploy".into(),
                    cwd: Some("~/workspace/blog".into()),
                    env: BTreeMap::from([
                        ("GITHUB_TOKEN".to_string(), "op://Private/GitHub/token".to_string()),
                        ("STAGE".to_string(), "prod".to_string()),
                    ]),
                },
            }
        );
    }

    #[test]
    fn minimal_commands_of_each_type_are_read() {
        // Arrange
        let cases = [
            (
                "title: A\ntype: url\nurl: https://example.com/?a=1&b=2\n",
                Action::Url {
                    url: "https://example.com/?a=1&b=2".into(),
                },
            ),
            (
                "title: A\ntype: url\nurl: claude://code/new\n",
                Action::Url {
                    url: "claude://code/new".into(),
                },
            ),
            (
                "title: A\ntype: app\napp: Slack\n",
                Action::App {
                    app: "Slack".into(),
                    args: vec![],
                },
            ),
            (
                "title: A\ntype: app\napp: /Applications/Foo.app\nargs: [--flag, value]\n",
                Action::App {
                    app: "/Applications/Foo.app".into(),
                    args: vec!["--flag".into(), "value".into()],
                },
            ),
            (
                "title: A\ntype: terminal\nrun: ssh host\n",
                Action::Terminal {
                    run: "ssh host".into(),
                    cwd: None,
                },
            ),
        ];

        for (source, expected) in cases {
            // Act
            let command = parse_command(source).unwrap();

            // Assert
            assert_eq!(command.action, expected, "source: {source}");
            assert!(!command.pin);
            assert!(command.os.is_empty());
            assert!(command.keywords.is_empty());
            assert_eq!(command.hotkey, None);
            assert!(command.tags.is_empty());
        }
    }

    #[test]
    fn single_os_name_is_accepted_without_a_list() {
        // Arrange
        let source = "title: A\ntype: url\nurl: https://example.com\nwhen:\n  os: macos\n";

        // Act
        let command = parse_command(source).unwrap();

        // Assert
        assert_eq!(command.os, [Os::Macos].into());
        assert!(command.applies_to(Os::Macos));
        assert!(!command.applies_to(Os::Windows));
    }

    #[test]
    fn output_is_read_for_scripts_only() {
        // Arrange
        let script = |line: &str| format!("title: A\ntype: script\nrun: date\n{line}");

        // Act + Assert
        let output = |line: &str| parse_command(&script(line)).unwrap().output;
        assert_eq!(output(""), None);
        assert_eq!(output("output: show\n"), Some(Output::Show));
        assert_eq!(output("output: copy\n"), Some(Output::Copy));
        assert_eq!(
            messages(&script("output: Copy\n")),
            ["line 4, column 9: unknown output `Copy` (expected one of: show, copy)"]
        );
        for rest in ["type: terminal\nrun: date\n", "type: url\nurl: https://example.com\n"] {
            let kind = &rest[6..rest.find('\n').unwrap()];
            for value in ["copy", "nonsense"] {
                assert_eq!(
                    messages(&format!("title: A\n{rest}output: {value}\n")),
                    [format!("line 4, column 9: `output` is not used by type `{kind}`")]
                );
            }
        }
    }

    #[test]
    fn command_without_when_applies_everywhere() {
        // Arrange
        let command = parse_command("title: A\ntype: url\nurl: https://example.com\n").unwrap();

        // Act + Assert
        assert!(Os::ALL.into_iter().all(|os| command.applies_to(os)));
    }

    #[test]
    fn words_that_yaml_1_1_treats_as_booleans_stay_text() {
        // Arrange: words people write by hand meaning a string.
        let source = "title: no\nkeyword: on\ntype: script\nrun: yes\n";

        // Act
        let command = parse_command(source).unwrap();

        // Assert
        assert_eq!(command.title, "no");
        assert_eq!(command.keywords, ["on"]);
        assert_eq!(
            command.action,
            Action::Script {
                run: "yes".into(),
                cwd: None,
                env: BTreeMap::new()
            }
        );
    }

    #[test]
    fn keyword_aliases_and_tags_keep_their_order_and_stay_text() {
        // Arrange: even for keys read by shape, words that YAML 1.1 makes booleans or numbers stay strings.
        let source = "title: A\nkeyword: [today, on, y, 1, 'no']\ntype: url\nurl: https://example.com\ntags: off\n";

        // Act
        let command = parse_command(source).unwrap();

        // Assert
        assert_eq!(command.keywords, ["today", "on", "y", "1", "no"]);
        assert_eq!(command.tags, ["off"]);
    }

    #[test]
    fn single_words_that_yaml_1_1_treats_as_booleans_or_numbers_stay_text() {
        for word in [
            "on", "off", "y", "n", "yes", "true", "False", "1", "1.5", "1.0", "+1", "007", "0x1F", "1e3",
        ] {
            // Arrange
            let source = format!("title: A\nkeyword: {word}\ntype: url\nurl: https://example.com\ntags: {word}\n");

            // Act
            let command = parse_command(&source).unwrap();

            // Assert
            assert_eq!(command.keywords, [word], "keyword {word}");
            assert_eq!(command.tags, [word], "tag {word}");
        }
    }

    #[test]
    fn commands_are_enabled_unless_enabled_is_false_or_zero() {
        for (line, expected) in [
            ("", true),
            ("enabled: true\n", true),
            ("enabled: 1\n", true),
            ("enabled: yes\n", true),
            ("enabled: false\n", false),
            ("enabled: 0\n", false),
            ("enabled: '0'\n", false),
            ("enabled: off\n", false),
        ] {
            // Arrange
            let source = format!("title: A\n{line}type: url\nurl: https://example.com\n");

            // Act
            let command = parse_command(&source).unwrap();

            // Assert
            assert_eq!(command.enabled, expected, "{line:?}");
        }
    }

    #[test]
    fn other_numbers_are_not_a_valid_enabled() {
        for value in ["2", "-1", "maybe"] {
            // Arrange
            let source = format!("title: A\nenabled: {value}\ntype: url\nurl: https://example.com\n");

            // Act
            let problems = parse_command(&source).unwrap_err();

            // Assert
            assert_eq!(problems[0].line, Some(2), "{value}");
        }
    }

    #[test]
    fn pin_accepts_the_yes_and_no_spellings() {
        for (word, expected) in [
            ("true", true),
            ("\"true\"", true),
            ("Yes", true),
            ("on", true),
            ("y", true),
            ("false", false),
            ("'false'", false),
            ("no", false),
            ("OFF", false),
        ] {
            // Arrange
            let source = format!("title: A\ntype: url\nurl: https://example.com\npin: {word}\n");

            // Act
            let command = parse_command(&source).unwrap();

            // Assert
            assert_eq!(command.pin, expected, "pin: {word}");
        }
    }

    #[test]
    fn blank_and_repeated_keywords_and_tags_are_rejected() {
        // Arrange
        let source = "title: A\nkeyword: [a, '', a]\nhotkey: ' '\ntype: url\nurl: https://example.com\ntags: [x, x]\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            [
                "line 2, column 10: `keyword` must not be empty",
                "line 2, column 10: `keyword` lists `a` twice",
                "line 3, column 9: `hotkey` must not be empty",
                "line 6, column 7: `tags` lists `x` twice",
            ]
        );
    }

    #[test]
    fn hotkey_is_kept_as_written() {
        // Arrange
        let source = "title: A\nhotkey: Ctrl+Alt+Cmd+C\ntype: app\napp: Slack\n";

        // Act
        let command = parse_command(source).unwrap();

        // Assert
        assert_eq!(command.hotkey.as_deref(), Some("Ctrl+Alt+Cmd+C"));
    }

    #[test]
    fn missing_title_and_type_are_both_reported() {
        // Arrange
        let source = "keyword: x\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            [
                "`title` is required",
                "`type` is required (one of: url, app, script, terminal)"
            ]
        );
    }

    #[test]
    fn unknown_type_points_at_its_line() {
        // Arrange
        let source = "title: A\ntype: scirpt\nrun: x\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            ["line 2, column 7: unknown type `scirpt` (expected one of: url, app, script, terminal)"]
        );
    }

    #[test]
    fn missing_key_of_the_type_points_at_the_type_line() {
        // Arrange
        let source = "title: A\n\ntype: script\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(found, ["line 3, column 7: type `script` needs `run`"]);
    }

    #[test]
    fn key_of_another_type_points_at_that_key() {
        // Arrange
        let source = "title: A\ntype: url\nurl: https://example.com\ncwd: ~/x\nenv:\n  A: b\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            [
                "line 4, column 6: `cwd` is not used by type `url`",
                "line 6, column 3: `env` is not used by type `url`"
            ]
        );
    }

    #[test]
    fn url_without_scheme_is_rejected() {
        // Arrange: without a scheme, the OS treats it as a file path.
        let source = "title: A\ntype: url\nurl: example.com/page\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            ["line 3, column 6: `url` needs a scheme such as https:// (got `example.com/page`)"]
        );
    }

    #[test]
    fn blank_values_are_rejected() {
        // Arrange
        let source = "title: '  '\nkeyword: ''\ntype: script\nrun: ''\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            [
                "line 1, column 8: `title` must not be empty",
                "line 2, column 10: `keyword` must not be empty",
                "line 4, column 6: `run` must not be empty",
            ]
        );
    }

    #[test]
    fn blank_working_directory_is_reported_even_when_run_is_missing() {
        for kind in ["script", "terminal"] {
            // Arrange
            let source = format!("title: A\ntype: {kind}\ncwd: ''\n");

            // Act
            let found = messages(&source);

            // Assert
            assert_eq!(
                found,
                [
                    format!("line 2, column 7: type `{kind}` needs `run`"),
                    "line 3, column 6: `cwd` must not be empty".to_string()
                ]
            );
        }
    }

    #[test]
    fn unknown_key_is_rejected_with_its_line() {
        // Arrange
        let source = "title: A\ntype: url\nurl: https://example.com\nkeywrod: x\n";

        // Act
        let problems = parse_command(source).unwrap_err();

        // Assert
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, Some(4));
        assert!(problems[0].message.contains("keywrod"), "{}", problems[0].message);
    }

    #[test]
    fn wrong_value_type_is_rejected_with_its_line() {
        // Arrange
        let source = "title: A\ntype: url\nurl: https://example.com\npin: maybe\n";

        // Act
        let problems = parse_command(source).unwrap_err();

        // Assert
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, Some(4));
    }

    #[test]
    fn yes_and_no_are_booleans_only_where_a_boolean_is_expected() {
        // Arrange: the reader interprets by the target type, so `yes` is a boolean for `pin`
        // and a string for `title`.
        let source = "title: yes\ntype: url\nurl: https://example.com\npin: yes\n";

        // Act
        let command = parse_command(source).unwrap();

        // Assert
        assert!(command.pin);
        assert_eq!(command.title, "yes");
    }

    #[test]
    fn unknown_os_is_rejected() {
        // Arrange
        let source = "title: A\ntype: url\nurl: https://example.com\nwhen:\n  os: [macos, beos]\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            ["line 5, column 7: unknown os `beos` (expected one of: macos, windows, linux)"]
        );
    }

    #[test]
    fn invalid_environment_variable_name_is_rejected() {
        // Arrange
        let source = "title: A\ntype: script\nrun: x\nenv:\n  A=B: c\n";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            ["line 5, column 3: `A=B` is not a valid environment variable name"]
        );
    }

    #[test]
    fn empty_and_comment_only_files_are_reported_as_empty() {
        for source in ["", "\n", "# only a comment\n"] {
            // Act
            let found = messages(source);

            // Assert
            assert_eq!(
                found,
                ["the file is empty; a command needs at least `title` and `type`"],
                "source: {source:?}"
            );
        }
    }

    #[test]
    fn broken_yaml_is_reported_with_a_line() {
        // Arrange
        let source = "title: A\ntype: [url\n";

        // Act
        let problems = parse_command(source).unwrap_err();

        // Assert
        assert_eq!(problems.len(), 1);
        assert!(problems[0].line.is_some());
    }

    #[test]
    fn params_and_help_are_read() {
        // Arrange
        let source = "\
title: GitHub
keyword: github
params:
  - name: repo-name
    required: yes
  - name: path
help: |
  Opens a repository.
  Without a name, the organization.
help_run: gh repo list example
type: url
url: https://github.com/example/{repo-name}/{path}
";

        // Act
        let command = parse_command(source).unwrap();

        // Assert
        assert_eq!(
            command.params,
            [
                Param {
                    name: "repo-name".into(),
                    required: true,
                    raw: false,
                },
                Param {
                    name: "path".into(),
                    required: false,
                    raw: false,
                }
            ]
        );
        assert_eq!(
            command.help.as_deref(),
            Some("Opens a repository.\nWithout a name, the organization.\n")
        );
        assert_eq!(command.help_run.as_deref(), Some("gh repo list example"));
    }

    #[test]
    fn param_rules_are_checked() {
        // Arrange
        let source = "\
title: A
keyword: a
params:
  - name: q
  - name: q
  - name: has space
  - required: true
  - name: must
    required: true
  - name: unused
type: script
run: echo {q} {must} ${unused}
";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            [
                "line 4, column 3: parameter `unused` is not used: write `{unused}` where its value goes",
                "line 5, column 5: `params` lists `q` twice",
                "line 6, column 5: parameter name `has space` may only use letters, digits, `-` and `_`",
                "line 7, column 5: each parameter needs a `name`",
                "line 8, column 5: required parameter `must` comes after optional `q`: values are typed in order",
            ]
        );
    }

    #[test]
    fn params_need_a_keyword_and_a_required_one_rules_out_a_hotkey() {
        // Arrange
        let source = "\
title: A
hotkey: ctrl+alt+a
params:
  - name: q
    required: true
type: url
url: https://example.com/?q={q}
";

        // Act
        let found = messages(source);

        // Assert
        assert_eq!(
            found,
            [
                "line 2, column 9: a command with a required parameter (`q`) cannot have a `hotkey`: the hotkey has no way to type it",
                "line 4, column 3: `params` needs a `keyword`: the values are typed after it",
            ]
        );
    }

    #[test]
    fn an_optional_parameter_allows_a_hotkey() {
        // Arrange
        let source = "\
title: A
keyword: a
hotkey: ctrl+alt+a
params:
  - name: q
type: url
url: https://example.com/?q={q}
";

        // Act
        let command = parse_command(source);

        // Assert
        assert!(command.is_ok(), "{command:?}");
    }
}
