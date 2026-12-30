//! Quick translation (`flintkey_core::translate`): asking the translator the settings name (the API with curl, a CLI
//! or a script as a program with a time limit), and speaking the answer. Everything here waits on another program,
//! so call it off the main thread.

use crate::help::{self, Ran};
use flintkey_core::launch::{self, Machine, Plan, Process};
use flintkey_core::secrets::{OnePassword, SecretResolver};
use flintkey_core::translate::{self, KeySource, QuickTranslate, Translation, Translator};
use flintkey_core::{Action, Os};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Where the programs run, and what a script is started with.
pub struct Place<'a> {
    pub machine: Machine<'a>,
    /// A folder of the app's own (made when missing): the CLIs run there, so no project of the user's is in reach,
    /// and Codex's schema and answer files are kept there for the length of one translation.
    pub work_dir: &'a Path,
}

/// Translates `text` as `settings` say.
pub fn translate(settings: &QuickTranslate, text: &str, place: &Place) -> Result<Translation, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type something to translate".to_string());
    }
    if text.chars().count() > translate::MAX_TEXT {
        return Err(format!("The text is longer than {} characters", translate::MAX_TEXT));
    }
    if !settings.provider.runs_on(place.machine.os) {
        return Err(format!(
            "{} is part of macOS 27 and later; choose another `quick_translate.provider`",
            settings.provider.label()
        ));
    }
    match settings.provider {
        Translator::Anthropic => ask_api(settings, text),
        Translator::Claude => {
            let ran = run_cli(&translate::claude_arguments(settings), text, place, "Claude Code")?;
            // Claude Code reports a failure (not signed in, an unknown model) in its JSON, with a failing status.
            let printed = String::from_utf8_lossy(&ran.stdout);
            translate::parse_claude_output(&printed).map_err(|problem| failure(&ran, "Claude Code", problem))
        }
        Translator::Codex => ask_codex(settings, text, place),
        Translator::Fm => {
            if !Path::new(crate::agent::FM).exists() {
                return Err(format!(
                    "{} was not found. fm (Apple Foundation Models) is part of macOS 27 and later.",
                    crate::agent::FM
                ));
            }
            let process = Process {
                program: crate::agent::FM.to_string(),
                args: translate::fm_arguments(settings),
                cwd: Some(work_dir(place)?),
                env: Vec::new(),
            };
            let ran = succeeded(run(&process, text, "fm")?, "fm")?;
            translate::parse_translation(&String::from_utf8_lossy(&ran.stdout))
                .map_err(|problem| format!("fm {problem}"))
        }
        Translator::Script => {
            let run_line = settings.run.as_deref().ok_or(translate::NEEDS_RUN)?;
            let ran = succeeded(
                run(&script_process(run_line, settings, place)?, text, "The script")?,
                "The script",
            )?;
            translate::parse_script_output(&String::from_utf8_lossy(&ran.stdout))
        }
    }
}

/// The app's folder for the programs, made when missing. Returned as a full path with links resolved: the login
/// shell changes into it again by name, and Codex is told where its files are, so it must not depend on the folder
/// the app runs in.
fn work_dir(place: &Place) -> Result<PathBuf, String> {
    std::fs::create_dir_all(place.work_dir)
        .and_then(|()| std::fs::canonicalize(place.work_dir))
        .map_err(|error| format!("Could not open {}: {error}", place.work_dir.display()))
}

fn run(process: &Process, text: &str, what: &str) -> Result<Ran, String> {
    help::run(
        process,
        Some(text.as_bytes().to_vec()),
        Duration::from_secs(translate::PROGRAM_TIMEOUT_SECONDS),
        what,
    )
}

/// Runs a CLI (`arguments[0]`, found as the user's login shell finds it) with `input` on its standard input.
fn run_cli(arguments: &[String], input: &str, place: &Place, what: &str) -> Result<Ran, String> {
    let process = crate::agent::cli_process(&work_dir(place)?, arguments, &[]);
    run_found(&process, input, what)
}

