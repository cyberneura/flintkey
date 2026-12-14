//! Ranking commands against the typed query.
//!
//! The order is explainable. No order is stored in the config (an ordered list is the first thing
//! to conflict in Git). Commands are ranked by keyword match, match quality, pinning, and
//! usage count on this machine.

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
    KeywordPrefix,
    Fuzzy,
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
        // text, as it may also be a title with a space (`google chrome` next to a `google` search).
        let mut with_values: Vec<usize> = (0..commands.len())
            .filter(|&index| {
                let command = &commands[index].command;
                !command.params.is_empty()
                    && crate::params::after_keyword(&command.keywords, query).is_some_and(|rest| !rest.is_empty())
            })
            .collect();
        with_values.sort_by_cached_key(|&index| (uses(index), title_key(index)));

        // The query is matched literally. Word order does not matter, but `!` and `^` have no
        // special meaning as they do in fzf syntax.
        let pattern = Pattern::new(query, CaseMatching::Ignore, Normalization::Smart, AtomKind::Fuzzy);
        let lowered_query = query.to_lowercase();
        let mut matched: Vec<(Tier, Reverse<u32>, usize)> = Vec::new();
        for (index, stored) in commands.iter().enumerate() {
            let keywords: Vec<String> = stored.command.keywords.iter().map(|k| k.to_lowercase()).collect();
            let mut score = |text: &str| pattern.score(Utf32Str::new(text, &mut self.buffer), &mut self.matcher);
            let title_score = score(&stored.command.title);
            let fuzzy = keywords
                .iter()
                .chain(&stored.aliases)
                .filter_map(|name| score(name))
                .chain(title_score)
                .max();
            let tier = if keywords.contains(&lowered_query) {
                Some(Tier::KeywordExact)
            } else if keywords.iter().any(|keyword| keyword.starts_with(&lowered_query)) {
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
    fn punctuation_in_the_query_is_matched_literally() {
        // Arrange: in fzf syntax, `!blog` means "does not contain blog".
        let commands = [
            command("a", "Deploy blog", None, false),
            command("b", "Run !important", None, false),
        ];

        // Act
        let order = ranked(&commands, &Usage::default(), "!imp");

        // Assert
        assert_eq!(order, ["b"]);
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
