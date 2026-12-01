//! What the app's binary does when it is given arguments instead of being started as the app.
//!
//! `check` reports the problems in the configuration files, for someone who edited them and cannot look at the
//! launcher (an agent, a script). It reads them the way the app does ([`Session`]) and applies the app's hotkey rules
//! ([`hotkeys::wanted`]), so it cannot disagree with what the launcher shows.

use crate::hotkeys;
use crate::session::Session;
use flintkey_core::{Os, paths};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const BINARY: &str = "flintkey-desktop";

/// The request could not be carried out (as opposed to: it was, and found problems).
const STATUS_FAILED: u8 = 2;

/// Every word this binary answers. One of these anywhere in the arguments means a command-line request.
const REQUESTS: [&str; 6] = ["check", "help", "--help", "-h", "--version", "-V"];

#[derive(Debug, PartialEq, Eq)]
pub enum Invocation {
    /// Start the app, or have the running one show its launcher.
    App,
    Check,
    Help,
    Version,
    /// Arguments that ask for something this binary does not do. Holds what to tell the caller.
    Mistake(String),
}

pub fn invocation(args: &[String]) -> Invocation {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => Invocation::App,
        ["check"] => Invocation::Check,
        ["help" | "--help" | "-h"] => Invocation::Help,
        ["--version" | "-V"] => Invocation::Version,
        // A request with anything around it (`check x`, `--json check`, `--help x`) is still someone asking this
        // binary for output. Starting the app instead would pop the launcher up over whatever the user is typing,
        // and never return to the caller.
        [first, ..] => match args.iter().find(|arg| REQUESTS.contains(arg)) {
            Some(request) => Invocation::Mistake(format!("`{request}` must be the only argument")),
            // Flags this binary does not know are left to the app: whatever starts it may pass its own (macOS
            // debugging tools pass `-NSDocumentRevisionsDebugMode YES`), and refusing them would keep the app from
            // starting.
            None if first.starts_with('-') => Invocation::App,
            None => Invocation::Mistake(format!("unknown command `{first}`")),
        },
    }
}

/// What `check` found.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub config_dir: PathBuf,
    /// Whether anything is at `config_dir`. The app treats a missing folder as an empty configuration. To someone
    /// checking, it more likely means the wrong folder, so the report says so.
    pub exists: bool,
    pub command_files: usize,
    pub problems: Vec<String>,
    /// Allowed but likely a mistake. They do not change the exit status.
    pub warnings: Vec<String>,
}

/// Reads the configuration in `config_dir` as the app would on `os`, and collects what it would report: first the
/// hotkeys that cannot be read or are taken twice, then the problems in the files. Writes nothing.
///
/// A hotkey another application holds is not found: that only shows when the app registers it.
pub fn check(config_dir: PathBuf, state_dir: &Path, home: PathBuf, os: Os) -> Report {
    let exists = config_dir.exists();
    // Said here rather than left to the errors of reading inside it: Windows reports those as "not found", which
    // reading takes for an empty configuration.
    if exists && !config_dir.is_dir() {
        return Report {
            config_dir,
            exists,
            command_files: 0,
            problems: vec!["the configuration folder is not a folder".into()],
            warnings: Vec::new(),
        };
    }
    // Neither apps nor built-in commands can have a problem, so the Applications folders are not read.
    let mut session = Session::new(config_dir.clone(), state_dir, home, os)
        .with_app_folders(Vec::new())
        .without_system();
    session.reload_settings();
    session.reload();
    let mut problems = hotkeys::wanted(&session.settings().hotkey, &session.hotkeys()).problems;
    problems.extend(session.problems());
    Report {
        config_dir,
        exists,
        command_files: session.command_files(),
        problems,
        warnings: session.warnings().to_vec(),
    }
}

impl Report {
    /// 0 when the configuration has no problems, 1 when it has.
    pub fn status(&self) -> u8 {
        u8::from(!self.problems.is_empty())
    }

    /// The folder that was checked, then one line per problem, one line per warning, then the counts.
    pub fn text(&self) -> String {
        let folder = self.config_dir.display();
        let mut out = if self.exists {
            format!("{folder}: {}\n", counted(self.command_files, "command file"))
        } else {
            format!("{folder}: the folder does not exist\n")
        };
        for problem in &self.problems {
            out.push_str(problem);
            out.push('\n');
        }
        for warning in &self.warnings {
            out.push_str(&format!("warning: {warning}\n"));
        }
        out.push_str(&match self.problems.len() {
            0 => "no problems".to_string(),
            count => counted(count, "problem"),
        });
        if !self.warnings.is_empty() {
            out.push_str(&format!(", {}", counted(self.warnings.len(), "warning")));
        }
        out.push('\n');
        out
    }
}

