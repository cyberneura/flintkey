//! What becomes of a script's output (`output` of a `script` command) once the script has ended.

use crate::help::{self, Ran};
use flintkey_core::Output;
use serde::Serialize;
use std::time::Duration;

/// How long a script with `output` may take. Long enough for a deploy; one that waits for something that never comes
/// (a password, a lock) still ends, and says so.
pub const LIMIT: Duration = Duration::from_secs(10 * 60);

/// Output to show in the launcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    /// Tells it from the others in [`Waiting`], which sets it.
    pub id: u64,
    /// The command's title.
    pub title: String,
    /// What to show. Empty when the script printed nothing.
    pub text: String,
    /// The whole output, when `text` had to be cut: what copying copies.
    pub full: Option<String>,
}

/// Output waiting to be shown. The page gets all of it each time it asks, and says how much of it is on the screen:
/// an answer that arrives after the window was hidden shows nothing, so that output waits for the next showing.
#[derive(Default)]
pub struct Waiting {
    /// Oldest first.
    list: Vec<Shown>,
    /// How many of them, from the first, the page has shown.
    seen: usize,
    /// How many were ever added.
    added: u64,
}

impl Waiting {
    pub fn add(&mut self, shown: Shown) {
        self.added += 1;
        self.list.push(Shown {
            id: self.added,
            ..shown
        });
    }

    pub fn all(&self) -> Vec<Shown> {
        self.list.clone()
    }

    /// The page shows output `last` and those before it. Named rather than counted: by the time this arrives, the window
    /// may have been hidden and the list have changed.
    pub fn seen(&mut self, last: u64) {
        let count = self.list.partition_point(|shown| shown.id <= last);
        self.seen = self.seen.max(count);
    }

