//! Quick translation (`flintkey_core::translate`): getting the API key, asking the API with curl, and speaking the
//! answer. Everything here waits on another program, so call it off the main thread.

use flintkey_core::Os;
use flintkey_core::secrets::{OnePassword, SecretResolver};
use flintkey_core::translate::{self, KeySource, QuickTranslate, Translation};
use std::io::Write;
use std::process::{Command, Output, Stdio};

/// Translates `text` as `settings` say.
pub fn translate(settings: &QuickTranslate, text: &str) -> Result<Translation, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type something to translate".to_string());
    }
    if text.chars().count() > translate::MAX_TEXT {
        return Err(format!("The text is longer than {} characters", translate::MAX_TEXT));
    }
    let key = api_key(&settings.api_key)?;
    let config = translate::curl_config(&key, &translate::request_body(text, settings));
    drop(key);
    // A key from the environment stays out of curl's environment: it gets the key on its standard input only.
    let hidden = match KeySource::parse(&settings.api_key) {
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