/// Runs a process started through the login shell, and says so when the shell did not find its command.
fn run_found(process: &Process, input: &str, what: &str) -> Result<Ran, String> {
    let ran = run(process, input, what)?;
    // 127: the login shell did not find the command.
    if ran.status.and_then(|status| status.code()) == Some(127) {
        return Err(format!(
            "{what} was not found. Is it installed and on your login shell's PATH?"
        ));
    }
    Ok(ran)
}

/// `ran`, or why the program failed: what it wrote to standard error (its first line), or its status.
fn succeeded(ran: Ran, what: &str) -> Result<Ran, String> {
    match ran.status {
        Some(status) if !status.success() => {
            // fm before Apple's terms were agreed to on this Mac.
            if what == "fm" && status.code() == Some(crate::agent::FM_NOT_AGREED) {
                return Err(
                    "fm needs Apple's terms agreed to on this Mac first: run `sudo fm license` in a terminal."
                        .to_string(),
                );
            }
            Err(failure(
                &ran,
                what,
                format!("{what} failed ({status}) and printed nothing"),
            ))
        }
        _ => Ok(ran),
    }
}

/// The reason to show when `what` gave no translation: its own error message when it failed with one, `otherwise`
/// when it did not fail or said nothing.
fn failure(ran: &Ran, what: &str, otherwise: String) -> String {
    let failed = ran.status.is_some_and(|status| !status.success());
    let said = help::clean(&ran.stderr);
    match said.lines().find(|line| !line.trim().is_empty()) {
        Some(line) if failed => format!("{what} failed: {}", line.trim()),
        _ => otherwise,
    }
}

/// The user's script, started like a `type: script` command, with the two languages in its environment.
fn script_process(run_line: &str, settings: &QuickTranslate, place: &Place) -> Result<Process, String> {
    let [first, second] = settings
        .languages
        .each_ref()
        .map(|language| translate::language_name(language));
    let action = Action::Script {
        run: run_line.to_string(),
        cwd: None,
        env: [
            ("FLINTKEY_FIRST_LANGUAGE".to_string(), first.to_string()),
            ("FLINTKEY_SECOND_LANGUAGE".to_string(), second.to_string()),
        ]
        .into(),
    };
    match launch::plan(&action, &place.machine).map_err(|error| error.to_string())? {
        Plan::Spawn(process) => Ok(process),
        Plan::Open { .. } => Err("The script cannot be started".to_string()),
    }
}

/// Numbers Codex's folders, so two translations at once do not share one.
static CODEX_RUNS: AtomicU64 = AtomicU64::new(0);