    /// The window was hidden: what was on the screen is done with.
    pub fn drop_seen(&mut self) {
        self.list.drain(..self.seen);
        self.seen = 0;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Finished {
    Show(Shown),
    Copy(String),
}

/// What to do with what the script left, or why it counts as failed.
pub fn finish(output: Output, title: &str, ran: &Ran) -> Result<Finished, String> {
    if let Some(status) = ran.status
        && !status.success()
    {
        let said = help::clean(&ran.stderr);
        return Err(if said.trim().is_empty() {
            format!("failed ({status})")
        } else {
            format!("failed ({status}):\n{said}")
        });
    }
    match output {
        Output::Show => {
            // Many tools report to standard error even when all went well.
            let (mut raw, mut plain) = (&ran.stdout, help::plain(&ran.stdout));
            if plain.trim().is_empty() {
                (raw, plain) = (&ran.stderr, help::plain(&ran.stderr));
            }
            let text = help::shorten(&plain);
            let plain = plain.trim_end();
            Ok(Finished::Show(Shown {
                id: 0,
                title: title.to_string(),
                full: (text != plain && !help::was_cut(raw)).then(|| plain.to_string()),
                text,
            }))
        }
        Output::Copy => {
            // Something else reaped the script: it may have failed.
            if ran.status.is_none() {
                return Err("ended without telling whether it worked; nothing was copied".to_string());
            }
            // Part of a value, or one with characters replaced, would be pasted as if it were the whole.
            if help::was_cut(&ran.stdout) {
                return Err(format!(
                    "printed more than {} KB; nothing was copied",
                    help::MAX_READ / 1024
                ));
            }
            if !ran.whole {
                return Err("left something running that kept its output open; nothing was copied".to_string());
            }
            if std::str::from_utf8(&ran.stdout).is_err() {
                return Err("printed something other than UTF-8 text; nothing was copied".to_string());
            }
            let text = help::plain(&ran.stdout);
            let text = text.trim_end_matches('\n');
            if text.is_empty() {
                return Err("printed nothing to copy".to_string());
            }
            Ok(Finished::Copy(text.to_string()))
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    fn ran(code: i32, stdout: &str, stderr: &str) -> Ran {
        Ran {
            stdout: stdout.into(),
            stderr: stderr.into(),
            whole: true,
            status: Some(ExitStatus::from_raw(code << 8)),
        }
    }

    fn shown(ran: &Ran) -> Shown {
        match finish(Output::Show, "Deploy", ran) {
            Ok(Finished::Show(shown)) => shown,
            other => panic!("expected output to show, got {other:?}"),
        }
    }

    #[test]
    fn copy_takes_standard_output_without_its_last_newlines() {
        for (printed, copied) in [
            ("203.0.113.5\n", "203.0.113.5"),
            ("a\nb\n\n", "a\nb"),
            ("  kept  \n", "  kept  "),
            ("a\r\nb\r\n", "a\nb"),
            ("\u{1b}[32mgreen\u{1b}[0m\n", "green"),
        ] {
            // Act
            let finished = finish(Output::Copy, "IP", &ran(0, printed, "a warning"));

            // Assert
            assert_eq!(finished, Ok(Finished::Copy(copied.to_string())), "{printed:?}");
        }
    }

    #[test]
    fn copy_leaves_the_clipboard_alone_when_there_is_no_whole_text_to_copy() {
        // Arrange
        let cut = Ran {
            stdout: vec![b'a'; help::MAX_READ + 1],
            ..ran(0, "", "")
        };
        let binary = Ran {
            stdout: vec![0xff, 0xfe, b'a'],
            ..ran(0, "", "")
        };

        let held_open = Ran {
            whole: false,
            ..ran(0, "half of it", "")
        };
        let unknown = Ran {
            status: None,
            ..ran(0, "perhaps", "")
        };

        for (ran, reason) in [
            (ran(0, "\n", "only a warning"), "printed nothing"),
            (held_open, "kept its output open"),
            (unknown, "without telling"),
            (cut, "more than"),
            (binary, "UTF-8"),
        ] {
            // Act
            let error = finish(Output::Copy, "IP", &ran).unwrap_err();

            // Assert
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn output_waits_until_a_showing_in_which_it_was_on_the_screen_ends() {
        // Arrange
        let mut waiting = Waiting::default();
        let titles = |waiting: &Waiting| waiting.all().into_iter().map(|shown| shown.text).collect::<Vec<_>>();
        waiting.add(shown(&ran(0, "a", "")));
        waiting.add(shown(&ran(0, "b", "")));

        // Act: hidden before the page showed anything, then after it showed the first two of three.
        waiting.drop_seen();
        let kept = titles(&waiting);
        waiting.seen(2);
        waiting.add(shown(&ran(0, "c", "")));
        waiting.drop_seen();
        let left = titles(&waiting);
        waiting.drop_seen();

        // Assert
        assert_eq!(kept, ["a", "b"]);
        assert_eq!(left, ["c"]);
        assert_eq!(titles(&waiting), ["c"]);
    }

    #[test]
    fn a_late_word_that_output_was_shown_does_not_cover_newer_output() {
        // Arrange: a and b are on the screen, but only a was reported when the window hid.
        let mut waiting = Waiting::default();
        for text in ["a", "b"] {
            waiting.add(shown(&ran(0, text, "")));
        }
        waiting.seen(1);
        waiting.drop_seen();
        waiting.add(shown(&ran(0, "c", "")));

        // Act
        waiting.seen(2);
        waiting.drop_seen();

        // Assert
        let left: Vec<_> = waiting.all().into_iter().map(|shown| shown.text).collect();
        assert_eq!(left, ["c"]);
    }

    #[test]
    fn show_takes_standard_error_only_when_nothing_else_was_printed() {
        assert_eq!(shown(&ran(0, "out\n", "err\n")).text, "out");
        assert_eq!(
            shown(&ran(0, "\n", "Everything up-to-date\n")).text,
            "Everything up-to-date"
        );
        assert_eq!(shown(&ran(0, "", "")).text, "");
    }

    #[test]
    fn long_output_is_cut_for_showing_and_kept_whole_for_copying() {
        // Arrange
        let long: String = (0..500).map(|line| format!("line {line}\n")).collect();

        // Act
        let short = shown(&ran(0, "short\n", ""));
        let long = shown(&ran(0, &long, ""));

        // Assert
        assert_eq!(short.full, None);
        assert!(long.text.ends_with('…'));
        assert!(long.full.unwrap().ends_with("line 499"));
    }

    #[test]
    fn a_failure_reports_standard_error_or_the_exit_status() {
        for output in Output::ALL {
            // Act
            let said = finish(
                output,
                "Deploy",
                &ran(3, "halfway\n", "\u{1b}[31mno such host\u{1b}[0m\n"),
            );
            let silent = finish(output, "Deploy", &ran(3, "halfway\n", ""));

            // Assert
            assert_eq!(said, Err("failed (exit status: 3):\nno such host".to_string()));
            assert_eq!(silent, Err("failed (exit status: 3)".to_string()));
        }
    }
}
