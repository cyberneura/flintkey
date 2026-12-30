//! Commands for the settings window. Everything it changes is written to the YAML files through `Store`.
//!
//! These are synchronous commands, so they run on the main thread. That matters for saving: the hotkeys are
//! registered again right after a save, and registering must happen on the main thread (see `sync_hotkeys`).

use crate::forms::{CommandForm, SettingsForm};
use crate::hotkeys;
use crate::login;
use crate::{AppState, sync_hotkeys};
use flintkey_core::chat::{self, Provider};
use flintkey_core::launch::{self, Machine, Plan};
use flintkey_core::secrets::OnePassword;
use flintkey_core::store::{StoreError, StoredCommand};
use flintkey_core::{Command, Os, hotkey, parse_command, settings, translate};
use serde::Serialize;
use std::path::Path;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::Shortcut;

/// Sent to the settings window when a command started with "Try" fails after it was planned.
pub const EVENT_TRY_FAILED: &str = "settings-try-failed";

/// What [`EVENT_TRY_FAILED`] carries. With `output` it can come minutes later, when another command is open.
#[derive(Clone, Serialize)]
struct TryFailed {
    id: String,
    message: String,
}

type Problems = Vec<String>;

fn problems(error: StoreError) -> Problems {
    match error {
        StoreError::Invalid(found) => found.iter().map(ToString::to_string).collect(),
        other => vec![other.to_string()],
    }
}

#[derive(Serialize)]
pub struct SettingsPage {
    form: SettingsForm,
    /// The raw text of `settings.yaml` (empty if the file does not exist). Sent back with a save, so a file
    /// changed outside the window is not overwritten.
    source: String,
    /// Whether `settings.yaml` can be read. If not, the form shows the last settings that could be read, which
    /// are not what the file says, so the file has to be fixed as YAML.
    readable: bool,
    /// Problems with `settings.yaml` and with registering hotkeys.
    problems: Problems,
    config_dir: String,
    os: &'static str,
    /// The CLIs quick chat can run.
    providers: Vec<ProviderChoice>,
    /// What quick translation can translate with.
    translators: Vec<TranslatorChoice>,
    /// Language codes quick translation shows by name, as `(code, name)`. Other languages can be typed.
    languages: &'static [(&'static str, &'static str)],
    /// Where quick chat runs when `quick_chat.directory` is not written.
    chat_directory: String,
    /// The destinations `send_to` has when it is not written, for putting them back.
    send_to_defaults: Vec<crate::forms::SendToForm>,
}

#[derive(Serialize)]
struct ProviderChoice {
    name: &'static str,
    label: &'static str,
    /// The model the file takes for this provider when `quick_chat.model` is not written.
    default_model: &'static str,
    /// Whether it runs commands and reads files, so the folder and `inherit` mean something for it.
    agent: bool,
    /// Whether this OS has it.
    available: bool,
}

#[derive(Serialize)]
struct TranslatorChoice {
    name: &'static str,
    label: &'static str,
    /// The model the file takes for this translator when `quick_translate.model` is not written. Empty: it has none.
    default_model: &'static str,
    /// Whether this OS has it.
    available: bool,
}

/// The form for the text of `settings.yaml`, and whether that text can be read (if not, the form shows
/// `last_read`). The form comes from the very text the page sends back with a save: made from an earlier reading,
/// it could differ from that text, pass the check for outside changes, and put old values back.
fn form_of(source: &str, last_read: &settings::Settings) -> (SettingsForm, bool) {
    match settings::parse_settings(source) {
        Ok(read) => (SettingsForm::from_settings(&read), true),
        Err(_) => (SettingsForm::from_settings(last_read), false),
    }
}

