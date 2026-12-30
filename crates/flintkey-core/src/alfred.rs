//! Converts Alfred workflows into Flintkey commands.
//!
//! An Alfred workflow is a graph of lines from triggers (keywords, hotkeys) to actions (open URL, script, ...).
//! A Flintkey command is "one trigger (keyword and hotkey) -> one action", so only what fits that shape
//! is converted; the rest is returned with a reason.
//!
//! The input is `info.plist` converted to JSON (`plutil -convert json`). No files are read here.

use crate::command::{Action, Command, Os, Param};
use crate::hotkey::mac_key_name;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

/// One workflow.
#[derive(Debug, Clone, PartialEq)]
pub struct Workflow {
    pub name: String,
    pub disabled: bool,
    objects: Vec<Object>,
    /// Trigger uid -> uids it connects to without a modifier key.
    connections: HashMap<String, Vec<String>>,
    /// Uids that have connections used only when run with a modifier key held.
    alternatives: HashSet<String>,
    /// Whether the workflow has variables (including ones defined in its configuration). They would no longer reach scripts.
    has_variables: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Object {
    uid: String,
    /// The type without `alfred.workflow.` (`input.keyword`, `action.openurl`, ...).
    kind: String,
    config: Value,
}

/// A converted command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub id: String,
    pub command: Command,
    /// Where it came from (`<workflow name>: <keyword or hotkey>`).
    pub origin: String,
    /// Converted, but worth checking.
    pub warnings: Vec<String>,
}

/// A trigger that was not converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    /// Where it is (`<workflow name>: <keyword or hotkey>`).
    pub origin: String,
    pub reason: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Conversion {
    pub commands: Vec<Imported>,
    pub skipped: Vec<Skipped>,
}

impl Workflow {
    /// Reads `info.plist` converted to JSON.
    pub fn from_json(info: &Value) -> Result<Workflow, String> {
        let name = text(info, "name").ok_or("the workflow has no name")?.to_string();
        let objects = info
            .get("objects")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|object| {
                Some(Object {
                    uid: text(object, "uid")?.to_string(),
                    kind: text(object, "type")?.trim_start_matches("alfred.workflow.").to_string(),
                    config: object.get("config").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        let mut connections: HashMap<String, Vec<String>> = HashMap::new();
        let mut alternatives = HashSet::new();
        for (from, links) in info.get("connections").and_then(Value::as_object).into_iter().flatten() {
            for link in links.as_array().map(Vec::as_slice).unwrap_or_default() {
                let Some(to) = text(link, "destinationuid") else {
                    continue;
                };
                if link.get("modifiers").and_then(Value::as_u64).unwrap_or(0) == 0 {
                    connections.entry(from.clone()).or_default().push(to.to_string());
                } else {
                    alternatives.insert(from.clone());
                }
            }
        }
        Ok(Workflow {
            name,
            disabled: info.get("disabled").and_then(Value::as_bool).unwrap_or(false),
            objects,
            connections,
            alternatives,
            has_variables: ["variables", "userconfigurationconfig"].iter().any(|key| {
                info.get(*key).is_some_and(|value| {
                    value.as_object().is_some_and(|map| !map.is_empty())
                        || value.as_array().is_some_and(|list| !list.is_empty())
                })
            }),
        })
    }

    fn object(&self, uid: &str) -> Option<&Object> {
        self.objects.iter().find(|object| object.uid == uid)
    }

    fn targets(&self, uid: &str) -> Vec<&Object> {
        self.connections
            .get(uid)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|to| self.object(to))
            .collect()
    }
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn config_text<'a>(object: &'a Object, key: &str) -> &'a str {
    text(&object.config, key).unwrap_or_default()
}

/// The kind of trigger.
enum Trigger {
    Keyword {
        keywords: Vec<String>,
        title: String,
        argument: Argument,
    },
    Hotkey(String),
}

/// What a keyword takes after it (`argumenttype`). It becomes the `query` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Argument {
    Required,
    Optional,
    None,
}

/// The name of the parameter Alfred's `{query}` and a script's argument become.
const QUERY: &str = "query";

/// One item mid-conversion. Its id is not decided yet.
struct Draft {
    workflow: usize,
    target: String,
    trigger_label: String,
    keywords: Vec<String>,
    title: Option<String>,
    hotkey: Option<String>,
    params: Vec<Param>,
    action: Action,
    macos_only: bool,
    warnings: Vec<String>,
}

/// Converts workflows into commands. Results are ordered by workflow name, and ids are the same on every run.
pub fn convert(workflows: &[Workflow]) -> Conversion {
    let mut order: Vec<usize> = (0..workflows.len()).collect();
    order.sort_by(|&a, &b| workflows[a].name.cmp(&workflows[b].name));

    let mut conversion = Conversion::default();
    let mut drafts = Vec::new();
    for index in order {
        let workflow = &workflows[index];
        if workflow.disabled {
            conversion.skipped.push(Skipped {
                origin: workflow.name.clone(),
                reason: "the workflow is disabled".into(),
            });
            continue;
        }
        for object in &workflow.objects {
            let origin = |label: &str| format!("{}: {label}", workflow.name);
            let (trigger, label) = match read_trigger(object) {
                Ok(Some(found)) => found,
                Ok(None) => continue,
                Err((label, reason)) => {
                    conversion.skipped.push(Skipped {
                        origin: origin(&label),
                        reason,
                    });
                    continue;
                }
            };
            let skip = |reason: String| Skipped {
                origin: origin(&label),
                reason,
            };
            let targets = workflow.targets(&object.uid);
            let target = match targets.as_slice() {
                [] => {
                    conversion.skipped.push(skip("it is not connected to an action".into()));
                    continue;
                }
                [one] => *one,
                many => {
                    conversion.skipped.push(skip(format!(
                        "it runs {} actions; a Flintkey command runs one",
                        many.len()
                    )));
                    continue;
                }
            };
            if !workflow.targets(&target.uid).is_empty() {
                conversion.skipped.push(skip(format!(
                    "its `{}` passes the result on to further steps",
                    target.kind
                )));
                continue;
            }
            let argument = match &trigger {
                Trigger::Keyword { argument, .. } => *argument,
                // A hotkey has nothing typed to pass.
                Trigger::Hotkey(_) => Argument::None,
            };
            let converted = match convert_action(target, argument) {
                Ok(converted) => converted,
                Err(reason) => {
                    conversion.skipped.push(skip(reason));
                    continue;
                }
            };
            let mut warnings = converted.warnings;
            if workflow.has_variables && matches!(converted.action, Action::Script { .. } | Action::Terminal { .. }) {
                warnings.push("the workflow defines variables, which the script will not receive".into());
            }
            if workflow.alternatives.contains(&object.uid) {
                warnings.push("the variants run with a modifier key held were not imported".into());
            }
            let (keywords, title, hotkey) = match trigger {
                Trigger::Keyword { keywords, title, .. } => (keywords, Some(title), None),
                Trigger::Hotkey(hotkey) => (Vec::new(), None, Some(hotkey)),
            };
            let params = if converted.query {
                vec![Param {
                    name: QUERY.into(),
                    required: argument == Argument::Required,
                    raw: false,
                }]
            } else {
                Vec::new()
            };
            drafts.push(Draft {
                workflow: index,
                target: target.uid.clone(),
                trigger_label: label,
                keywords,
                title,
                hotkey,
                params,
                action: converted.action,
                macos_only: converted.macos_only,
                warnings,
            });
        }
    }

    let drafts = merge_hotkeys_into_keywords(drafts);
    let mut taken = HashSet::new();
    for draft in drafts {
        let workflow = &workflows[draft.workflow];
        let base = draft
            .keywords
            .first()
            .cloned()
            .or_else(|| app_name(&draft.action))
            .or_else(|| draft.hotkey.as_ref().map(|hotkey| format!("hotkey {hotkey}")))
            .unwrap_or_else(|| "alfred".into());
        let id = unique_id(&base, &mut taken);
        let title = draft
            .title
            .or_else(|| app_name(&draft.action))
            .unwrap_or_else(|| format!("{} {}", workflow.name, draft.hotkey.clone().unwrap_or_default()));
        conversion.commands.push(Imported {
            id,
            command: Command {
                title,
                enabled: true,
                keywords: draft.keywords,
                params: draft.params,
                help: None,
                help_run: None,
                hotkey: draft.hotkey,
                pin: false,
                icon: None,
                tags: vec![workflow.name.clone()],
                os: if draft.macos_only {
                    [Os::Macos].into()
                } else {
                    [].into()
                },
                output: None,
                action: draft.action,
            },
            origin: format!("{}: {}", workflow.name, draft.trigger_label),
            warnings: draft.warnings,
        });
    }
    conversion
}

