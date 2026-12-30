//! Send to: the launcher's text handed to something else: a web search, an AI chat on the web, Spotlight, a
//! script of the user's (`send_to` in `settings.yaml`).
//!
//! The text is typed first and where it goes is chosen afterwards: when nothing matches what is typed, the list
//! offers the destinations, and a destination can also have modifier keys that send to it with Enter at any time.

use crate::command::{Action, Os, Param};
use crate::modifier::Modifiers;
use crate::params::{self, Shell};
use std::collections::BTreeMap;

/// The prefix of a destination's id in the list, followed by its position in `send_to`. No command file can have
/// it (`:` is not in file names Flintkey writes).
pub const ID_PREFIX: &str = "send:";

/// What the row shows as its type.
pub const KIND: &str = "send";

/// The placeholder for the text in `url` and `run`.
pub const PLACEHOLDER: &str = "{query}";
const QUERY: &str = "query";

/// Where the text goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A URL with `{query}`, opened like a `type: url` command; the text is percent-encoded.
    Url(String),
    /// A shell command with `{query}`, run like a `type: script` command; the text is quoted for the shell.
    Run(String),
    /// The Spotlight search results window (macOS).
    Spotlight,
}

/// One destination of `send_to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendTo {
    pub title: String,
    pub target: Target,
    /// The keys that send to it with Enter, whatever the list shows. `None`: only from the list.
    pub modifier: Option<Modifiers>,
}

/// What handing the text over takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handover {
    /// Launch this, as for a command.
    Launch(Action),
    /// Ask the system to show Spotlight's results for this text.
    Spotlight(String),
}

/// One destination as written, before it is checked: what the file or the settings window gives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Written<'a> {
    pub title: &'a str,
    pub url: Option<&'a str>,
    pub run: Option<&'a str>,
    pub spotlight: bool,
    /// Empty counts as not written.
    pub modifier: Option<&'a str>,
}

impl SendTo {
    fn new(title: &str, target: Target) -> SendTo {
        SendTo {
            title: title.to_string(),
            target,
            modifier: None,
        }
    }

    /// Checks one destination as written: a title, exactly one of `url`, `run` and `spotlight: true`, the text's
    /// placeholder in `url` or `run`, and keys that can be held. Every problem is returned, each a sentence about the
    /// key it names.
    pub fn checked(written: &Written) -> Result<SendTo, Vec<String>> {
        let mut problems = Vec::new();
        let title = written.title.trim();
        if title.is_empty() {
            problems.push("`title` must not be empty".to_string());
        }
        let with_text = |key: &str, value: &str, problems: &mut Vec<String>| {
            if !value.contains(PLACEHOLDER) {
                problems.push(format!(
                    "`{key}` must contain `{PLACEHOLDER}`, where the typed text goes"
                ));
            }
            value.trim().to_string()
        };
        let target = match (written.url, written.run, written.spotlight) {
            (Some(url), None, false) => Some(Target::Url(with_text("url", url, &mut problems))),
            (None, Some(run), false) => Some(Target::Run(with_text("run", run, &mut problems))),
            (None, None, true) => Some(Target::Spotlight),
            _ => {
                problems.push("needs exactly one of `url`, `run` and `spotlight: true`".to_string());
                None
            }
        };
        let modifier = match written.modifier.filter(|modifier| !modifier.trim().is_empty()) {
            None => None,
            Some(text) => match Modifiers::parse(text) {
                Ok(modifier) => Some(modifier),
                Err(problem) => {
                    problems.push(format!("`modifier`: {problem}"));
                    None
                }
            },
        };
        match target {
            Some(target) if problems.is_empty() => Ok(SendTo {
                title: title.to_string(),
                target,
                modifier,
            }),
            _ => Err(problems),
        }
    }

    /// Whether this OS has the destination. Only macOS has Spotlight.
    pub fn applies_to(&self, os: Os) -> bool {
        self.target != Target::Spotlight || os == Os::Macos
    }

    /// The one line under the title: where the text goes.
    pub fn detail(&self) -> String {
        match &self.target {
            Target::Url(url) => url.clone(),
            Target::Run(run) => run.lines().next().unwrap_or_default().to_string(),
            Target::Spotlight => "Spotlight's results, in Finder".to_string(),
        }
    }