fn settings_page_of(state: &AppState) -> SettingsPage {
    let mut session = state.session.lock().unwrap();
    session.reload_settings();
    let mut found = session.problems();
    // Command problems are shown on the commands' own pages.
    found.retain(|problem| !problem.starts_with("commands/"));
    found.extend(
        state
            .hotkeys
            .lock()
            .unwrap()
            .problems
            .iter()
            .filter(|problem| !problem.starts_with("commands/"))
            .cloned(),
    );
    let source = session.store().read_settings_source().unwrap_or_default();
    let (form, readable) = form_of(&source, session.settings());
    SettingsPage {
        form,
        readable,
        source,
        problems: found,
        config_dir: session.config_dir().display().to_string(),
        os: session.os().name(),
        providers: Provider::ALL
            .into_iter()
            .map(|provider| ProviderChoice {
                name: provider.name(),
                label: provider.label(),
                default_model: provider.default_model(),
                agent: provider.is_agent(),
                available: provider.runs_on(session.os()),
            })
            .collect(),
        translators: translate::Translator::ALL
            .into_iter()
            .map(|translator| TranslatorChoice {
                name: translator.name(),
                label: translator.label(),
                default_model: translator.default_model(),
                available: translator.runs_on(session.os()),
            })
            .collect(),
        languages: translate::LANGUAGES,
        chat_directory: chat::working_directory(None, &state.home, &state.state_dir)
            .display()
            .to_string(),
        send_to_defaults: SettingsForm::from_settings(&settings::Settings::default()).send_to,
    }
}

#[tauri::command]
pub fn settings_page(state: State<'_, AppState>) -> SettingsPage {
    settings_page_of(&state)
}

fn check_launcher_hotkey(settings: &settings::Settings) -> Result<(), Problems> {
    hotkeys::check(&settings.hotkey)
        .map(|_| ())
        .map_err(|reason| vec![format!("hotkey `{}`: {reason}", settings.hotkey)])
}

/// Refuses a save if the file is no longer the text the window loaded (it was edited outside the window).
/// Without this, the save would put back the window's old values over the outside edits.
fn refuse_changed(current: Option<&str>, base: Option<&str>, name: &str) -> Result<(), Problems> {
    match (current, base) {
        (None, None) => Ok(()),
        (Some(current), Some(base)) if current == base => Ok(()),
        (Some(_), None) => Err(vec![format!("{name} already exists")]),
        _ => Err(vec![format!(
            "{name} was changed outside this window since it was opened. Revert to load it again (unsaved changes \
             here will be lost), or copy them first."
        )]),
    }
}

fn read_if_exists(path: &Path) -> Result<Option<String>, Problems> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(vec![format!("could not read {}: {error}", path.display())]),
    }
}

fn settings_path(state: &AppState) -> std::path::PathBuf {
    state.session.lock().unwrap().config_dir().join("settings.yaml")
}

/// Refuses a change to the configuration (`settings.yaml`, command files) or a run of a command that does not come
/// from the settings window. `quick_chat` holds what contains the chat's agent (`inherit`, `sandbox`), a command file
/// runs a script outside any sandbox, and the chat window shows what the agent writes: whatever runs in that page
/// must not be able to loosen the one or write and run the other. Tauri lets every window call the app's own
/// commands, so the check is here.
fn require_settings_window(label: &str) -> Result<(), Problems> {
    if label == crate::SETTINGS {
        Ok(())
    } else {
        Err(vec!["this can only be done from the settings window".into()])
    }
}

#[tauri::command]
pub fn settings_save(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    form: SettingsForm,
    base: String,
) -> Result<SettingsPage, Problems> {
    require_settings_window(window.label())?;
    let settings = form.to_settings()?;
    check_launcher_hotkey(&settings)?;
    let current = read_if_exists(&settings_path(&state))?;
    refuse_changed(Some(current.as_deref().unwrap_or("")), Some(&base), "settings.yaml")?;
    // The form was filled from the last settings that could be read, not from a file that cannot be: saving would
    // replace the whole file with those.
    if settings::parse_settings(current.as_deref().unwrap_or("")).is_err() {
        return Err(vec![
            "settings.yaml has problems; fix it with Edit as YAML first".into(),
        ]);
    }
    {
        let session = state.session.lock().unwrap();
        session.store().save_settings(&settings).map_err(problems)?;
    }
    state.session.lock().unwrap().reload_settings();
    sync_hotkeys(&app);
    Ok(settings_page_of(&state))
}

