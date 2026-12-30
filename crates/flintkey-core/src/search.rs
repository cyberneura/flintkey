//! Ranking commands against the typed query.
//!
//! The order is explainable. No order is stored in the config (an ordered list is the first thing
//! to conflict in Git). Commands are ranked by keyword match, match quality, pinning, and
//! usage count on this machine.
//!
//! Spaces and symbols are not needed to find a command: keywords are compared by their letters and digits, and a
//! symbol in the query does not have to be in the name.

use crate::store::StoredCommand;
use crate::usage::Usage;
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::cmp::Reverse;

pub struct Searcher {
    matcher: Matcher,
    buffer: Vec<char>,
}

impl Default for Searcher {
    fn default() -> Self {
        Self {
            matcher: Matcher::new(Config::DEFAULT),
            buffer: Vec::new(),
        }
    }
}

/// How a command matched, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    KeywordExact,
    /// The input has a space or a symbol and the keyword starts with it as typed: `git-` is on the way to `git-log`,
    /// though without the symbol it is the keyword `git`.
    KeywordPrefixAsTyped,
    /// The keyword and the input are the same once spaces and symbols are dropped from both.
    KeywordLoose,
    KeywordPrefix,
    Fuzzy,
}

/// `text` in lower case with only its letters and digits: `Git-Log`, `git log` and `gitlog` are the same.
///
/// Filtered before lowercasing, so text made only of letters and digits gives exactly `to_lowercase()` and ranks as
/// it would without this (`İ` lowercases to `i` and a combining dot, which is not a letter).
fn bare(text: &str) -> String {
    let kept: String = text.chars().filter(|c| c.is_alphanumeric()).collect();
    kept.to_lowercase()
}