/// One keyword and one hotkey connected to the same action become one command.
/// Other combinations stay separate commands (there is no way to pick which keyword gets the hotkey).
fn merge_hotkeys_into_keywords(drafts: Vec<Draft>) -> Vec<Draft> {
    let mut by_target: BTreeMap<(usize, String), (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (index, draft) in drafts.iter().enumerate() {
        let entry = by_target.entry((draft.workflow, draft.target.clone())).or_default();
        if draft.hotkey.is_some() {
            entry.1.push(index);
        } else {
            entry.0.push(index);
        }
    }
    let mut absorbed: HashMap<usize, usize> = HashMap::new();
    for (keywords, hotkeys) in by_target.values() {
        // A hotkey cannot type a required value, so such a keyword keeps its hotkey apart.
        if let ([keyword], [hotkey]) = (keywords.as_slice(), hotkeys.as_slice())
            && !drafts[*keyword].params.iter().any(|param| param.required)
        {
            absorbed.insert(*hotkey, *keyword);
        }
    }
    let mut hotkeys_for: HashMap<usize, (String, String)> = HashMap::new();
    for (&hotkey, &keyword) in &absorbed {
        let draft = &drafts[hotkey];
        hotkeys_for.insert(
            keyword,
            (draft.hotkey.clone().unwrap_or_default(), draft.trigger_label.clone()),
        );
    }
    drafts
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !absorbed.contains_key(index))
        .map(|(index, mut draft)| {
            if let Some((hotkey, label)) = hotkeys_for.remove(&index) {
                draft.hotkey = Some(hotkey);
                draft.trigger_label = format!("{} + {label}", draft.trigger_label);
            }
            draft
        })
        .collect()
}

/// Reads a trigger. `Ok(None)` if it is not a trigger. A trigger that cannot be converted is `Err((label, reason))`.
fn read_trigger(object: &Object) -> Result<Option<(Trigger, String)>, (String, String)> {
    match object.kind.as_str() {
        "input.keyword" => {
            let raw = config_text(object, "keyword");
            let mut keywords: Vec<String> = Vec::new();
            for keyword in raw.split("||").map(str::trim).filter(|keyword| !keyword.is_empty()) {
                if !keywords.iter().any(|known| known == keyword) {
                    keywords.push(keyword.to_string());
                }
            }
            let label = format!("keyword `{raw}`");
            let Some(first) = keywords.first() else {
                return Err((label, "the keyword is empty".into()));
            };
            let title = match config_text(object, "text").trim() {
                "" => first.clone(),
                text => text.to_string(),
            };
            let argument = match object.config.get("argumenttype").and_then(Value::as_u64) {
                Some(1) => Argument::Optional,
                Some(2) => Argument::None,
                // 0, and Alfred's default when the key is missing.
                _ => Argument::Required,
            };
            Ok(Some((
                Trigger::Keyword {
                    keywords,
                    title,
                    argument,
                },
                label,
            )))
        }
        "trigger.hotkey" => {
            let label = format!("hotkey `{}`", config_text(object, "hotstring"));
            let hotkey = read_hotkey(&object.config).map_err(|reason| (label.clone(), reason))?;
            Ok(Some((Trigger::Hotkey(hotkey.clone()), format!("hotkey `{hotkey}`"))))
        }
        kind if kind.starts_with("input.") || kind.starts_with("trigger.") => {
            Err((format!("`{kind}`"), format!("Flintkey has no trigger like `{kind}`")))
        }
        _ => Ok(None),
    }
}

const SHIFT: u64 = 0x2_0000;
const CONTROL: u64 = 0x4_0000;
const OPTION: u64 = 0x8_0000;
const COMMAND: u64 = 0x10_0000;