/// Codex takes the schema from a file and writes its answer to one. Both live in a folder of their own under the
/// work folder, removed when the translation is over.
fn ask_codex(settings: &QuickTranslate, text: &str, place: &Place) -> Result<Translation, String> {
    let work_dir = work_dir(place)?;
    let ours = format!("codex-{}-", std::process::id());
    // What an earlier run of the app could not remove (it was killed, or the removal failed) goes now.
    for entry in std::fs::read_dir(&work_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("codex-") && !name.starts_with(&ours) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let folder = work_dir.join(format!("{ours}{}", CODEX_RUNS.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&folder).map_err(|error| format!("Could not create {}: {error}", folder.display()))?;
    let outcome = (|| {
        let (schema, answer) = (folder.join("schema.json"), folder.join("answer.json"));
        std::fs::write(&schema, translate::schema().to_string())
            .map_err(|error| format!("Could not write {}: {error}", schema.display()))?;
        let arguments = translate::codex_arguments(settings, &schema.to_string_lossy(), &answer.to_string_lossy());
        let process = crate::agent::isolated_codex_process(&work_dir, &arguments)?;
        let ran = succeeded(
            run_found(&process, &translate::codex_prompt(text, settings), "Codex")?,
            "Codex",
        )?;
        let written = std::fs::read_to_string(&answer)
            .map_err(|_| failure(&ran, "Codex", "Codex wrote no answer".to_string()))?;
        translate::parse_translation(&written).map_err(|problem| format!("Codex {problem}"))
    })();
    let _ = std::fs::remove_dir_all(&folder);
    outcome
}

/// Asks the Anthropic API with curl.
fn ask_api(settings: &QuickTranslate, text: &str) -> Result<Translation, String> {
    let source = settings.api_key.as_deref().ok_or(translate::NEEDS_API_KEY)?;
    let key = api_key(source)?;
    let config = translate::curl_config(&key, &translate::request_body(text, settings));
    drop(key);
    // A key from the environment stays out of curl's environment: it gets the key on its standard input only.
    let hidden = match KeySource::parse(source) {
        Some(KeySource::Env(name)) => Some(name),
        _ => None,
    };
    let mut command = Command::new("curl");
    if let Some(name) = &hidden {
        command.env_remove(name);
    }
    let output = run_with_input(
        command,
        &[
            // Must come first: a `.curlrc` must not add options.
            "-q",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--max-time",
            &translate::TIMEOUT_SECONDS.to_string(),
            "--config",
            "-",
        ],
        config.as_bytes(),
    )?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("Could not reach the translation service: {message}"));
    }
    translate::parse_response(&String::from_utf8_lossy(&output.stdout))
}

/// The API key from 1Password or the environment. The settings never hold the key itself.
fn api_key(source: &str) -> Result<String, String> {
    match KeySource::parse(source) {
        Some(KeySource::OnePassword(reference)) => OnePassword::locate()
            .resolve(&[reference])
            .map_err(|error| error.to_string())?
            .pop()
            .ok_or_else(|| "1Password returned no API key".to_string()),
        Some(KeySource::Env(name)) => std::env::var(&name)
            .ok()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("The environment variable `{name}` is not set for Flintkey")),
        None => Err("`quick_translate.api_key` is not usable".to_string()),
    }
}

/// Reads `text` aloud in `language` (a language name such as `English`).
pub fn speak(text: &str, language: &str) -> Result<(), String> {
    match Os::current() {
        Os::Macos => {
            // A voice that is not installed makes `say` fail; the system's voice is the fallback.
            if let Some(voice) = translate::macos_voice(language)
                && run_with_input(Command::new("say"), &["-v", voice, "-f", "-"], text.as_bytes())
                    .is_ok_and(|output| output.status.success())
            {
                return Ok(());
            }
            checked(
                run_with_input(Command::new("say"), &["-f", "-"], text.as_bytes())?,
                "say",
            )
        }
        Os::Windows => {
            // The language goes in through the environment, not the script, so no text is ever parsed as PowerShell.
            // With no installed voice for it, the default voice reads it.
            let mut command = Command::new("powershell");
            command.env(
                "FLINTKEY_SPEAK_CULTURE",
                translate::windows_culture(language).unwrap_or_default(),
            );
            checked(
                run_with_input(
                    command,
                    &[
                        "-NoProfile",
                        "-NonInteractive",
                        "-Command",
                        "$OutputEncoding = [Console]::InputEncoding = [Text.Encoding]::UTF8; \
                         Add-Type -AssemblyName System.Speech; \
                         $speaker = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
                         $culture = $env:FLINTKEY_SPEAK_CULTURE; \
                         if ($culture) { \
                           $voice = $speaker.GetInstalledVoices() | Where-Object { \
                             $_.Enabled -and $_.VoiceInfo.Culture.Name.StartsWith($culture + '-') } | Select-Object -First 1; \
                           if ($voice) { $speaker.SelectVoice($voice.VoiceInfo.Name) } \
                         }; \
                         $speaker.Speak([Console]::In.ReadToEnd())",
                    ],
                    text.as_bytes(),
                )?,
                "powershell",
            )
        }
        Os::Linux => Err("Speaking is not available on this OS".to_string()),
    }
}