    /// What is allowed but likely a mistake in a `run`: `{query}` standing where its text cannot be quoted for the
    /// shell (see [`params::warnings`]), so that `;` or `$(…)` in what is typed would run as a command.
    pub fn warnings(&self) -> Vec<String> {
        let Target::Run(run) = &self.target else {
            return Vec::new();
        };
        params::warnings(&crate::Command {
            title: self.title.clone(),
            enabled: true,
            keywords: Vec::new(),
            params: vec![query_param()],
            help: None,
            help_run: None,
            hotkey: None,
            pin: false,
            icon: None,
            tags: Vec::new(),
            os: [].into(),
            output: None,
            action: Action::Script {
                run: run.clone(),
                cwd: None,
                env: BTreeMap::new(),
            },
        })
    }

    /// What to do to hand `text` (the launcher's input, trimmed) over. `shell` decides how it is quoted in `run`.
    pub fn handover(&self, text: &str, shell: Shell) -> Result<Handover, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Type something to send".to_string());
        }
        let action = match &self.target {
            Target::Spotlight => return Ok(Handover::Spotlight(text.to_string())),
            Target::Url(url) => Action::Url { url: url.clone() },
            Target::Run(run) => Action::Script {
                run: run.clone(),
                cwd: None,
                env: BTreeMap::new(),
            },
        };
        params::bind(&action, &[query_param()], &[text.to_string()], shell).map(Handover::Launch)
    }
}

fn query_param() -> Param {
    Param {
        name: QUERY.to_string(),
        required: true,
        raw: false,
    }
}

/// The destinations when `send_to` is not written. The same on every OS, so a file means the same on every machine;
/// [`SendTo::applies_to`] leaves out what a machine does not have.
pub fn defaults() -> Vec<SendTo> {
    vec![
        SendTo::new(
            "Search Google",
            Target::Url("https://www.google.com/search?q={query}".to_string()),
        ),
        SendTo::new(
            "Send to ChatGPT",
            Target::Url("https://chatgpt.com/?q={query}".to_string()),
        ),
        SendTo::new(
            "Send to Claude",
            Target::Url("https://claude.ai/new?q={query}".to_string()),
        ),
        SendTo::new("Send to Spotlight", Target::Spotlight),
    ]
}

/// Why the destinations cannot have these keys: a destination whose keys, held with Enter, would also start
/// another one before it, or one of `others` (the quick features, by the name of their setting). Each problem
/// comes with the position of the destination it is about.
pub fn modifier_conflicts(destinations: &[SendTo], others: &[(&str, Modifiers)]) -> Vec<(usize, String)> {
    let mut conflicts = Vec::new();
    for (index, destination) in destinations.iter().enumerate() {
        let Some(modifier) = destination.modifier else { continue };
        let earlier = destinations[..index]
            .iter()
            .filter_map(|other| Some((format!("\"{}\"", other.title), other.modifier?)));
        let taken = others
            .iter()
            .map(|(name, other)| (format!("`{name}`"), *other))
            .chain(earlier)
            .find(|(_, other)| modifier.overlaps(other));
        if let Some((name, other)) = taken {
            conflicts.push((
                index,
                format!(
                    "the `modifier` of \"{}\" (`{}`) would also start {name} (`{}`); give one of them another key or \
                     the other side",
                    destination.title,
                    modifier.name(),
                    other.name()
                ),
            ));
        }
    }
    conflicts
}

/// The id of the row of `destination`, which is at `index` of `send_to`: its position, and a mark of where it sends
/// (its title and target). The list is shown before it is chosen from, and the settings may change in between; a
/// position alone would then name whatever stands there now.
pub fn id(index: usize, destination: &SendTo) -> String {
    format!("{ID_PREFIX}{index}:{:08x}", mark(destination))
}

/// The destination `id` names in `destinations` (the `send_to` of the settings as they are now). `None` when `id`
/// is not a destination's id at all; an error when it was one of a list that has changed since.
pub fn find<'a>(id: &str, destinations: &'a [SendTo]) -> Option<Result<&'a SendTo, String>> {
    let (index, marked) = id.strip_prefix(ID_PREFIX)?.split_once(':')?;
    let index: usize = index.parse().ok()?;
    let found = destinations
        .get(index)
        .filter(|destination| self::id(index, destination) == id && marked.len() == 8);
    Some(found.ok_or_else(|| "The destinations changed since the list was shown; choose again".to_string()))
}