impl Searcher {
    /// Returns indices into `commands`, best match first. Commands that do not match are left out.
    ///
    /// An empty query returns all of them: pinned first, then by usage count.
    pub fn rank(&mut self, commands: &[StoredCommand], usage: &Usage, query: &str) -> Vec<usize> {
        let query = query.trim();
        let title_key = |index: usize| (commands[index].command.title.to_lowercase(), commands[index].id.clone());
        let uses = |index: usize| Reverse(usage.count(&commands[index].id));

        if query.is_empty() {
            let mut all: Vec<usize> = (0..commands.len()).collect();
            all.sort_by_cached_key(|&index| (Reverse(commands[index].command.pin), uses(index), title_key(index)));
            return all;
        }

        // `github flintkey`: commands that take values after a typed keyword come right after exact keyword matches (a
        // command whose keyword is `git log` stays above `git` taking `log`). The rest is still searched for the whole
        // text, as it may also be a title with a space (`google chrome` next to a `google` search). A keyword that is
        // only the same without its spaces and symbols comes after them: `g mail` must run `g` with `mail`, not `gmail`.
        let mut with_values: Vec<usize> = (0..commands.len())
            .filter(|&index| {
                let command = &commands[index].command;
                !command.params.is_empty()
                    && crate::params::after_keyword(&command.keywords, query).is_some_and(|rest| !rest.is_empty())
            })
            .collect();
        with_values.sort_by_cached_key(|&index| (uses(index), title_key(index)));

        // Symbols have no special meaning as they do in fzf syntax (`!`, `^`). The query is tried as typed and
        // without its symbols, and the better score counts: `git-hub` finds `GitHub`, and `notepad++` still ranks
        // `Notepad++` above `Notepad`. Spaces stay word breaks, so word order does not matter.
        let fuzzy_pattern =
            |text: &str| Pattern::new(text, CaseMatching::Ignore, Normalization::Smart, AtomKind::Fuzzy);
        let bare_words: Vec<String> = query
            .split_whitespace()
            .map(bare)
            .filter(|word| !word.is_empty())
            .collect();
        let bare_words = bare_words.join(" ");
        let lowered_query = query.to_lowercase();
        let mut patterns = vec![fuzzy_pattern(query)];
        if !bare_words.is_empty() && bare_words != lowered_query {
            patterns.push(fuzzy_pattern(&bare_words));
        }
        // Empty when nothing but symbols is typed (`!!`). Such a query is compared as typed: an empty text would be
        // the start of every keyword.
        let bare_query = bare(query);
        let with_symbols = bare_query != lowered_query;
        let mut matched: Vec<(Tier, Reverse<u32>, usize)> = Vec::new();
        for (index, stored) in commands.iter().enumerate() {
            let keywords: Vec<String> = stored.command.keywords.iter().map(|k| k.to_lowercase()).collect();
            let mut score = |text: &str| {
                let text = Utf32Str::new(text, &mut self.buffer);
                patterns
                    .iter()
                    .filter_map(|pattern| pattern.score(text, &mut self.matcher))
                    .max()
            };
            let title_score = score(&stored.command.title);
            let fuzzy = keywords
                .iter()
                .chain(&stored.aliases)
                .filter_map(|name| score(name))
                .chain(title_score)
                .max();
            let exact = keywords.contains(&lowered_query);
            let as_typed = with_symbols && keywords.iter().any(|keyword| keyword.starts_with(&lowered_query));
            let (typed, written) = if bare_query.is_empty() {
                (&lowered_query, keywords)
            } else {
                (
                    &bare_query,
                    stored.command.keywords.iter().map(|keyword| bare(keyword)).collect(),
                )
            };
            let tier = if exact {
                Some(Tier::KeywordExact)
            } else if as_typed {
                Some(Tier::KeywordPrefixAsTyped)
            } else if written.contains(typed) {
                Some(Tier::KeywordLoose)
            } else if written.iter().any(|keyword| keyword.starts_with(typed.as_str())) {
                Some(Tier::KeywordPrefix)
            } else {
                fuzzy.map(|_| Tier::Fuzzy)
            };
            if let Some(tier) = tier.filter(|_| !with_values.contains(&index)) {
                // Only the fuzzy tier is ordered by match quality. The keyword tier is ordered by usage.
                let quality = if tier == Tier::Fuzzy { fuzzy.unwrap_or(0) } else { 0 };
                matched.push((tier, Reverse(quality), index));
            }
        }
        matched.sort_by_cached_key(|&(tier, quality, index)| (tier, quality, uses(index), title_key(index)));
        let exact = matched
            .iter()
            .take_while(|(tier, _, _)| *tier == Tier::KeywordExact)
            .count();
        let rest = matched.split_off(exact);
        matched
            .into_iter()
            .map(|(_, _, index)| index)
            .chain(with_values)
            .chain(rest.into_iter().map(|(_, _, index)| index))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Action, Command};

    fn command(id: &str, title: &str, keyword: Option<&str>, pin: bool) -> StoredCommand {
        StoredCommand {
            id: id.into(),
            aliases: vec![],
            command: Command {
                title: title.into(),
                enabled: true,
                keywords: keyword
                    .map(|keyword| keyword.split('|').map(Into::into).collect())
                    .unwrap_or_default(),
                params: Vec::new(),
                help: None,
                help_run: None,
                hotkey: None,
                pin,
                icon: None,
                tags: vec![],
                os: [].into(),
                output: None,
                action: Action::Url {
                    url: "https://example.com".into(),
                },
            },
        }
    }

    fn ranked(commands: &[StoredCommand], usage: &Usage, query: &str) -> Vec<String> {
        Searcher::default()
            .rank(commands, usage, query)
            .into_iter()
            .map(|index| commands[index].id.clone())
            .collect()
    }

    fn used(counts: &[(&str, u32)]) -> Usage {
        let mut usage = Usage::default();
        for (id, times) in counts {
            for _ in 0..*times {
                usage.record(id);
            }
        }
        usage
    }