fn checked(output: Output, program: &str) -> Result<(), String> {
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("`{program}` failed ({})", output.status))
    }
}

/// Runs `command` with `args`, writes `input` to its standard input and closes it, and waits for it to finish.
fn run_with_input(mut command: Command, args: &[&str], input: &[u8]) -> Result<Output, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("`{program}` could not start: {error}"))?;
    // Written on another thread: a program that answers before reading all its input (or fills its output first)
    // would otherwise wait on us while we wait on it.
    let mut stdin = child.stdin.take().ok_or_else(|| format!("`{program}` has no input"))?;
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    // A write error only means the program stopped reading; its exit status tells the rest.
    let _ = writer.join();
    Ok(output)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use flintkey_core::modifier::Modifiers;

    fn settings(provider: Translator, run: Option<&str>) -> QuickTranslate {
        QuickTranslate {
            modifier: Modifiers::default(),
            languages: ["ja".into(), "en".into()],
            provider,
            model: provider.default_model().into(),
            api_key: None,
            run: run.map(str::to_string),
        }
    }

    /// Translates with `settings` in a temporary work folder, with `/bin/sh` as the user's shell.
    fn translated(settings: &QuickTranslate, text: &str) -> Result<Translation, String> {
        let dir = tempfile::tempdir().expect("temp dir");
        let work_dir = dir.path().join("translate");
        let path = std::env::var("PATH").ok();
        let place = Place {
            machine: Machine {
                os: Os::current(),
                home: dir.path(),
                shell: Some("/bin/sh"),
                path: path.as_deref(),
                terminal: None,
            },
            work_dir: &work_dir,
        };
        translate(settings, text, &place)
    }

    #[test]
    fn a_script_gets_the_text_on_its_input_and_the_languages_in_its_environment() {
        // Arrange
        let upper = settings(Translator::Script, Some("tr a-z A-Z"));
        let languages = settings(
            Translator::Script,
            Some(r#"cat >/dev/null; echo "$FLINTKEY_FIRST_LANGUAGE to $FLINTKEY_SECOND_LANGUAGE""#),
        );
        let json = settings(
            Translator::Script,
            Some(
                r#"cat >/dev/null; echo '{"translation": "Hello", "source_language": "ja", "target_language": "en", "pronunciation": "həˈloʊ"}'"#,
            ),
        );

        // Act
        let upper = translated(&upper, "  hello, world\n").unwrap();
        let languages = translated(&languages, "x").unwrap();
        let json = translated(&json, "こんにちは").unwrap();

        // Assert
        assert_eq!(upper.translation, "HELLO, WORLD");
        assert_eq!((upper.source_language.as_str(), upper.pronunciation), ("", None));
        assert_eq!(languages.translation, "Japanese to English");
        assert_eq!(
            json,
            Translation {
                source_language: "Japanese".into(),
                target_language: "English".into(),
                translation: "Hello".into(),
                pronunciation: Some("həˈloʊ".into()),
            }
        );
    }

    #[test]
    fn a_script_that_fails_or_prints_nothing_says_why() {
        // Arrange
        let failing = settings(Translator::Script, Some("echo partial; echo 'no network' >&2; exit 3"));
        let silent_failure = settings(Translator::Script, Some("exit 3"));
        let nothing = settings(Translator::Script, Some("cat >/dev/null"));
        let no_command = settings(Translator::Script, None);

        // Act / Assert
        assert_eq!(
            translated(&failing, "x"),
            Err("The script failed: no network".to_string())
        );
        assert_eq!(
            translated(&silent_failure, "x"),
            Err("The script failed (exit status: 3) and printed nothing".to_string())
        );
        assert_eq!(translated(&nothing, "x"), Err("The script printed nothing".to_string()));
        assert_eq!(translated(&no_command, "x"), Err(translate::NEEDS_RUN.to_string()));
    }

    #[test]
    fn the_reason_shown_is_the_programs_own_error_only_when_it_failed() {
        // Arrange
        use std::os::unix::process::ExitStatusExt;
        let ran = |code: i32, stderr: &str| Ran {
            whole: true,
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
            // A wait status: the exit code is in the high byte.
            status: Some(std::process::ExitStatus::from_raw(code << 8)),
        };
        let otherwise = || "answered in an unexpected shape".to_string();

        // Act / Assert
        assert_eq!(
            failure(&ran(1, "\nNot signed in\nrun codex login\n"), "Codex", otherwise()),
            "Codex failed: Not signed in"
        );
        // A program that succeeded may still have written warnings; they are not the reason.
        assert_eq!(
            failure(&ran(0, "warning: slow network\n"), "Codex", otherwise()),
            otherwise()
        );
        assert_eq!(failure(&ran(1, " \n"), "Codex", otherwise()), otherwise());
    }

    #[test]
    fn text_that_is_empty_or_too_long_is_not_sent() {
        // Arrange: a script that would answer anything.
        let script = settings(Translator::Script, Some("echo translated"));

        // Act / Assert
        assert_eq!(
            translated(&script, "  \n"),
            Err("Type something to translate".to_string())
        );
        let long = "a".repeat(translate::MAX_TEXT + 1);
        assert!(translated(&script, &long).unwrap_err().contains("longer than"));
        assert_eq!(
            translated(&script, &"a".repeat(translate::MAX_TEXT))
                .unwrap()
                .translation,
            "translated"
        );
    }

    #[test]
    fn a_cli_gets_the_text_on_its_standard_input_through_the_login_shell() {
        // Arrange: `cat` stands in for the CLI.
        let dir = tempfile::tempdir().expect("temp dir");
        let path = std::env::var("PATH").ok();
        let place = Place {
            machine: Machine {
                os: Os::current(),
                home: dir.path(),
                shell: Some("/bin/sh"),
                path: path.as_deref(),
                terminal: None,
            },
            work_dir: dir.path(),
        };

        // Act
        let ran = run_cli(&["cat".to_string()], "こんにちは\nsecond line", &place, "Claude Code").expect("ran");

        // Assert
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "こんにちは\nsecond line");
        assert!(ran.status.is_some_and(|status| status.success()));
    }

    #[test]
    fn a_cli_that_is_not_installed_is_named() {
        // Arrange: a command no machine has.
        let dir = tempfile::tempdir().expect("temp dir");
        let place = Place {
            machine: Machine {
                os: Os::current(),
                home: dir.path(),
                shell: Some("/bin/sh"),
                path: None,
                terminal: None,
            },
            work_dir: dir.path(),
        };

        // Act
        let ran = run_cli(&["flintkey-no-such-cli".to_string()], "x", &place, "Claude Code");

        // Assert
        assert_eq!(
            ran.err(),
            Some("Claude Code was not found. Is it installed and on your login shell's PATH?".to_string())
        );
    }

    #[test]
    fn the_programs_run_in_the_work_folder_by_its_full_path_even_when_it_was_given_relative() {
        // Arrange: a folder named relative to where the tests run.
        let name = format!("translate-test-{}", std::process::id());
        let relative = Path::new("..").join("..").join("..").join("target").join(&name);
        let path = std::env::var("PATH").ok();
        let place = Place {
            machine: Machine {
                os: Os::current(),
                home: Path::new("/"),
                shell: Some("/bin/sh"),
                path: path.as_deref(),
                terminal: None,
            },
            work_dir: &relative,
        };

        // Act
        let folder = work_dir(&place);
        let _ = std::fs::remove_dir_all(&relative);

        // Assert
        let folder = folder.expect("made");
        assert!(folder.is_absolute(), "{}", folder.display());
        assert!(
            folder.ends_with(Path::new("target").join(&name)),
            "{}",
            folder.display()
        );
    }

    #[test]
    fn folders_an_earlier_run_left_for_codex_are_removed_before_the_next_translation() {
        // Arrange: a folder of another process, with an answer in it. Codex itself is not started: its config is
        // unreadable, which is refused before anything runs.
        let dir = tempfile::tempdir().expect("temp dir");
        let work = dir.path().join("translate");
        let stale = work.join("codex-1-0");
        std::fs::create_dir_all(&stale).expect("stale folder");
        std::fs::write(stale.join("answer.json"), "{}").expect("stale answer");
        std::fs::create_dir_all(work.join(".codex")).expect("project config folder");
        std::fs::write(work.join(".codex").join("config.toml"), "mcp_servers = [").expect("broken config");
        let place = Place {
            machine: Machine {
                os: Os::current(),
                home: dir.path(),
                shell: Some("/bin/sh"),
                path: None,
                terminal: None,
            },
            work_dir: &work,
        };

        // Act
        let refused = translate(&settings(Translator::Codex, None), "x", &place);

        // Assert
        assert!(!stale.exists());
        let problem = refused.unwrap_err();
        assert!(problem.contains("Could not read the Codex config"), "{problem}");
        assert!(
            problem.contains("choose another `quick_translate.provider`"),
            "{problem}"
        );
        assert!(!problem.contains("quick_chat"), "{problem}");
        // The folder made for this translation is gone too.
        let left: Vec<String> = std::fs::read_dir(&work)
            .expect("work folder")
            .map(|entry| entry.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, [".codex"]);
    }

    #[test]
    fn the_api_is_not_asked_without_a_key_and_fm_only_runs_on_macos() {
        // Arrange
        let dir = tempfile::tempdir().expect("temp dir");
        let place = |os| Place {
            machine: Machine {
                os,
                home: dir.path(),
                shell: Some("/bin/sh"),
                path: None,
                terminal: None,
            },
            work_dir: dir.path(),
        };

        // Act
        let no_key = translate(&settings(Translator::Anthropic, None), "x", &place(Os::current()));
        let fm_elsewhere = translate(&settings(Translator::Fm, None), "x", &place(Os::Linux));

        // Assert
        assert_eq!(no_key, Err(translate::NEEDS_API_KEY.to_string()));
        assert!(fm_elsewhere.unwrap_err().contains("macOS 27"));
    }

    /// Runs the real CLIs, with the accounts they are signed in to: `cargo test real_translators -- --ignored`.
    #[test]
    #[ignore = "runs Claude Code, Codex and fm for real"]
    fn real_translators_answer_in_the_expected_shape() {
        for provider in [Translator::Claude, Translator::Codex, Translator::Fm] {
            let dir = tempfile::tempdir().expect("temp dir");
            let work_dir = dir.path().join("translate");
            let (shell, path) = (std::env::var("SHELL").ok(), std::env::var("PATH").ok());
            let place = Place {
                machine: Machine {
                    os: Os::current(),
                    home: dir.path(),
                    shell: shell.as_deref(),
                    path: path.as_deref(),
                    terminal: None,
                },
                work_dir: &work_dir,
            };
            let started = std::time::Instant::now();

            let answer = translate(&settings(provider, None), "こんにちは、元気ですか?", &place);

            eprintln!("{provider:?} ({:.1}s): {answer:?}", started.elapsed().as_secs_f32());
            let answer = answer.unwrap_or_else(|problem| panic!("{provider:?}: {problem}"));
            assert!(
                answer.translation.to_lowercase().contains("hello"),
                "{provider:?}: {answer:?}"
            );
            assert_eq!(answer.source_language, "Japanese", "{provider:?}");
            assert_eq!(answer.target_language, "English", "{provider:?}");
            // Codex's schema and answer files are gone.
            let left: Vec<_> = std::fs::read_dir(&work_dir).expect("work folder").collect();
            assert!(left.is_empty(), "{provider:?}: {left:?}");
        }
    }
}