/// Converts an Alfred hotkey (macOS modifier flags and virtual key code) to Flintkey's format.
fn read_hotkey(config: &Value) -> Result<String, String> {
    let modifiers = config.get("hotmod").and_then(Value::as_u64).unwrap_or(0);
    let code = config.get("hotkey").and_then(Value::as_i64).unwrap_or(-1);
    if config.get("modsmode").and_then(Value::as_u64).unwrap_or(0) != 0 {
        return Err("it fires on a modifier key alone, which Flintkey cannot register".into());
    }
    if modifiers & !(SHIFT | CONTROL | OPTION | COMMAND) != 0 {
        return Err(format!(
            "it uses modifier flags {modifiers:#x}, which Flintkey cannot express"
        ));
    }
    if modifiers == 0 {
        return Err("it has no modifier key".into());
    }
    let related = config
        .get("relatedApps")
        .and_then(Value::as_array)
        .is_some_and(|apps| !apps.is_empty());
    if related && config.get("relatedAppsMode").and_then(Value::as_u64).unwrap_or(0) != 0 {
        return Err("it is limited to particular applications, which Flintkey hotkeys cannot be".into());
    }
    let key = mac_key_name(code).ok_or_else(|| format!("key code {code} has no name in Flintkey"))?;
    let mut parts: Vec<&str> = Vec::new();
    for (flag, name) in [(CONTROL, "ctrl"), (OPTION, "alt"), (SHIFT, "shift"), (COMMAND, "cmd")] {
        if modifiers & flag != 0 {
            parts.push(name);
        }
    }
    parts.push(key);
    Ok(parts.join("+"))
}

/// Key names the importer may write. The desktop app checks that all of them can be registered.
pub fn key_names() -> impl Iterator<Item = &'static str> {
    (0..=127).filter_map(mac_key_name)
}

struct Converted {
    action: Action,
    /// The action has `{query}` in it, filled by the `query` parameter.
    query: bool,
    macos_only: bool,
    warnings: Vec<String>,
}

fn convert_action(object: &Object, argument: Argument) -> Result<Converted, String> {
    let script = |run: String| Action::Script {
        run,
        cwd: None,
        env: BTreeMap::new(),
    };
    let mac = |action: Action| Converted {
        action,
        query: false,
        macos_only: true,
        warnings: Vec::new(),
    };
    let converted = match object.kind.as_str() {
        "action.openurl" => {
            let url = config_text(object, "url").trim();
            let query = takes_query(url, argument)?;
            let browser = config_text(object, "browser").trim();
            if !browser.is_empty() {
                if query {
                    return Err("it opens a URL with `{query}` in a chosen browser, which is not converted".into());
                }
                mac(script(format!("open -b {} {}", shell_word(browser), shell_word(url))))
            } else if crate::command::has_url_scheme(url) {
                Converted {
                    action: Action::Url { url: url.to_string() },
                    query,
                    macos_only: false,
                    warnings: Vec::new(),
                }
            } else {
                // Do not show the URL itself; it may contain a token.
                return Err("the URL has no scheme such as https://".into());
            }
        }
        "action.launchfiles" => match object.config.get("paths").and_then(Value::as_array).map(Vec::as_slice) {
            Some([path]) => {
                let path = path.as_str().unwrap_or_default().trim();
                if path.is_empty() {
                    return Err("it opens an empty path".into());
                }
                // `type: app` launches with `open -a`, so it cannot open anything but apps (folders, documents).
                if path.trim_end_matches('/').ends_with(".app") {
                    let mut converted = mac(Action::App {
                        app: path.to_string(),
                        args: Vec::new(),
                    });
                    if object.config.get("toggle").and_then(Value::as_bool) == Some(true) {
                        converted.warnings.push(
                            "Alfred hid the app when it was already in front; Flintkey only brings it to the front"
                                .into(),
                        );
                    }
                    converted
                } else {
                    mac(script(format!("open {}", shell_path(path))))
                }
            }
            Some(paths) if paths.len() > 1 => {
                return Err(format!(
                    "it opens {} files at once; a Flintkey command opens one",
                    paths.len()
                ));
            }
            _ => return Err("it opens no file".into()),
        },
        "action.openfile" => {
            let path = config_text(object, "sourcefile").trim();
            if path.is_empty() {
                return Err("it opens the file passed in, which Flintkey cannot pass".into());
            }
            refuse_in_path(path)?;
            let with = config_text(object, "openwith").trim();
            let run = if with.is_empty() {
                format!("open {}", shell_path(path))
            } else {
                format!("open -a {} {}", shell_path(with), shell_path(path))
            };
            mac(script(run))
        }
        "action.script" => {
            if !config_text(object, "scriptfile").is_empty() {
                return Err("it runs a script file inside the workflow folder".into());
            }
            let source = config_text(object, "script");
            // 1: Alfred passes the input as the script's first argument. Otherwise it writes it into the text.
            let as_argument = object.config.get("scriptargtype").and_then(Value::as_u64) == Some(1);
            let query = reads_argument(source, argument, as_argument)?;
            let language = object.config.get("type").and_then(Value::as_u64).unwrap_or(u64::MAX);
            let run = match language {
                // zsh. Flintkey runs scripts in the user's login shell, so say zsh explicitly for it to
                // work for users of other shells too.
                5 | 11 => heredoc("/bin/zsh", source, query),
                0 => heredoc("/bin/bash", source, query),
                6 => heredoc("osascript", source, query),
                7 => heredoc("osascript -l JavaScript", source, query),
                other => return Err(format!("scripts of language #{other} are not converted")),
            };
            let mut converted = mac(script(run));
            converted.query = query;
            converted.warnings = secret_warnings(source);
            converted
        }
        "action.applescript" => {
            let source = config_text(object, "applescript");
            reads_argument(source, Argument::None, false)?;
            // Alfred has this action's code written as an `on alfred_script(q)` handler and calls it itself.
            // osascript only defines the handler without calling it, so add the call, with the typed text when the
            // keyword takes some.
            let handler = source.to_lowercase().contains("on alfred_script(");
            let query = handler && argument != Argument::None;
            let body = if query {
                format!(
                    "{}\non run argv\nif (count of argv) > 0 then\nalfred_script(item 1 of argv)\nelse\nalfred_script(\"\")\nend if\nend run\n",
                    source.trim_end()
                )
            } else if handler {
                format!("{}\nalfred_script(\"\")\n", source.trim_end())
            } else {
                source.to_string()
            };
            let mut converted = mac(script(heredoc("osascript", &body, query)));
            converted.query = query;
            converted.warnings = secret_warnings(source);
            converted
        }
        "action.terminalcommand" => {
            let source = config_text(object, "script");
            if source.trim().is_empty() {
                return Err("the terminal command is empty".into());
            }
            let query = takes_query(source, argument)?;
            for marker in ARGUMENT_MARKERS {
                if source.contains(marker) {
                    return Err(format!("the command reads `{marker}`, which Alfred does not set here"));
                }
            }
            let mut converted = mac(Action::Terminal {
                run: source.to_string(),
                cwd: None,
            });
            converted.query = query;
            converted.warnings = secret_warnings(source);
            converted
        }
        "action.browseinterminal" => {
            let path = config_text(object, "path").trim();
            if path.is_empty() {
                return Err("it browses the path passed in, which Flintkey cannot pass".into());
            }
            refuse_in_path(path)?;
            mac(Action::Terminal {
                run: format!("cd {}", shell_path(path)),
                cwd: None,
            })
        }
        kind => return Err(format!("Flintkey has no action like `{kind}`")),
    };
    Ok(converted)
}