#[tauri::command]
pub fn settings_save_source(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    source: String,
    base: String,
) -> Result<SettingsPage, Problems> {
    require_settings_window(window.label())?;
    let current = read_if_exists(&settings_path(&state))?;
    refuse_changed(Some(current.as_deref().unwrap_or("")), Some(&base), "settings.yaml")?;
    let parsed = settings::parse_settings(&source)
        .map_err(|found| found.iter().map(ToString::to_string).collect::<Problems>())?;
    check_launcher_hotkey(&parsed)?;
    {
        let session = state.session.lock().unwrap();
        session.store().save_settings_source(&source).map_err(problems)?;
    }
    state.session.lock().unwrap().reload_settings();
    sync_hotkeys(&app);
    Ok(settings_page_of(&state))
}

#[derive(Serialize, Default)]
pub struct HotkeyCheck {
    /// Why the hotkey cannot be used at all.
    error: Option<String>,
    /// Why it may not work as expected.
    warnings: Vec<String>,
}

/// Checks a hotkey while it is being chosen. `launcher` is true for the launcher's hotkey; otherwise `id` is the
/// command being edited (`None` for a command that has no file yet).
///
/// Runs off the main thread: it reads every command file and, on macOS, starts `plutil`, which would otherwise
/// hold up the launcher's hotkeys while the user clicks through combinations.
#[tauri::command(async)]
pub fn hotkey_check(state: State<'_, AppState>, hotkey: String, launcher: bool, id: Option<String>) -> HotkeyCheck {
    let mut out = HotkeyCheck::default();
    if hotkey.trim().is_empty() {
        return out;
    }
    let shortcut = match hotkeys::check(&hotkey) {
        Ok(shortcut) => shortcut,
        Err(reason) => {
            out.error = Some(reason);
            return out;
        }
    };
    let same = |other: &str| hotkeys::check(other).is_ok_and(|other: Shortcut| other == shortcut);
    let (store, os, launcher_hotkey) = {
        let session = state.session.lock().unwrap();
        (
            flintkey_core::store::Store::new(session.config_dir()),
            session.os(),
            session.settings().hotkey.clone(),
        )
    };
    if !launcher && same(&launcher_hotkey) {
        out.warnings
            .push("This is the launcher's hotkey; the launcher keeps it.".into());
    }
    if let Ok(loaded) = store.load_commands() {
        for stored in loaded
            .commands
            .iter()
            .filter(|stored| stored.command.enabled && stored.command.applies_to(os))
        {
            if !launcher && Some(&stored.id) == id.as_ref() {
                continue;
            }
            if stored.command.hotkey.as_deref().is_some_and(same) {
                out.warnings.push(if launcher {
                    format!(
                        "The command `{}` has this hotkey too; the launcher takes it.",
                        stored.id
                    )
                } else {
                    format!("The command `{}` has this hotkey too.", stored.id)
                });
            }
        }
    }
    if os == Os::Macos
        && let Some(system) = hotkey::system_conflict(read_symbolic_hotkeys().as_ref(), &hotkey)
    {
        out.warnings.push(format!(
            "macOS uses this for \u{201c}{}\u{201d}. Turn that shortcut off in System Settings \u{2192} Keyboard \u{2192} \
             Keyboard Shortcuts, or Flintkey may not receive it.",
            system.name
        ));
    }
    out
}

/// macOS's own keyboard shortcuts, as JSON. `None` if they cannot be read (then macOS's defaults are assumed).
fn read_symbolic_hotkeys() -> Option<serde_json::Value> {
    let home = std::env::home_dir()?;
    let output = std::process::Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(home.join("Library/Preferences/com.apple.symbolichotkeys.plist"))
        .output()
        .ok()?;
    output.status.success().then_some(())?;
    serde_json::from_slice(&output.stdout).ok()
}