fn counted(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

fn help() -> String {
    format!(
        "Flintkey {version}

Usage:
  {BINARY}             start the app; if it is already running, show its launcher
  {BINARY} check       check the configuration files
  {BINARY} --help
  {BINARY} --version

check reads settings.yaml, icons.yaml and commands/*.yaml in the configuration folder
(~/.config/flintkey, or the folder in FLINTKEY_CONFIG_DIR) and prints, one per line, the problems
the app would report for them on this machine: values that are not valid, icon values that are
not allowed, and hotkeys that cannot be read or are used twice. Then, as `warning:` lines, what is
allowed but likely a mistake, such as a parameter placed where its value cannot be quoted.

It does not start the app, writes nothing and runs no command. It cannot tell whether the OS
will accept a hotkey (another application may hold it) or whether an icon's image loads; only
the running app finds that out.

Exit status: 0 no problems (warnings or not), 1 problems found, {STATUS_FAILED} the check could not be done or printed.
",
        version = env!("CARGO_PKG_VERSION"),
    )
}

/// Answers a command-line request. `None` if there is none and the app should start.
pub fn run(args: &[String]) -> Option<ExitCode> {
    let (text, status) = match invocation(args) {
        Invocation::App => return None,
        Invocation::Help => (help(), 0),
        Invocation::Version => (format!("Flintkey {}\n", env!("CARGO_PKG_VERSION")), 0),
        Invocation::Mistake(message) => {
            eprintln!("{message}\nRun `{BINARY} --help` for the commands.");
            return Some(ExitCode::from(STATUS_FAILED));
        }
        Invocation::Check => match (std::env::home_dir(), paths::config_dir(), paths::state_dir()) {
            (Some(home), Some(config_dir), Some(state_dir)) => {
                let report = check(config_dir, &state_dir, home, Os::current());
                (report.text(), report.status())
            }
            _ => {
                eprintln!("no home directory");
                return Some(ExitCode::from(STATUS_FAILED));
            }
        },
    };
    Some(ExitCode::from(match print(&text) {
        Ok(()) => status,
        Err(error) => {
            eprintln!("could not write to standard output: {error}");
            STATUS_FAILED
        }
    }))
}

/// Writes to standard output. A reader that went away (`check | head -1`) is not a failure: the status is still
/// the answer, and `print!` would panic there.
fn print(text: &str) -> io::Result<()> {
    let mut out = io::stdout();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;
    use tempfile::TempDir;

    struct Fixture {
        dir: TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = TempDir::new().unwrap();
            fs::create_dir_all(dir.path().join("config/commands")).unwrap();
            Self { dir }
        }

        fn config(&self) -> PathBuf {
            self.dir.path().join("config")
        }

        fn write(&self, relative: &str, source: &str) {
            fs::write(self.config().join(relative), source).unwrap();
        }

        fn url_command(&self, id: &str, extra: &str) {
            self.write(
                &format!("commands/{id}.yaml"),
                &format!("title: {id}\ntype: url\nurl: https://example.com/{id}\n{extra}"),
            );
        }

        fn check(&self, os: Os) -> Report {
            check(
                self.config(),
                &self.dir.path().join("state"),
                PathBuf::from("/Users/me"),
                os,
            )
        }

        /// Every file under the temporary folder with its contents, and every folder.
        fn tree(&self) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
            fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
                for entry in fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        out.insert(path.clone(), None);
                        walk(&path, out);
                    } else {
                        out.insert(path.clone(), Some(fs::read(&path).unwrap()));
                    }
                }
            }
            let mut out = BTreeMap::new();
            walk(self.dir.path(), &mut out);
            out
        }
    }

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_configuration_without_problems_reports_none() {
        // Arrange
        let fixture = Fixture::new();
        fixture.write("settings.yaml", "hotkey: alt+space\nwindow:\n  display: primary\n");
        fixture.write(
            "icons.yaml",
            "icons:\n  - name: work\n    path: work.png\ntags:\n  blog: work\n",
        );
        fixture.url_command("docs", "hotkey: ctrl+alt+d\nicon: work\ntags: [blog]\n");
        fixture.url_command("wiki", "hotkey: ctrl+alt+w\n");

        // Act
        let report = fixture.check(Os::Macos);

        // Assert
        assert_eq!(
            report,
            Report {
                config_dir: fixture.config(),
                exists: true,
                command_files: 2,
                problems: vec![],
                warnings: vec![],
            }
        );
        assert_eq!(report.status(), 0);
    }

    #[test]
    fn problems_in_every_file_are_reported_hotkeys_first() {
        // Arrange
        let fixture = Fixture::new();
        fixture.write("settings.yaml", "window:\n  display: left\n");
        fixture.write("icons.yaml", "icons:\n  - name: work\n");
        fixture.write("commands/broken.yaml", "title: Broken\ntype: url\n");
        fixture.url_command("outside", "icon: ../outside.png\nhotkey: a\n");

        // Act
        let report = fixture.check(Os::Macos);

        // Assert
        assert_eq!(
            report.problems,
            [
                "commands/outside.yaml: hotkey `a`: needs a modifier key; on its own it would fire while typing in \
                 other applications",
                "settings.yaml: line 2, column 12: unknown display `left` (expected one of: cursor, primary)",
                "commands/broken.yaml: line 2, column 7: type `url` needs `url`",
                "icons.yaml: line 2, column 11: icon `work` needs one of `path` or `url`",
                "commands/outside.yaml: icon `../outside.png`: a path in the icons folder may not contain `..` or `.`; \
                 write a full path for a file elsewhere",
            ]
        );
        assert_eq!(report.command_files, 2);
        assert_eq!(report.status(), 1);
    }

    #[test]
    fn hotkeys_the_app_would_refuse_are_reported() {
        // Arrange: `alt+space` is the launcher's hotkey when settings.yaml does not set one.
        let fixture = Fixture::new();
        fixture.url_command("a-first", "hotkey: ctrl+alt+c\n");
        fixture.url_command("b-same", "hotkey: Control+Alt+KeyC\n");
        fixture.url_command("c-launcher", "hotkey: alt+space\n");
        fixture.url_command("d-bare", "hotkey: a\n");
        fixture.url_command("e-unreadable", "hotkey: ctrl+nosuchkey\n");

        // Act
        let report = fixture.check(Os::Macos);

        // Assert
        assert_eq!(report.problems.len(), 4, "{:?}", report.problems);
        assert_eq!(
            report.problems[..3],
            [
                "commands/b-same.yaml: hotkey `Control+Alt+KeyC` is already used by `a-first`",
                "commands/c-launcher.yaml: hotkey `alt+space` is already the launcher's hotkey",
                "commands/d-bare.yaml: hotkey `a`: needs a modifier key; on its own it would fire while typing in other \
                 applications",
            ]
        );
        assert!(
            report.problems[3].starts_with("commands/e-unreadable.yaml: hotkey `ctrl+nosuchkey`: "),
            "{:?}",
            report.problems
        );
    }

    #[test]
    fn an_unreadable_launcher_hotkey_is_reported() {
        // Arrange
        let fixture = Fixture::new();
        fixture.write("settings.yaml", "hotkey: space\n");

        // Act
        let report = fixture.check(Os::Macos);

        // Assert
        assert_eq!(
            report.problems,
            ["hotkey `space`: needs a modifier key; on its own it would fire while typing in other applications"]
        );
    }

    #[test]
    fn hotkeys_of_commands_this_machine_does_not_list_are_left_alone_as_in_the_app() {
        // Arrange: both would collide with `docs` if they were listed here.
        let fixture = Fixture::new();
        fixture.url_command("docs", "hotkey: ctrl+alt+d\n");
        fixture.url_command("off", "hotkey: ctrl+alt+d\nenabled: false\n");
        fixture.url_command("windows-only", "hotkey: ctrl+alt+d\nwhen:\n  os: windows\n");

        // Act
        let on_macos = fixture.check(Os::Macos);
        let on_windows = fixture.check(Os::Windows);

        // Assert
        assert_eq!(on_macos.problems, Vec::<String>::new());
        assert_eq!(on_macos.command_files, 3);
        assert_eq!(
            on_windows.problems,
            ["commands/windows-only.yaml: hotkey `ctrl+alt+d` is already used by `docs`"]
        );
    }

    #[test]
    fn a_missing_folder_is_said_to_be_missing_and_is_not_created() {
        // Arrange
        let dir = TempDir::new().unwrap();
        let config = dir.path().join("nowhere");

        // Act
        let report = check(
            config.clone(),
            &dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Macos,
        );

        // Assert
        assert_eq!(
            report,
            Report {
                config_dir: config.clone(),
                exists: false,
                command_files: 0,
                problems: vec![],
                warnings: vec![],
            }
        );
        assert_eq!(
            report.text(),
            format!("{}: the folder does not exist\nno problems\n", config.display())
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn checking_changes_nothing_on_disk() {
        // Arrange: a configuration with problems, in files the app's own saving would rewrite.
        let fixture = Fixture::new();
        fixture.write(
            "settings.yaml",
            "# mine\nhotkey:   'alt+space'\nwindow:\n  display: left\n",
        );
        fixture.write("commands/broken.yaml", "title: Broken\n");
        fixture.url_command("docs", "hotkey: a\n");
        let before = fixture.tree();

        // Act
        let report = fixture.check(Os::Macos);

        // Assert
        assert_eq!(report.status(), 1);
        assert_eq!(fixture.tree(), before);
    }

    #[test]
    fn the_text_names_the_folder_lists_the_problems_and_counts_them() {
        // Arrange
        let report = |command_files, problems: &[&str]| Report {
            config_dir: PathBuf::from("/home/me/.config/flintkey"),
            exists: true,
            command_files,
            problems: problems.iter().map(ToString::to_string).collect(),
            warnings: vec![],
        };

        // Act / Assert
        assert_eq!(
            report(1, &[]).text(),
            "/home/me/.config/flintkey: 1 command file\nno problems\n"
        );
        assert_eq!(
            report(12, &["settings.yaml: line 1, column 9: `hotkey` must not be empty"]).text(),
            "/home/me/.config/flintkey: 12 command files\n\
             settings.yaml: line 1, column 9: `hotkey` must not be empty\n\
             1 problem\n"
        );
        assert_eq!(
            report(0, &["one", "two"]).text(),
            "/home/me/.config/flintkey: 0 command files\none\ntwo\n2 problems\n"
        );
    }

    #[test]
    fn warnings_are_listed_after_the_problems_and_do_not_change_the_status() {
        // Arrange
        let dir = TempDir::new().unwrap();
        let config = dir.path().join("config");
        fs::create_dir_all(config.join("commands")).unwrap();
        fs::write(
            config.join("commands/find.yaml"),
            "title: Find\nkeyword: f\nparams:\n  - name: q\ntype: script\nrun: open \"$(mdfind {q})\"\nwhen:\n  os: macos\n",
        )
        .unwrap();

        // Act
        let report = check(
            config.clone(),
            &dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Macos,
        );

        // Assert
        assert_eq!(
            report.text(),
            format!(
                "{}: 1 command file\nwarning: commands/find.yaml: `{{q}}` is inside `$(…)` within double quotes in `run`: Flintkey cannot quote a value there, so text in it such as `;` or `$(…)` may run as a command\nno problems, 1 warning\n",
                config.display()
            )
        );
        assert_eq!(report.status(), 0);
    }

    #[test]
    fn something_that_is_not_a_folder_is_a_problem_and_is_not_said_to_be_missing() {
        // Arrange: `FLINTKEY_CONFIG_DIR` pointing at a file.
        let dir = TempDir::new().unwrap();
        let config = dir.path().join("config");
        fs::write(&config, "hotkey: alt+space\n").unwrap();

        // Act
        let report = check(
            config.clone(),
            &dir.path().join("state"),
            PathBuf::from("/Users/me"),
            Os::Macos,
        );

        // Assert
        assert_eq!(
            report.text(),
            format!(
                "{}: 0 command files\nthe configuration folder is not a folder\n1 problem\n",
                config.display()
            )
        );
        assert_eq!(report.status(), 1);
    }

    #[test]
    fn no_arguments_and_unknown_flags_start_the_app() {
        for words in [&[][..], &["--unknown"], &["-NSDocumentRevisionsDebugMode", "YES"]] {
            // Act / Assert
            assert_eq!(invocation(&args(words)), Invocation::App, "{words:?}");
        }
    }

    #[test]
    fn commands_and_their_flags_are_recognized() {
        // Act / Assert
        assert_eq!(invocation(&args(&["check"])), Invocation::Check);
        for word in ["help", "--help", "-h"] {
            assert_eq!(invocation(&args(&[word])), Invocation::Help, "{word}");
        }
        for word in ["--version", "-V"] {
            assert_eq!(invocation(&args(&[word])), Invocation::Version, "{word}");
        }
    }

    #[test]
    fn a_word_that_is_not_a_command_is_refused_instead_of_starting_the_app() {
        // Act / Assert
        assert_eq!(
            invocation(&args(&["chek"])),
            Invocation::Mistake("unknown command `chek`".into())
        );
        assert_eq!(
            invocation(&args(&["list", "--all"])),
            Invocation::Mistake("unknown command `list`".into())
        );
    }

    #[test]
    fn a_request_with_anything_around_it_is_refused_instead_of_starting_the_app() {
        for (words, request) in [
            (&["check", "commands/docs.yaml"][..], "check"),
            (&["check", "--help"], "check"),
            (&["--json", "check"], "check"),
            (&["--", "check"], "check"),
            (&["--help", "check"], "--help"),
            (&["-h", "x"], "-h"),
            (&["--version", "x"], "--version"),
            (&["-V", "--json"], "-V"),
            (&["--verbose", "--version"], "--version"),
            (&["help", "check"], "help"),
        ] {
            // Act / Assert
            assert_eq!(
                invocation(&args(words)),
                Invocation::Mistake(format!("`{request}` must be the only argument")),
                "{words:?}"
            );
        }
    }
}