/// How a script reads the argument Alfred passes.
const ARGUMENT_MARKERS: [&str; 5] = ["$1", "${1", "$@", "\"$*\"", "argv"];

/// Alfred's placeholders in `text`. `{query}` is the typed text; any other (`{clipboard}`, `{var:x}`) has no
/// equivalent and is refused. Passed as is, a literal `{clipboard}` would be opened.
fn uses_query(text: &str) -> Result<bool, String> {
    const NAMES: [&str; 8] = [
        "clipboard",
        "date",
        "time",
        "datetime",
        "random",
        "uuid",
        "cursor",
        "selection",
    ];
    let mut query = false;
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else { break };
        let name = &after[..end];
        let base = name.split(':').next().unwrap_or_default();
        if name == QUERY {
            query = true;
        } else if NAMES.contains(&base) || base == QUERY || base == "var" || base == "snippet" {
            return Err(format!(
                "it uses Alfred's `{{{name}}}`, which Flintkey has no equivalent of"
            ));
        }
        rest = &after[end + 1..];
    }
    Ok(query)
}

/// Whether the text takes the typed `{query}`. Refused when the trigger passes nothing to fill it with.
fn takes_query(text: &str, argument: Argument) -> Result<bool, String> {
    let query = uses_query(text)?;
    if query && argument == Argument::None {
        return Err("it uses `{query}`, but its trigger takes no text to fill it with".into());
    }
    Ok(query)
}

/// A path that Alfred fills from the input is not converted: the value would be opened unquoted.
fn refuse_in_path(path: &str) -> Result<(), String> {
    if uses_query(path)? {
        return Err("its path is made from `{query}`, which is not converted".into());
    }
    Ok(())
}

/// Whether the script gets the typed text as its argument (`$1`, `argv`). Alfred passes it whenever the keyword takes
/// some and the script is set to take it as an argument (`as_argument`), whether or not the text shows how the script
/// reads it (`$#`, `shift`). Text written into the script itself (`{query}`) is not converted, as it would have to be
/// quoted for each language.
fn reads_argument(source: &str, argument: Argument, as_argument: bool) -> Result<bool, String> {
    if uses_query(source)? {
        return Err(
            "it writes `{query}` into the script text; only scripts that read it as an argument are converted".into(),
        );
    }
    if as_argument && argument != Argument::None {
        return Ok(true);
    }
    let Some(marker) = ARGUMENT_MARKERS.iter().find(|marker| source.contains(**marker)) else {
        return Ok(false);
    };
    if argument == Argument::None || !as_argument {
        return Err(format!(
            "the script reads its argument (`{marker}`), but Alfred passes it none"
        ));
    }
    Ok(true)
}

/// Words that suggest a secret. The user should check before sharing the config folder via Git.
fn secret_warnings(source: &str) -> Vec<String> {
    const WORDS: [&str; 8] = [
        "token",
        "secret",
        "password",
        "passwd",
        "api_key",
        "apikey",
        "private_key",
        ".env",
    ];
    let lowered = source.to_lowercase();
    WORDS
        .iter()
        .filter(|word| lowered.contains(*word))
        .map(|word| format!("the script mentions `{word}`; make sure it holds no secret before sharing the folder"))
        .collect()
}

/// A shell command that feeds the script to `interpreter` on standard input. With `query`, the typed text is the
/// script's first argument (`$1`, `item 1 of argv`).
fn heredoc(interpreter: &str, source: &str, query: bool) -> String {
    let mut marker = "FLINTKEY_SCRIPT".to_string();
    while source.lines().any(|line| line.trim() == marker) {
        marker.push('_');
    }
    let body = source.strip_suffix('\n').unwrap_or(source);
    let arguments = match (query, interpreter.starts_with("osascript")) {
        (false, _) => String::new(),
        (true, true) => format!(" - {{{QUERY}}}"),
        (true, false) => format!(" -s -- {{{QUERY}}}"),
    };
    format!("{interpreter}{arguments} <<'{marker}'\n{body}\n{marker}\n")
}

/// One shell word. Left as is if it needs no quotes.
fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '@' | '%' | '+' | ',' | '=')
        });
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// A path for the shell. A leading `~/` is kept outside the quotes so it expands.
fn shell_path(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) if !rest.is_empty() => format!("~/{}", shell_word(rest)),
        _ if path == "~" || path == "~/" => "~".to_string(),
        _ => shell_word(path),
    }
}

/// The app name if the action opens an app (`/Applications/Google Chrome.app` -> `Google Chrome`).
fn app_name(action: &Action) -> Option<String> {
    let Action::App { app, .. } = action else {
        return None;
    };
    let file = app.trim_end_matches('/').rsplit('/').next()?;
    let name = file.strip_suffix(".app").unwrap_or(file);
    (!name.is_empty()).then(|| name.to_string())
}