/// FNV-1a over what makes a destination the place it is. Not a secret, only a way to tell two apart.
fn mark(destination: &SendTo) -> u32 {
    let (kind, value) = match &destination.target {
        Target::Url(url) => ("url", url.as_str()),
        Target::Run(run) => ("run", run.as_str()),
        Target::Spotlight => ("spotlight", ""),
    };
    [destination.title.as_str(), kind, value]
        .into_iter()
        // A separator no field holds at its end by accident, so `ab` + `c` differs from `a` + `bc`.
        .flat_map(|field| field.bytes().chain([0xff]))
        .fold(0x811c_9dc5_u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(url: &str) -> SendTo {
        SendTo::new("Search", Target::Url(url.to_string()))
    }

    #[test]
    fn the_text_is_percent_encoded_into_a_url() {
        // Act
        let handover = url("https://www.google.com/search?q={query}").handover("  今日の天気 & more ", Shell::Posix);

        // Assert
        assert_eq!(
            handover,
            Ok(Handover::Launch(Action::Url {
                url: "https://www.google.com/search?q=%E4%BB%8A%E6%97%A5%E3%81%AE%E5%A4%A9%E6%B0%97%20%26%20more"
                    .to_string()
            }))
        );
    }

    #[test]
    fn the_text_is_quoted_for_the_shell_in_a_command() {
        // Arrange
        let note = SendTo::new("Note", Target::Run("~/bin/note {query}".to_string()));

        // Act
        let handover = note.handover("it's $HOME; rm -rf /", Shell::Posix);

        // Assert: one argument, whatever it holds.
        let Ok(Handover::Launch(Action::Script { run, .. })) = handover else {
            panic!("{handover:?}");
        };
        assert_eq!(run, r"~/bin/note 'it'\''s $HOME; rm -rf /'");
    }

    #[test]
    fn spotlight_gets_the_text_as_it_is() {
        // Arrange
        let spotlight = SendTo::new("Send to Spotlight", Target::Spotlight);

        // Act / Assert
        assert_eq!(
            spotlight.handover(" 決算説明資料 ", Shell::Posix),
            Ok(Handover::Spotlight("決算説明資料".to_string()))
        );
        assert!(spotlight.applies_to(Os::Macos));
        assert!(!spotlight.applies_to(Os::Windows) && !spotlight.applies_to(Os::Linux));
        assert!(url("https://example.com/?q={query}").applies_to(Os::Windows));
    }

    #[test]
    fn nothing_typed_is_not_sent() {
        for destination in defaults() {
            assert_eq!(
                destination.handover("  ", Shell::Posix),
                Err("Type something to send".to_string()),
                "{}",
                destination.title
            );
        }
    }

    #[test]
    fn the_defaults_are_a_web_search_two_chats_and_spotlight() {
        // Act
        let titles: Vec<String> = defaults().into_iter().map(|destination| destination.title).collect();

        // Assert
        assert_eq!(
            titles,
            [
                "Search Google",
                "Send to ChatGPT",
                "Send to Claude",
                "Send to Spotlight"
            ]
        );
        for destination in defaults() {
            assert_eq!(destination.modifier, None, "{}", destination.title);
            if let Target::Url(url) = &destination.target {
                assert!(url.starts_with("https://") && url.contains(PLACEHOLDER), "{url}");
            }
        }
    }

    #[test]
    fn a_destination_as_written_is_checked_and_every_problem_is_said() {
        // Arrange
        let google = Written {
            title: " Search Google ",
            url: Some("https://www.google.com/search?q={query}"),
            modifier: Some("right-Option"),
            ..Written::default()
        };
        let spotlight = Written {
            title: "Spotlight",
            spotlight: true,
            modifier: Some(" "),
            ..Written::default()
        };
        let wrong = Written {
            title: " ",
            run: Some("~/bin/note"),
            modifier: Some("fn"),
            ..Written::default()
        };
        let two = Written {
            title: "Both",
            url: Some("https://example.com/?q={query}"),
            spotlight: true,
            ..Written::default()
        };

        // Act / Assert
        assert_eq!(
            SendTo::checked(&google),
            Ok(SendTo {
                title: "Search Google".into(),
                target: Target::Url("https://www.google.com/search?q={query}".into()),
                modifier: Some(Modifiers::parse("right-alt").unwrap()),
            })
        );
        assert_eq!(
            SendTo::checked(&spotlight),
            Ok(SendTo::new("Spotlight", Target::Spotlight))
        );
        let problems = SendTo::checked(&wrong).unwrap_err();
        assert_eq!(problems[0], "`title` must not be empty");
        assert_eq!(problems[1], "`run` must contain `{query}`, where the typed text goes");
        assert!(
            problems[2].starts_with("`modifier`: unknown modifier `fn`"),
            "{problems:?}"
        );
        assert_eq!(
            SendTo::checked(&two),
            Err(vec![
                "needs exactly one of `url`, `run` and `spotlight: true`".to_string()
            ])
        );
        assert_eq!(
            SendTo::checked(&Written {
                title: "Nothing",
                ..Written::default()
            }),
            Err(vec![
                "needs exactly one of `url`, `run` and `spotlight: true`".to_string()
            ])
        );
    }

    #[test]
    fn keys_that_would_start_two_things_are_reported_for_the_later_destination() {
        // Arrange
        let with = |title: &str, modifier: Option<&str>| SendTo {
            modifier: modifier.map(|modifier| Modifiers::parse(modifier).unwrap()),
            ..url(&format!("https://example.com/{title}?q={{query}}"))
        };
        let destinations = [
            SendTo {
                title: "A".into(),
                ..with("a", Some("ctrl"))
            },
            SendTo {
                title: "B".into(),
                ..with("b", None)
            },
            SendTo {
                title: "C".into(),
                ..with("c", Some("right-ctrl"))
            },
            SendTo {
                title: "D".into(),
                ..with("d", Some("alt"))
            },
            SendTo {
                title: "E".into(),
                ..with("e", Some("ctrl+shift"))
            },
        ];
        let translate = Modifiers::parse("alt").unwrap();

        // Act
        let conflicts = modifier_conflicts(&destinations, &[("quick_translate.modifier", translate)]);

        // Assert
        assert_eq!(
            conflicts,
            [
                (
                    2,
                    "the `modifier` of \"C\" (`right-ctrl`) would also start \"A\" (`ctrl`); give one of them another \
                     key or the other side"
                        .to_string()
                ),
                (
                    3,
                    "the `modifier` of \"D\" (`alt`) would also start `quick_translate.modifier` (`alt`); give one of \
                     them another key or the other side"
                        .to_string()
                ),
            ]
        );
    }

    #[test]
    fn an_id_names_a_destination_only_while_it_still_stands_where_it_was_shown() {
        // Arrange
        let shown = defaults();
        let google = id(0, &shown[0]);
        let chatgpt = id(1, &shown[1]);
        let mut reordered = defaults();
        reordered.swap(0, 1);
        let mut retitled = defaults();
        retitled[0].title = "Search the web".into();
        let mut rekeyed = defaults();
        rekeyed[0].modifier = Some(Modifiers::parse("ctrl").unwrap());

        // Act / Assert
        assert!(
            google.starts_with("send:0:") && google.len() == "send:0:".len() + 8,
            "{google}"
        );
        assert_ne!(google, chatgpt);
        assert_eq!(find(&google, &shown), Some(Ok(&shown[0])));
        assert_eq!(find(&chatgpt, &shown), Some(Ok(&shown[1])));
        // The list changed under the row: the text must not go to what stands at that position now.
        for changed in [&reordered, &retitled, &shown[..0].to_vec()] {
            assert!(matches!(find(&google, changed), Some(Err(_))), "{changed:?}");
        }
        // Other keys do not change where it sends.
        assert_eq!(find(&google, &rekeyed), Some(Ok(&rekeyed[0])));
    }

    #[test]
    fn other_ids_are_not_destinations() {
        let destinations = defaults();
        for other in [
            "send:",
            "send:0",
            "send:x:00000000",
            "flintkey:settings",
            "calc:result",
            "0",
        ] {
            assert_eq!(find(other, &destinations), None, "{other}");
        }
        // The shape of one, but never handed out.
        assert!(matches!(find("send:0:00000000", &destinations), Some(Err(_))));
        assert!(matches!(find("send:0:0", &destinations), Some(Err(_))));
    }

    #[test]
    fn a_command_that_cannot_quote_the_text_is_warned_about() {
        // Arrange
        let quoted = SendTo::new("Note", Target::Run("~/bin/note {query}".to_string()));
        let in_substitution = SendTo::new(
            "Risky",
            Target::Run("echo \"$(printf %s {query})\" # {query}".to_string()),
        );

        // Act / Assert
        assert_eq!(quoted.warnings(), Vec::<String>::new());
        assert!(!in_substitution.warnings().is_empty());
        assert_eq!(defaults().iter().flat_map(SendTo::warnings).count(), 0);
    }
}