#[derive(Serialize)]
pub struct CommandSummary {
    id: String,
    title: String,
    /// The type, or empty for a file that cannot be read.
    kind: String,
    keywords: Vec<String>,
    hotkey: Option<String>,
    tags: Vec<String>,
    os: Vec<String>,
    enabled: bool,
    broken: bool,
}

impl CommandSummary {
    fn of(stored: &StoredCommand) -> Self {
        let command = &stored.command;
        Self {
            id: stored.id.clone(),
            title: command.title.clone(),
            kind: command.action.type_name().to_string(),
            keywords: command.keywords.clone(),
            hotkey: command.hotkey.clone(),
            tags: command.tags.clone(),
            os: command.os.iter().map(|os| os.name().to_string()).collect(),
            enabled: command.enabled,
            broken: false,
        }
    }
}

/// Every command file, for every OS, in id order (broken files included, so they can be fixed here).
#[tauri::command]
pub fn commands_list(state: State<'_, AppState>) -> Result<Vec<CommandSummary>, Problems> {
    let loaded = state
        .session
        .lock()
        .unwrap()
        .store()
        .load_commands()
        .map_err(|error| vec![error.to_string()])?;
    let mut out: Vec<CommandSummary> = loaded.commands.iter().map(CommandSummary::of).collect();
    out.extend(loaded.broken.iter().map(|broken| CommandSummary {
        id: broken.id.clone(),
        title: broken.id.clone(),
        kind: String::new(),
        keywords: Vec::new(),
        hotkey: None,
        tags: Vec::new(),
        os: Vec::new(),
        enabled: true,
        broken: true,
    }));
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

#[derive(Serialize)]
pub struct CommandPage {
    id: String,
    /// `None` when the file cannot be read as a command; the page then only offers the raw YAML.
    form: Option<CommandForm>,
    source: String,
    /// Problems in the file, and problems registering its hotkey.
    problems: Problems,
}

fn command_page_of(state: &AppState, id: &str) -> Result<CommandPage, Problems> {
    let source = state
        .session
        .lock()
        .unwrap()
        .store()
        .read_command_source(id)
        .map_err(problems)?;
    let (form, mut found) = match parse_command(&source) {
        Ok(command) => (Some(CommandForm::from_command(&command)), Vec::new()),
        Err(found) => (None, found.iter().map(ToString::to_string).collect()),
    };
    let prefix = format!("commands/{id}.yaml: ");
    found.extend(
        state
            .hotkeys
            .lock()
            .unwrap()
            .problems
            .iter()
            .filter_map(|problem| problem.strip_prefix(&prefix))
            .map(str::to_string),
    );
    Ok(CommandPage {
        id: id.to_string(),
        form,
        source,
        problems: found,
    })
}

#[tauri::command]
pub fn command_page(state: State<'_, AppState>, id: String) -> Result<CommandPage, Problems> {
    command_page_of(&state, &id)
}

/// The text saving `form` would write, for the YAML view of a form that has not been saved.
#[tauri::command]
pub fn command_preview(state: State<'_, AppState>, id: String, form: CommandForm) -> Result<String, Problems> {
    let command = form.to_command().map_err(|problem| vec![problem])?;
    state
        .session
        .lock()
        .unwrap()
        .store()
        .preview_command(&id, &command)
        .map_err(problems)
}

/// What is allowed but likely a mistake in the command being edited, from the form or from its YAML: shown while
/// typing, before anything is saved. Text that is not a valid command has no warnings (its problems show on save).
#[tauri::command]
pub fn command_warnings(form: Option<CommandForm>, source: Option<String>) -> Vec<String> {
    let command = match (form, source) {
        (Some(form), _) => form.to_command().ok(),
        (None, Some(source)) => parse_command(&source).ok(),
        (None, None) => None,
    };
    command
        .map(|command| flintkey_core::params::warnings(&command))
        .unwrap_or_default()
}

/// Reads raw YAML into a form, for switching from the YAML view back to the form.
#[tauri::command]
pub fn command_parse(source: String) -> Result<CommandForm, Problems> {
    parse_command(&source)
        .map(|command| CommandForm::from_command(&command))
        .map_err(|found| found.iter().map(ToString::to_string).collect())
}

/// Checks what can only be checked here before a command is written: that the file is still the one the window
/// loaded (`base`; `None` for a new command, whose id must be free) and that its hotkey can be registered.
fn check_before_saving(state: &AppState, id: &str, base: Option<&str>, command: &Command) -> Result<(), Problems> {
    let path = state
        .session
        .lock()
        .unwrap()
        .store()
        .command_path(id)
        .map_err(problems)?;
    let current = read_if_exists(&path)?;
    refuse_changed(current.as_deref(), base, &format!("commands/{id}.yaml"))?;
    if let Some(hotkey) = &command.hotkey {
        hotkeys::check(hotkey).map_err(|reason| vec![format!("hotkey `{hotkey}`: {reason}")])?;
    }
    Ok(())
}

/// Saves a command edited in the form. `base` is the file text the window loaded, or `None` for a new command.
#[tauri::command]
pub fn command_save(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    id: String,
    form: CommandForm,
    base: Option<String>,
) -> Result<CommandPage, Problems> {
    require_settings_window(window.label())?;
    let command = form.to_command().map_err(|problem| vec![problem])?;
    check_before_saving(&state, &id, base.as_deref(), &command)?;
    {
        let session = state.session.lock().unwrap();
        session.store().save_command(&id, &command).map_err(problems)?;
    }
    sync_hotkeys(&app);
    command_page_of(&state, &id)
}

#[tauri::command]
pub fn command_save_source(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    id: String,
    source: String,
    base: Option<String>,
) -> Result<CommandPage, Problems> {
    require_settings_window(window.label())?;
    let command =
        parse_command(&source).map_err(|found| found.iter().map(ToString::to_string).collect::<Problems>())?;
    check_before_saving(&state, &id, base.as_deref(), &command)?;
    {
        let session = state.session.lock().unwrap();
        session.store().save_command_source(&id, &source).map_err(problems)?;
    }
    sync_hotkeys(&app);
    command_page_of(&state, &id)
}

/// Turns a command on or off from the list, changing only its `enabled` line.
#[tauri::command]
pub fn command_set_enabled(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> Result<(), Problems> {
    require_settings_window(window.label())?;
    {
        let session = state.session.lock().unwrap();
        let store = session.store();
        let source = store.read_command_source(&id).map_err(problems)?;
        let mut command =
            parse_command(&source).map_err(|found| found.iter().map(ToString::to_string).collect::<Problems>())?;
        command.enabled = enabled;
        store.save_command(&id, &command).map_err(problems)?;
    }
    sync_hotkeys(&app);
    Ok(())
}

#[tauri::command]
pub fn command_delete(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), Problems> {
    require_settings_window(window.label())?;
    {
        let session = state.session.lock().unwrap();
        session.store().delete_command(&id).map_err(problems)?;
    }
    sync_hotkeys(&app);
    Ok(())
}

/// Runs the saved command once, without recording a use. Its `output` works as from the launcher. A failure to plan is
/// returned; a failure to start, and with `output` a script that failed, arrives later as [`EVENT_TRY_FAILED`].
#[tauri::command]
pub fn command_try(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), Problems> {
    require_settings_window(window.label())?;
    let (command, plan) = {
        let session = state.session.lock().unwrap();
        let source = session.store().read_command_source(&id).map_err(problems)?;
        let command =
            parse_command(&source).map_err(|found| found.iter().map(ToString::to_string).collect::<Problems>())?;
        let home = std::env::home_dir().ok_or_else(|| vec!["no home directory".to_string()])?;
        let shell = std::env::var("SHELL").ok();
        let path = std::env::var("PATH").ok();
        let machine = Machine {
            os: session.os(),
            home: &home,
            shell: shell.as_deref(),
            path: path.as_deref(),
            terminal: session.settings().terminal,
        };
        // Nothing is typed when trying: optional parameters are empty, and a required one stops it with a reason.
        let quoting = flintkey_core::params::Shell::of(session.os(), shell.as_deref());
        let action = flintkey_core::params::bind(&command.action, &command.params, &[], quoting)
            .map_err(|error| vec![format!("{error}; try it from the launcher")])?;
        let plan = launch::plan(&action, &machine).map_err(|error| vec![error.to_string()])?;
        (command, plan)
    };
    // 1Password may ask to unlock; do not hold up the main thread.
    std::thread::spawn(move || {
        let secrets = OnePassword::locate();
        let did_not_start = |error: launch::LaunchError| format!("`{id}` did not start: {error}");
        let tried = match (command.output, &plan) {
            (Some(output), Plan::Spawn(process)) => launch::resolve(process, &secrets)
                .map_err(did_not_start)
                .and_then(|process| crate::deliver(&app, &id, &command.title, output, process, || {})),
            _ => launch::execute(&plan, &secrets).map_err(did_not_start),
        };
        if let Err(message) = tried {
            let _ = app.emit_to("settings", EVENT_TRY_FAILED, TryFailed { id, message });
        }
    });
    Ok(())
}

/// Whether Flintkey starts when the user logs in. This is the OS's own setting, not a line in `settings.yaml`,
/// so it is changed at once rather than with Save.
#[tauri::command]
pub fn launch_at_login(app: AppHandle) -> Result<bool, Problems> {
    login::is_enabled(&app).map_err(|error| vec![error])
}

#[tauri::command]
pub fn launch_at_login_set(app: AppHandle, enabled: bool) -> Result<bool, Problems> {
    login::set(&app, enabled).map_err(|error| vec![error])?;
    login::is_enabled(&app).map_err(|error| vec![error])
}

/// Shows a command file (or the configuration folder, without an id) in Finder / Explorer.
#[tauri::command]
pub fn reveal(state: State<'_, AppState>, id: Option<String>) -> Result<(), Problems> {
    let session = state.session.lock().unwrap();
    let target = match &id {
        Some(id) => session.store().command_path(id).map_err(problems)?,
        None => {
            let folder = session.config_dir().to_path_buf();
            std::fs::create_dir_all(folder.join("commands")).map_err(|error| vec![error.to_string()])?;
            folder
        }
    };
    reveal_path(&target, id.is_some()).map_err(|error| vec![error.to_string()])
}

/// Opens `path` with the system, or with `select` shows it selected in its folder (Finder / Explorer).
pub(crate) fn reveal_path(path: &Path, select: bool) -> std::io::Result<()> {
    if !select {
        return open::that_detached(path);
    }
    if cfg!(target_os = "macos") {
        std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .spawn()?;
        Ok(())
    } else if cfg!(target_os = "windows") {
        let mut select_arg = std::ffi::OsString::from("/select,");
        select_arg.push(path);
        std::process::Command::new("explorer").arg(select_arg).spawn()?;
        Ok(())
    } else {
        open::that_detached(path.parent().unwrap_or(path))
    }
}

/// The warnings of each destination of `send_to` as typed, in order: a command whose `{query}` stands where the
/// text cannot be quoted.
#[tauri::command]
pub fn send_to_warnings(destinations: Vec<crate::forms::SendToForm>) -> Vec<Vec<String>> {
    destinations.iter().map(crate::forms::SendToForm::warnings).collect()
}

/// Asks for a folder with the system's folder picker, starting at `start` when that folder exists. Returns the
/// chosen folder, written from `~` when it is in the home directory (the settings are meant to be shared between
/// machines), or `None` when the picker was cancelled.
#[tauri::command]
pub async fn pick_folder(window: tauri::WebviewWindow, start: Option<String>) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let home = window.state::<AppState>().home.clone();
    let mut dialog = window.dialog().file().set_parent(&window).set_title("Choose a folder");
    let start = start
        .map(|start| flintkey_core::paths::expand_home(start.trim(), &home))
        .filter(|start| start.is_dir());
    if let Some(start) = start {
        dialog = dialog.set_directory(start);
    }
    // The picker blocks until it is closed; an async command keeps that off the main thread.
    let chosen = tauri::async_runtime::spawn_blocking(move || dialog.blocking_pick_folder())
        .await
        .ok()??;
    let path = chosen.into_path().ok()?;
    Some(flintkey_core::paths::collapse_home(&path, &home))
}

/// Opens System Settings at Keyboard, where macOS's own shortcuts (Spotlight, input sources) are changed.
#[tauri::command]
pub fn open_keyboard_settings() -> Result<(), Problems> {
    open::that_detached("x-apple.systempreferences:com.apple.Keyboard-Settings.extension")
        .map_err(|error| vec![error.to_string()])
}

/// Opens the settings window. Used by the launcher (⌘, / Ctrl+,).
#[tauri::command]
pub fn open_settings(app: AppHandle) {
    crate::show_settings(&app, crate::SettingsRequest::default());
}

/// Opens the settings window at the command file `id`. Used by the launcher's menu on a row.
#[tauri::command]
pub fn edit_command(app: AppHandle, id: String) {
    crate::show_settings(&app, crate::SettingsRequest::edit_command(id));
}

/// Where the settings window was asked to open (a pane, a new command, a command to edit), handed over once: asked
/// again, there is nothing. The page asks when it loads and each time the window is shown.
#[tauri::command]
pub fn settings_request(state: State<'_, AppState>) -> crate::SettingsRequest {
    state.settings_request.lock().unwrap().take().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_settings_window_changes_the_configuration() {
        assert!(require_settings_window(crate::SETTINGS).is_ok());
        for other in [crate::agent::CHAT, "launcher", ""] {
            assert!(require_settings_window(other).is_err(), "{other} was allowed to save");
        }
    }

    #[test]
    fn the_form_shows_the_text_it_is_sent_with_not_an_earlier_reading() {
        // Arrange: the file changed between the reading the session holds and the text that was read for the page.
        let earlier = settings::parse_settings("quick_chat:\n  inherit: true\n").unwrap();
        let now = "window:\n  opacity: 80\nquick_chat:\n  inherit: false\n";

        // Act
        let (form, readable) = form_of(now, &earlier);
        let (stale, unreadable) = form_of("window: [", &earlier);

        // Assert
        assert!(readable);
        assert_eq!(
            form,
            SettingsForm::from_settings(&settings::parse_settings(now).unwrap())
        );
        assert!(!form.quick_chat.inherit);
        assert!(!unreadable);
        assert_eq!(stale, SettingsForm::from_settings(&earlier));
    }

    #[test]
    fn a_save_is_refused_when_the_file_is_not_the_one_the_window_loaded() {
        // Arrange / Act / Assert
        assert_eq!(refuse_changed(Some("a"), Some("a"), "x"), Ok(()));
        assert_eq!(refuse_changed(None, None, "x"), Ok(()));
        assert_eq!(
            refuse_changed(Some("a"), None, "x"),
            Err(vec!["x already exists".to_string()])
        );
        for (current, base) in [(Some("b"), Some("a")), (None, Some("a"))] {
            let refused = refuse_changed(current, base, "x");
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|found| found[0].starts_with("x was changed outside this window")),
                "{current:?} {base:?}: {refused:?}"
            );
        }
    }

    #[test]
    fn store_validation_problems_are_listed_one_by_one() {
        // Arrange
        let found = parse_command("type: x\n").unwrap_err();
        let error = StoreError::Invalid(found);

        // Act
        let listed = problems(error);

        // Assert
        assert_eq!(
            listed,
            [
                "`title` is required",
                "line 1, column 7: unknown type `x` (expected one of: url, app, script, terminal)"
            ]
        );
    }
}