/// An id usable as a file name. Lowercased because the default macOS file system is case-insensitive.
fn unique_id(base: &str, taken: &mut HashSet<String>) -> String {
    let mut cleaned = String::new();
    for c in base.trim().chars() {
        let c = if c.is_whitespace() || matches!(c, '/' | '\\' | ':' | '\0' | '|') {
            '-'
        } else {
            c
        };
        if c == '-' && (cleaned.is_empty() || cleaned.ends_with('-')) {
            continue;
        }
        cleaned.extend(c.to_lowercase());
    }
    let cleaned = cleaned.trim_start_matches('.').trim_end_matches('-').to_string();
    let base = if cleaned.is_empty() {
        "alfred".to_string()
    } else {
        cleaned
    };
    let mut id = base.clone();
    let mut counter = 2;
    while !taken.insert(id.clone()) {
        id = format!("{base}-{counter}");
        counter += 1;
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::parse_command;
    use crate::document::render;
    use serde_json::json;

    fn object(uid: &str, kind: &str, config: Value) -> Value {
        json!({ "uid": uid, "type": format!("alfred.workflow.{kind}"), "config": config })
    }

    fn keyword(uid: &str, keyword: &str, text: &str) -> Value {
        object(
            uid,
            "input.keyword",
            json!({ "keyword": keyword, "text": text, "argumenttype": 2 }),
        )
    }

    fn hotkey(uid: &str, modifiers: u64, code: i64, label: &str) -> Value {
        object(
            uid,
            "trigger.hotkey",
            json!({ "hotmod": modifiers, "hotkey": code, "hotstring": label, "modsmode": 0 }),
        )
    }

    fn workflow(name: &str, objects: Vec<Value>, links: &[(&str, &str)]) -> Workflow {
        let mut connections = serde_json::Map::new();
        for (from, to) in links {
            connections
                .entry(from.to_string())
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap()
                .push(json!({ "destinationuid": to, "modifiers": 0 }));
        }
        Workflow::from_json(&json!({ "name": name, "disabled": false, "objects": objects, "connections": connections }))
            .unwrap()
    }

    fn reasons(conversion: &Conversion) -> Vec<String> {
        conversion
            .skipped
            .iter()
            .map(|skipped| format!("{} — {}", skipped.origin, skipped.reason))
            .collect()
    }

    const CTRL_ALT_CMD: u64 = 0x1C_0000;

    #[test]
    fn keyword_opening_a_url_becomes_a_url_command_tagged_with_the_workflow() {
        // Arrange
        let workflows = [workflow(
            "Work/URLs",
            vec![
                keyword("k", "tickets||チケット", "チケットを開く"),
                object("a", "action.openurl", json!({ "url": "https://tickets.example.com/" })),
            ],
            &[("k", "a")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        assert_eq!(reasons(&conversion), Vec::<String>::new());
        assert_eq!(
            conversion.commands,
            [Imported {
                id: "tickets".into(),
                command: Command {
                    title: "チケットを開く".into(),
                    enabled: true,
                    keywords: vec!["tickets".into(), "チケット".into()],
                    params: Vec::new(),
                    help: None,
                    help_run: None,
                    hotkey: None,
                    pin: false,
                    icon: None,
                    tags: vec!["Work/URLs".into()],
                    os: [].into(),
                    output: None,
                    action: Action::Url {
                        url: "https://tickets.example.com/".into()
                    },
                },
                origin: "Work/URLs: keyword `tickets||チケット`".into(),
                warnings: vec![],
            }]
        );
    }

    #[test]
    fn hotkey_opening_an_app_becomes_a_macos_app_command_named_after_the_app() {
        // Arrange: ctrl+alt+cmd+C (key code 8) opens Chrome.
        let workflows = [workflow(
            "App hotkeys",
            vec![
                hotkey("h", CTRL_ALT_CMD, 8, "C"),
                object(
                    "a",
                    "action.launchfiles",
                    json!({ "paths": ["/Applications/Google Chrome.app"], "toggle": false }),
                ),
            ],
            &[("h", "a")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        assert_eq!(reasons(&conversion), Vec::<String>::new());
        let imported = &conversion.commands[0];
        assert_eq!(imported.id, "google-chrome");
        assert_eq!(imported.command.title, "Google Chrome");
        assert_eq!(imported.command.hotkey.as_deref(), Some("ctrl+alt+cmd+c"));
        assert_eq!(imported.command.os, [Os::Macos].into());
        assert_eq!(
            imported.command.action,
            Action::App {
                app: "/Applications/Google Chrome.app".into(),
                args: vec![]
            }
        );
    }

    #[test]
    fn launching_a_folder_or_document_opens_it_instead_of_running_it_as_an_app() {
        // Arrange
        let workflows = [workflow(
            "W",
            vec![
                keyword("d", "downloads", "Downloads"),
                object("a", "action.launchfiles", json!({ "paths": ["~/Downloads"] })),
                keyword("p", "manual", "Manual"),
                object(
                    "b",
                    "action.launchfiles",
                    json!({ "paths": ["/Users/me/Documents/Manual 2.pdf"] }),
                ),
            ],
            &[("d", "a"), ("p", "b")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        let action = |id: &str| {
            conversion
                .commands
                .iter()
                .find(|c| c.id == id)
                .unwrap()
                .command
                .action
                .clone()
        };
        let script = |run: &str| Action::Script {
            run: run.into(),
            cwd: None,
            env: BTreeMap::new(),
        };
        assert_eq!(action("downloads"), script("open ~/Downloads"));
        assert_eq!(action("manual"), script("open '/Users/me/Documents/Manual 2.pdf'"));
    }

    #[test]
    fn hotkey_limited_to_some_applications_is_skipped() {
        // Act
        let limited = read_hotkey(&json!({
            "hotmod": CTRL_ALT_CMD, "hotkey": 8, "relatedAppsMode": 1, "relatedApps": ["com.apple.finder"]
        }));
        let everywhere = read_hotkey(&json!({
            "hotmod": CTRL_ALT_CMD, "hotkey": 8, "relatedAppsMode": 0, "relatedApps": []
        }));

        // Assert
        assert!(limited.is_err(), "{limited:?}");
        assert_eq!(everywhere.as_deref(), Ok("ctrl+alt+cmd+c"));
    }

    #[test]
    fn scripts_of_a_workflow_with_variables_and_toggling_apps_carry_warnings() {
        // Arrange
        let info = json!({
            "name": "W",
            "variables": { "API_HOST": "example.com" },
            "objects": [
                keyword("k", "run", "Run"),
                object("s", "action.script", json!({ "script": "curl \"$API_HOST\"", "type": 5 })),
                keyword("u", "site", "Site"),
                object("o", "action.openurl", json!({ "url": "https://example.com" })),
                keyword("a", "app", "App"),
                object("l", "action.launchfiles", json!({ "paths": ["/Applications/A.app"], "toggle": true })),
            ],
            "connections": {
                "k": [{ "destinationuid": "s", "modifiers": 0 }],
                "u": [{ "destinationuid": "o", "modifiers": 0 }],
                "a": [{ "destinationuid": "l", "modifiers": 0 }],
            },
        });

        // Act
        let conversion = convert(&[Workflow::from_json(&info).unwrap()]);

        // Assert
        let warnings = |id: &str| {
            conversion
                .commands
                .iter()
                .find(|c| c.id == id)
                .unwrap()
                .warnings
                .clone()
        };
        assert_eq!(
            warnings("run"),
            ["the workflow defines variables, which the script will not receive"]
        );
        assert!(warnings("site").is_empty());
        assert_eq!(
            warnings("app"),
            ["Alfred hid the app when it was already in front; Flintkey only brings it to the front"]
        );
    }

    #[test]
    fn modifiers_and_keys_are_named_like_the_shortcut_library_expects() {
        let cases = [
            (0x18_0000, 49, "alt+cmd+space"),
            (0x12_0000, 39, "shift+cmd+quote"),
            (0x1E_0000, 18, "ctrl+alt+shift+cmd+1"),
            (0x0C_0000, 122, "ctrl+alt+f1"),
        ];
        for (modifiers, code, expected) in cases {
            // Act
            let hotkey = read_hotkey(&json!({ "hotmod": modifiers, "hotkey": code }));

            // Assert
            assert_eq!(hotkey.as_deref(), Ok(expected), "{modifiers:#x} {code}");
        }
    }

    #[test]
    fn hotkeys_flintkey_cannot_register_are_skipped_with_a_reason() {
        // Arrange: no modifier, the fn key (0x800000), a key code with no name, a modifier alone.
        let cases = [
            json!({ "hotmod": 0, "hotkey": 8 }),
            json!({ "hotmod": 0x80_0000 | CTRL_ALT_CMD, "hotkey": 8 }),
            json!({ "hotmod": CTRL_ALT_CMD, "hotkey": 999 }),
            json!({ "hotmod": CTRL_ALT_CMD, "hotkey": 8, "modsmode": 2 }),
        ];

        for config in cases {
            // Act
            let hotkey = read_hotkey(&config);

            // Assert
            assert!(hotkey.is_err(), "{config} gave {hotkey:?}");
        }
    }

    #[test]
    fn keyword_and_hotkey_on_the_same_action_become_one_command() {
        // Arrange
        let workflows = [workflow(
            "App aliases",
            vec![
                keyword("k", "claude", "Claude"),
                hotkey("h", 0x14_0000, 49, "Space"),
                object(
                    "a",
                    "action.launchfiles",
                    json!({ "paths": ["/Applications/Claude.app"] }),
                ),
            ],
            &[("k", "a"), ("h", "a")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        assert_eq!(conversion.commands.len(), 1, "{:?}", conversion.commands);
        let command = &conversion.commands[0].command;
        assert_eq!(command.keywords, ["claude"]);
        assert_eq!(command.hotkey.as_deref(), Some("ctrl+cmd+space"));
        assert_eq!(
            conversion.commands[0].origin,
            "App aliases: keyword `claude` + hotkey `ctrl+cmd+space`"
        );
    }

    #[test]
    fn two_keywords_on_one_action_keep_the_hotkey_on_its_own_command() {
        // Arrange: there is no way to decide which keyword gets the hotkey.
        let workflows = [workflow(
            "W",
            vec![
                keyword("k1", "one", "One"),
                keyword("k2", "two", "Two"),
                hotkey("h", CTRL_ALT_CMD, 0, "A"),
                object("a", "action.launchfiles", json!({ "paths": ["/Applications/A.app"] })),
            ],
            &[("k1", "a"), ("k2", "a"), ("h", "a")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        let ids: Vec<&str> = conversion.commands.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["one", "two", "a"]);
        assert!(conversion.commands[..2].iter().all(|c| c.command.hotkey.is_none()));
    }

    #[test]
    fn what_does_not_fit_one_trigger_and_one_action_is_skipped_with_a_reason() {
        // Arrange
        let workflows = [workflow(
            "W",
            vec![
                keyword("query", "search", "Search"),
                object(
                    "search-url",
                    "action.openurl",
                    json!({ "url": "https://example.com/?q={query}" }),
                ),
                keyword("two", "both", "Both"),
                object("u1", "action.openurl", json!({ "url": "https://a.example" })),
                object("u2", "action.openurl", json!({ "url": "https://b.example" })),
                keyword("copy", "mail", "Mail"),
                object("clip", "output.clipboard", json!({ "clipboardtext": "me@example.com" })),
                keyword("chain", "chain", "Chain"),
                object("s", "action.script", json!({ "script": "date", "type": 5 })),
                object("n", "output.notification", json!({})),
                keyword("lonely", "lonely", "Lonely"),
                object("f", "input.scriptfilter", json!({})),
                keyword("arg", "arg", "Arg"),
                object("s2", "action.script", json!({ "script": "echo \"$1\"", "type": 5 })),
            ],
            &[
                ("query", "search-url"),
                ("two", "u1"),
                ("two", "u2"),
                ("copy", "clip"),
                ("chain", "s"),
                ("s", "n"),
                ("arg", "s2"),
            ],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        assert!(conversion.commands.is_empty(), "{:?}", conversion.commands);
        assert_eq!(
            reasons(&conversion),
            [
                "W: keyword `search` — it uses `{query}`, but its trigger takes no text to fill it with",
                "W: keyword `both` — it runs 2 actions; a Flintkey command runs one",
                "W: keyword `mail` — Flintkey has no action like `output.clipboard`",
                "W: keyword `chain` — its `action.script` passes the result on to further steps",
                "W: keyword `lonely` — it is not connected to an action",
                "W: `input.scriptfilter` — Flintkey has no trigger like `input.scriptfilter`",
                "W: keyword `arg` — the script reads its argument (`$1`), but Alfred passes it none",
            ]
        );
    }

    #[test]
    fn scripts_are_converted_by_language_and_mentioning_secrets_is_flagged() {
        // Arrange
        let workflows = [workflow(
            "W",
            vec![
                keyword("z", "zsh", "Zsh"),
                object(
                    "zs",
                    "action.script",
                    json!({ "script": "source ~/.env\nopen \"x://y\"", "type": 5 }),
                ),
                keyword("j", "jxa", "JXA"),
                object(
                    "js",
                    "action.script",
                    json!({ "script": "function run() {\n  return 1\n}", "type": 7 }),
                ),
                keyword("a", "as", "AppleScript"),
                object(
                    "ap",
                    "action.applescript",
                    json!({ "applescript": "tell application \"Finder\" to activate" }),
                ),
                keyword("h", "handler", "Handler"),
                object(
                    "ah",
                    "action.applescript",
                    json!({ "applescript": "on alfred_script(q)\n  beep\nend alfred_script" }),
                ),
                keyword("t", "term", "Terminal"),
                object("tc", "action.terminalcommand", json!({ "script": "ssh host" })),
                keyword("p", "php", "PHP"),
                object("ph", "action.script", json!({ "script": "<?php echo 1;", "type": 1 })),
            ],
            &[
                ("z", "zs"),
                ("j", "js"),
                ("a", "ap"),
                ("h", "ah"),
                ("t", "tc"),
                ("p", "ph"),
            ],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        let by_id = |id: &str| conversion.commands.iter().find(|c| c.id == id).unwrap();
        assert_eq!(
            by_id("zsh").command.action,
            Action::Script {
                run: "/bin/zsh <<'FLINTKEY_SCRIPT'\nsource ~/.env\nopen \"x://y\"\nFLINTKEY_SCRIPT\n".into(),
                cwd: None,
                env: BTreeMap::new()
            }
        );
        assert_eq!(
            by_id("zsh").warnings,
            ["the script mentions `.env`; make sure it holds no secret before sharing the folder"]
        );
        assert_eq!(
            by_id("jxa").command.action,
            Action::Script {
                run: "osascript -l JavaScript <<'FLINTKEY_SCRIPT'\nfunction run() {\n  return 1\n}\nFLINTKEY_SCRIPT\n"
                    .into(),
                cwd: None,
                env: BTreeMap::new()
            }
        );
        assert_eq!(
            by_id("as").command.action,
            Action::Script {
                run: "osascript <<'FLINTKEY_SCRIPT'\ntell application \"Finder\" to activate\nFLINTKEY_SCRIPT\n".into(),
                cwd: None,
                env: BTreeMap::new()
            }
        );
        assert_eq!(
            by_id("handler").command.action,
            Action::Script {
                run: "osascript <<'FLINTKEY_SCRIPT'\non alfred_script(q)\n  beep\nend alfred_script\nalfred_script(\"\")\nFLINTKEY_SCRIPT\n".into(),
                cwd: None,
                env: BTreeMap::new()
            }
        );
        assert_eq!(
            by_id("term").command.action,
            Action::Terminal {
                run: "ssh host".into(),
                cwd: None
            }
        );
        assert!(by_id("term").warnings.is_empty());
        assert_eq!(
            reasons(&conversion),
            ["W: keyword `php` — scripts of language #1 are not converted"]
        );
        assert!(conversion.commands.iter().all(|c| c.command.os == [Os::Macos].into()));
    }

    #[test]
    fn heredoc_marker_never_collides_with_a_line_of_the_script() {
        // Act
        let run = heredoc("osascript", "FLINTKEY_SCRIPT\nsay 1\n", false);

        // Assert
        assert_eq!(
            run,
            "osascript <<'FLINTKEY_SCRIPT_'\nFLINTKEY_SCRIPT\nsay 1\nFLINTKEY_SCRIPT_\n"
        );
    }

    #[test]
    fn url_for_a_given_browser_and_folders_open_through_the_shell() {
        // Arrange
        let workflows = [workflow(
            "W",
            vec![
                keyword("f", "firefox", "In Firefox"),
                object(
                    "u",
                    "action.openurl",
                    json!({ "url": "https://example.com/a b?x='1'", "browser": "org.mozilla.firefox" }),
                ),
                keyword("d", "desk", "Desktop"),
                object(
                    "o",
                    "action.openfile",
                    json!({ "sourcefile": "~/Desktop/my shots", "openwith": "" }),
                ),
                keyword("b", "browse", "Browse"),
                object("t", "action.browseinterminal", json!({ "path": "~/workspace" })),
            ],
            &[("f", "u"), ("d", "o"), ("b", "t")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        let action = |id: &str| {
            conversion
                .commands
                .iter()
                .find(|c| c.id == id)
                .unwrap()
                .command
                .action
                .clone()
        };
        assert_eq!(
            action("firefox"),
            Action::Script {
                run: r#"open -b org.mozilla.firefox 'https://example.com/a b?x='\''1'\'''"#.into(),
                cwd: None,
                env: BTreeMap::new()
            }
        );
        assert_eq!(
            action("desk"),
            Action::Script {
                run: "open ~/'Desktop/my shots'".into(),
                cwd: None,
                env: BTreeMap::new()
            }
        );
        assert_eq!(
            action("browse"),
            Action::Terminal {
                run: "cd ~/workspace".into(),
                cwd: None
            }
        );
    }

    #[test]
    fn ids_are_file_names_unique_regardless_of_case() {
        // Arrange
        let mut taken = HashSet::new();

        // Act
        let ids: Vec<String> = ["Today", "today", "a/b: c", "  ", ".hidden", "自分の slack", "x||y"]
            .iter()
            .map(|base| unique_id(base, &mut taken))
            .collect();

        // Assert
        assert_eq!(
            ids,
            ["today", "today-2", "a-b-c", "alfred", "hidden", "自分の-slack", "x-y"]
        );
    }

    #[test]
    fn ids_follow_the_workflow_names_so_a_second_import_gives_the_same_ids() {
        // Arrange: pass workflows with the same keyword in reverse name order.
        let first = || {
            workflow(
                "B",
                vec![
                    keyword("k", "same", "B"),
                    object("a", "action.openurl", json!({ "url": "https://b.example" })),
                ],
                &[("k", "a")],
            )
        };
        let second = || {
            workflow(
                "A",
                vec![
                    keyword("k", "same", "A"),
                    object("a", "action.openurl", json!({ "url": "https://a.example" })),
                ],
                &[("k", "a")],
            )
        };

        // Act
        let one = convert(&[first(), second()]);
        let two = convert(&[second(), first()]);

        // Assert
        let pairs = |c: &Conversion| -> Vec<(String, String)> {
            c.commands
                .iter()
                .map(|i| (i.id.clone(), i.command.title.clone()))
                .collect()
        };
        assert_eq!(
            pairs(&one),
            [("same".into(), "A".into()), ("same-2".into(), "B".into())]
        );
        assert_eq!(pairs(&one), pairs(&two));
    }

    #[test]
    fn disabled_workflow_and_modifier_variants_are_reported() {
        // Arrange
        let mut disabled = workflow("Off", vec![], &[]);
        disabled.disabled = true;
        let info = json!({
            "name": "On",
            "objects": [
                keyword("k", "site", "Site"),
                object("a", "action.openurl", json!({ "url": "https://example.com" })),
                object("b", "action.openurl", json!({ "url": "https://example.com/alt" })),
            ],
            "connections": { "k": [
                { "destinationuid": "a", "modifiers": 0 },
                { "destinationuid": "b", "modifiers": 1_048_576 },
            ] },
        });
        let enabled = Workflow::from_json(&info).unwrap();

        // Act
        let conversion = convert(&[disabled, enabled]);

        // Assert
        assert_eq!(reasons(&conversion), ["Off — the workflow is disabled"]);
        assert_eq!(
            conversion.commands[0].warnings,
            ["the variants run with a modifier key held were not imported"]
        );
    }

    #[test]
    fn every_converted_command_is_a_valid_command_file() {
        // Arrange: conversions are saved as is, so never produce something that cannot be read back.
        let workflows = [workflow(
            "on",
            vec![
                keyword("k", "no||yes", "no"),
                object("a", "action.openurl", json!({ "url": "https://example.com" })),
                hotkey("h", CTRL_ALT_CMD, 49, "Space"),
                object("b", "action.launchfiles", json!({ "paths": ["~/Apps/My Tool.app"] })),
            ],
            &[("k", "a"), ("h", "b")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        assert_eq!(conversion.commands.len(), 2);
        for imported in &conversion.commands {
            let text = render(&imported.command);
            assert_eq!(parse_command(&text), Ok(imported.command.clone()), "{text}");
        }
    }

    fn keyword_taking(uid: &str, keyword: &str, argument: u64) -> Value {
        object(
            uid,
            "input.keyword",
            json!({ "keyword": keyword, "text": keyword, "argumenttype": argument }),
        )
    }

    #[test]
    fn query_in_a_url_becomes_a_parameter_required_as_the_keyword_says() {
        // Arrange
        let workflows = [workflow(
            "W",
            vec![
                keyword_taking("r", "search", 0),
                object(
                    "ru",
                    "action.openurl",
                    json!({ "url": "https://example.com/?q={query}" }),
                ),
                keyword_taking("o", "repo", 1),
                object(
                    "ou",
                    "action.openurl",
                    json!({ "url": "https://github.com/example/{query}" }),
                ),
                keyword_taking("b", "inbrowser", 0),
                object(
                    "bu",
                    "action.openurl",
                    json!({ "url": "https://example.com/?q={query}", "browser": "com.example.browser" }),
                ),
            ],
            &[("r", "ru"), ("o", "ou"), ("b", "bu")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        let by_id = |id: &str| conversion.commands.iter().find(|c| c.id == id).unwrap();
        let search = &by_id("search").command;
        assert_eq!(
            search.params,
            [Param {
                name: "query".into(),
                required: true,
                raw: false,
            }]
        );
        assert_eq!(
            search.action,
            Action::Url {
                url: "https://example.com/?q={query}".into()
            }
        );
        assert!(!by_id("repo").command.params[0].required);
        assert_eq!(
            reasons(&conversion),
            ["W: keyword `inbrowser` — it opens a URL with `{query}` in a chosen browser, which is not converted"]
        );
    }

    #[test]
    fn scripts_reading_their_argument_get_it_from_the_parameter() {
        // Arrange
        let workflows = [workflow(
            "W",
            vec![
                keyword_taking("z", "zarg", 0),
                object(
                    "zs",
                    "action.script",
                    json!({ "script": "echo \"$1\"", "type": 5, "scriptargtype": 1 }),
                ),
                keyword_taking("j", "jarg", 1),
                object(
                    "js",
                    "action.script",
                    json!({ "script": "function run(argv) { return argv[0] }", "type": 7, "scriptargtype": 1 }),
                ),
                keyword_taking("h", "handler", 1),
                object(
                    "ah",
                    "action.applescript",
                    json!({ "applescript": "on alfred_script(q)\n  say q\nend alfred_script" }),
                ),
                keyword_taking("c", "count", 0),
                object(
                    "cs",
                    "action.script",
                    json!({ "script": "[ $# -gt 0 ] && open x", "type": 5, "scriptargtype": 1 }),
                ),
                keyword_taking("q", "inline", 0),
                object(
                    "qs",
                    "action.script",
                    json!({ "script": "echo {query}", "type": 5, "scriptargtype": 0 }),
                ),
            ],
            &[("z", "zs"), ("j", "js"), ("h", "ah"), ("c", "cs"), ("q", "qs")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        let by_id = |id: &str| conversion.commands.iter().find(|c| c.id == id).unwrap();
        let run = |id: &str| match &by_id(id).command.action {
            Action::Script { run, .. } => run.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            run("zarg"),
            "/bin/zsh -s -- {query} <<'FLINTKEY_SCRIPT'\necho \"$1\"\nFLINTKEY_SCRIPT\n"
        );
        assert_eq!(
            run("jarg"),
            "osascript -l JavaScript - {query} <<'FLINTKEY_SCRIPT'\nfunction run(argv) { return argv[0] }\nFLINTKEY_SCRIPT\n"
        );
        assert_eq!(
            run("handler"),
            "osascript - {query} <<'FLINTKEY_SCRIPT'\non alfred_script(q)\n  say q\nend alfred_script\non run argv\nif (count of argv) > 0 then\nalfred_script(item 1 of argv)\nelse\nalfred_script(\"\")\nend if\nend run\nFLINTKEY_SCRIPT\n"
        );
        assert_eq!(by_id("zarg").command.params[0].name, "query");
        assert_eq!(
            run("count"),
            "/bin/zsh -s -- {query} <<'FLINTKEY_SCRIPT'\n[ $# -gt 0 ] && open x\nFLINTKEY_SCRIPT\n"
        );
        assert_eq!(
            reasons(&conversion),
            [
                "W: keyword `inline` — it writes `{query}` into the script text; only scripts that read it as an argument are converted"
            ]
        );
    }

    #[test]
    fn terminal_commands_take_the_query_wherever_it_is_quoted() {
        // Arrange
        let workflows = [workflow(
            "W",
            vec![
                keyword_taking("s", "ssh", 0),
                object("ss", "action.terminalcommand", json!({ "script": "ssh {query}" })),
                keyword_taking("g", "grep", 0),
                object(
                    "gs",
                    "action.terminalcommand",
                    json!({ "script": "grep -r \"{query}\" ." }),
                ),
            ],
            &[("s", "ss"), ("g", "gs")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        let by_id = |id: &str| conversion.commands.iter().find(|c| c.id == id).unwrap();
        assert!(by_id("grep").warnings.is_empty());
        assert_eq!(
            by_id("grep").command.action,
            Action::Terminal {
                run: "grep -r \"{query}\" .".into(),
                cwd: None
            }
        );
        assert_eq!(by_id("ssh").command.params.len(), 1);
    }

    #[test]
    fn a_hotkey_is_not_merged_into_a_keyword_whose_value_is_required() {
        // Arrange: the hotkey alone cannot fill `{query}`, so it is skipped, and the keyword stays without a hotkey.
        let workflows = [workflow(
            "W",
            vec![
                keyword_taking("k", "search", 0),
                hotkey("h", CTRL_ALT_CMD, 1, "S"),
                object(
                    "u",
                    "action.openurl",
                    json!({ "url": "https://example.com/?q={query}" }),
                ),
            ],
            &[("k", "u"), ("h", "u")],
        )];

        // Act
        let conversion = convert(&workflows);

        // Assert
        assert_eq!(conversion.commands.len(), 1);
        assert_eq!(conversion.commands[0].command.hotkey, None);
        assert_eq!(
            reasons(&conversion),
            ["W: hotkey `ctrl+alt+cmd+s` — it uses `{query}`, but its trigger takes no text to fill it with"]
        );
    }
}