    #[test]
    fn empty_query_lists_pinned_then_most_used_then_by_title() {
        // Arrange
        let commands = [
            command("c", "Charlie", None, false),
            command("a", "alpha", None, false),
            command("p", "Zulu pinned", None, true),
            command("b", "Bravo", None, false),
        ];
        let usage = used(&[("b", 3), ("p", 1)]);

        // Act
        let order = ranked(&commands, &usage, "   ");

        // Assert
        assert_eq!(order, ["p", "b", "a", "c"]);
    }

    #[test]
    fn exact_keyword_beats_keyword_prefix_beats_title_match() {
        // Arrange
        let commands = [
            command("title", "dep tracker", None, false),
            command("prefix", "Something", Some("deploy"), false),
            command("exact", "Other thing", Some("dep"), false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "DEP");

        // Assert
        assert_eq!(order, ["exact", "prefix", "title"]);
    }

    #[test]
    fn commands_that_do_not_match_are_left_out() {
        // Arrange
        let commands = [
            command("a", "Deploy blog", Some("deploy"), false),
            command("b", "Open Slack", None, false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "blog");

        // Assert
        assert_eq!(order, ["a"]);
    }

    #[test]
    fn letters_may_be_scattered_and_words_may_come_in_any_order() {
        // Arrange
        let commands = [
            command("a", "Deploy blog", None, false),
            command("b", "Open Slack", None, false),
        ];

        // Act
        let scattered = ranked(&commands, &Usage::default(), "dpblg");
        let reordered = ranked(&commands, &Usage::default(), "blog deploy");

        // Assert
        assert_eq!(scattered, ["a"]);
        assert_eq!(reordered, ["a"]);
    }

    #[test]
    fn closer_match_comes_first_and_use_breaks_ties() {
        // Arrange
        let commands = [
            command("far", "Describe every pull request", None, false),
            command("near", "Deploy", None, false),
            command("twin-a", "Open staging", None, false),
            command("twin-b", "Open staging", None, false),
        ];
        let usage = used(&[("twin-b", 2)]);

        // Act
        let by_quality = ranked(&commands, &usage, "dep");
        let by_use = ranked(&commands, &usage, "staging");

        // Assert
        assert_eq!(by_quality, ["near", "far"]);
        assert_eq!(by_use, ["twin-b", "twin-a"]);
    }

    #[test]
    fn any_of_the_keywords_counts_as_the_keyword() {
        // Arrange: aliases carried over from Alfred's `a||b`. The second alias is also ranked first.
        let commands = [
            command("title", "today report", None, false),
            command("alias", "日付を貼る", Some("今日|today"), false),
            command("prefix", "Toggle", Some("tomorrow|todayish"), false),
        ];

        // Act
        let exact = ranked(&commands, &Usage::default(), "today");
        let first = ranked(&commands, &Usage::default(), "今日");

        // Assert
        assert_eq!(exact, ["alias", "prefix", "title"]);
        assert_eq!(first, ["alias"]);
    }

    #[test]
    fn among_keyword_matches_the_most_used_comes_first() {
        // Arrange
        let commands = [
            command("a", "Alpha", Some("deploy-a"), false),
            command("b", "Beta", Some("deploy-b"), false),
        ];

        // Act
        let order = ranked(&commands, &used(&[("b", 1)]), "deploy");

        // Assert
        assert_eq!(order, ["b", "a"]);
    }

    #[test]
    fn japanese_titles_are_searchable() {
        // Arrange
        let commands = [
            command("a", "ブログをデプロイ", None, false),
            command("b", "管理画面を開く", None, false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "デプロイ");

        // Assert
        assert_eq!(order, ["a"]);
    }

    #[test]
    fn punctuation_in_the_query_has_no_special_meaning() {
        // Arrange: in fzf syntax, `!blog` means "does not contain blog".
        let commands = [
            command("a", "Deploy blog", None, false),
            command("b", "Run !important", None, false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "!blog");

        // Assert
        assert_eq!(order, ["a"]);
    }

    #[test]
    fn symbols_in_the_query_are_not_needed_in_the_name() {
        // Arrange
        let commands = [
            command("hub", "GitHub", None, false),
            command("other", "Open Slack", None, false),
        ];

        // Act
        let hyphen = ranked(&commands, &Usage::default(), "git-hub");
        let dotted = ranked(&commands, &Usage::default(), "g.i.t hub!");

        // Assert
        assert_eq!(hyphen, ["hub"]);
        assert_eq!(dotted, ["hub"]);
    }

    #[test]
    fn a_name_that_has_the_typed_symbols_ranks_above_one_that_only_has_the_letters() {
        // Arrange: without the symbols both match `notepad` equally, and the title order would put `plain` first.
        let commands = [
            command("plain", "Notepad", None, false),
            command("plus", "Notepad++", None, false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "notepad++");

        // Assert
        assert_eq!(order, ["plus", "plain"]);
    }

    #[test]
    fn a_query_of_only_symbols_is_matched_as_typed() {
        // Arrange: with its symbols dropped the query is empty, which would be the start of every keyword.
        let commands = [
            command("keyword", "Deploy", Some("deploy"), false),
            command("bang", "Run !!", None, false),
            command("help", "Help", Some("??"), false),
        ];

        // Act
        let bangs = ranked(&commands, &Usage::default(), "!!");
        let question = ranked(&commands, &Usage::default(), "?");

        // Assert
        assert_eq!(bangs, ["bang"]);
        assert_eq!(question, ["help"]);
    }

    #[test]
    fn any_whitespace_separates_words() {
        // Arrange: a full-width space, as a Japanese input method types it.
        let commands = [
            command("a", "ブログをデプロイ", None, false),
            command("b", "管理画面を開く", None, false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "デプロイ\u{3000}ブログ");

        // Assert
        assert_eq!(order, ["a"]);
    }

    #[test]
    fn a_keyword_matches_without_its_spaces_and_symbols_and_beats_a_keyword_prefix() {
        // Arrange: `longer` is used more, so it would come first if `log` only counted as a prefix or a fuzzy match.
        let commands = [
            command("title", "gitlog viewer", None, false),
            command("longer", "Logger", Some("gitlogger"), false),
            command("log", "Log", Some("git-log"), false),
        ];
        let usage = used(&[("longer", 3)]);

        // Act
        let joined = ranked(&commands, &usage, "gitlog");
        let spaced = ranked(&commands, &usage, "Git  Log");
        let underscored = ranked(&commands, &usage, "git_log");

        // Assert
        assert_eq!(joined, ["log", "longer", "title"]);
        assert_eq!(spaced, ["log", "longer", "title"]);
        assert_eq!(underscored, ["log", "longer", "title"]);
    }

    #[test]
    fn a_keyword_typed_as_written_beats_one_that_is_the_same_without_symbols() {
        // Arrange: the other command is used more each time, so only the tier can put the typed one first.
        let commands = [
            command("c", "C reference", Some("c"), false),
            command("cpp", "C++ reference", Some("c++"), false),
        ];

        // Act
        let plus = ranked(&commands, &used(&[("c", 3)]), "c++");
        let plain = ranked(&commands, &used(&[("cpp", 3)]), "c");

        // Assert
        assert_eq!(plus, ["cpp", "c"]);
        assert_eq!(plain, ["c", "cpp"]);
    }

    #[test]
    fn a_keyword_that_starts_with_the_typed_symbol_beats_one_that_is_the_same_without_it() {
        // Arrange: `git` and `hub` are used more, so only the tier can put `log` first.
        let commands = [
            command("git", "Git", Some("git"), false),
            command("hub", "Hub", Some("github"), false),
            command("log", "Log", Some("git-log"), false),
        ];
        let usage = used(&[("git", 3), ("hub", 2)]);

        // Act
        let dash = ranked(&commands, &usage, "git-");
        let plain = ranked(&commands, &usage, "git");

        // Assert
        assert_eq!(dash, ["log", "git", "hub"]);
        assert_eq!(plain, ["git", "hub", "log"]);
    }

    #[test]
    fn a_keyword_of_only_letters_is_compared_as_before() {
        // Arrange: `İ` in lower case is `i` and a combining dot. Dropping the dot would make it the same as `i`
        // and lift `dotted` above `iris`, which is used more.
        let commands = [
            command("dotted", "Dotted", Some("İ"), false),
            command("iris", "Iris", Some("iris"), false),
        ];
        let usage = used(&[("iris", 2)]);

        // Act
        let order = ranked(&commands, &usage, "I");

        // Assert
        assert_eq!(order, ["iris", "dotted"]);
    }

    #[test]
    fn a_keyword_prefix_ignores_spaces_and_symbols() {
        // Arrange
        let commands = [
            command("title", "My apple pie", None, false),
            command("prefix", "Something", Some("my-application"), false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "my app");

        // Assert
        assert_eq!(order, ["prefix", "title"]);
    }

    fn with_param(mut stored: StoredCommand) -> StoredCommand {
        stored.command.params = vec![crate::Param {
            name: "q".into(),
            required: false,
            raw: false,
        }];
        stored
    }

    #[test]
    fn a_keyword_followed_by_values_ranks_its_command_first_then_the_usual_matches() {
        // Arrange: `google chrome` is both a search for "chrome" and the title of an app.
        let commands = [
            command("chrome", "Google Chrome", None, false),
            with_param(command("google", "Google search", Some("google"), false)),
            command("plain", "Google maps", Some("google"), false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "Google chrome");

        // Assert
        assert_eq!(order, ["google", "chrome"]);
    }

    #[test]
    fn a_keyword_without_values_ranks_as_usual_and_a_command_without_params_takes_no_values() {
        // Arrange
        let commands = [
            with_param(command("search", "Search", Some("s"), false)),
            command("plain", "Plain", Some("p"), false),
        ];

        // Act / Assert
        assert_eq!(ranked(&commands, &Usage::default(), "s "), ["search"]);
        assert_eq!(ranked(&commands, &Usage::default(), "p x"), Vec::<String>::new());
    }

    #[test]
    fn an_exact_keyword_with_a_space_ranks_above_a_shorter_keyword_taking_values() {
        // Arrange
        let commands = [
            with_param(command("git", "Git", Some("git"), false)),
            command("log", "Git log", Some("git log"), false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "git log");

        // Assert
        assert_eq!(order, ["log", "git"]);
    }

    #[test]
    fn values_after_a_keyword_come_before_a_keyword_that_matches_without_the_space() {
        // Arrange: Enter runs the first row, and `g mail` must stay a search for "mail".
        let commands = [
            command("gmail", "Gmail", Some("gmail"), false),
            with_param(command("search", "Search", Some("g"), false)),
        ];
        let usage = used(&[("gmail", 5)]);

        // Act
        let spaced = ranked(&commands, &usage, "g mail");
        let joined = ranked(&commands, &usage, "g-mail");

        // Assert
        assert_eq!(spaced, ["search", "gmail"]);
        assert_eq!(joined, ["gmail"]);
    }

    #[test]
    fn an_alias_finds_an_app_but_never_outranks_a_keyword() {
        // Arrange
        let mut notepad = command("notepad", "メモ帳", None, false);
        notepad.aliases = vec!["Notepad".into()];
        let commands = [notepad, command("mine", "My notes", Some("notepad"), false)];
        let usage = used(&[("notepad", 5)]);

        // Act / Assert
        assert_eq!(ranked(&commands, &usage, "notepad"), ["mine", "notepad"]);
        assert_eq!(ranked(&commands, &usage, "メモ"), ["notepad"]);
    }
}
