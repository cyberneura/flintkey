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
    let output = run_with_input(
        "curl",
        hidden.as_deref(),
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
                && run_with_input("say", None, &["-v", voice, "-f", "-"], text.as_bytes())
                    .is_ok_and(|output| output.status.success())
            {
                return Ok(());
            }
            checked(run_with_input("say", None, &["-f", "-"], text.as_bytes())?, "say")
        }
        Os::Windows => checked(
            run_with_input(
                "powershell",
                None,
                &[
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "$OutputEncoding = [Console]::InputEncoding = [Text.Encoding]::UTF8; \
                     Add-Type -AssemblyName System.Speech; \
                     (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak([Console]::In.ReadToEnd())",
                ],
                text.as_bytes(),
            )?,
            "powershell",
        ),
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

/// Runs `program` (without the environment variable `hidden`), writes `input` to its standard input and closes it,
/// and waits for it to finish.
fn run_with_input(program: &str, hidden: Option<&str>, args: &[&str], input: &[u8]) -> Result<Output, String> {
    let mut command = Command::new(program);
    if let Some(name) = hidden {
        command.env_remove(name);
    }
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
