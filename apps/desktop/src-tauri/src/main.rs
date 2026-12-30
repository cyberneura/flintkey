//! The Flintkey desktop app. Lives in the menu bar / system tray and shows the launcher window on a hotkey.

// Do not open a console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod agent;
mod chat_guide;
mod cli;
mod clipboard;
mod diag;
mod forms;
mod help;
mod hotkeys;
mod icons;
mod login;
mod output;
#[cfg(target_os = "macos")]
mod panel;
mod placement;
#[cfg(target_os = "macos")]
mod quit;
mod session;
mod settings_ui;
#[cfg(windows)]
mod shell_apps;
mod showing;
mod translating;
mod update;
mod watch;

use flintkey_core::builtin;
use flintkey_core::calc;
use flintkey_core::launch::{self, Plan, Process};
use flintkey_core::paths;
use flintkey_core::secrets::OnePassword;
use flintkey_core::send::Handover;
use flintkey_core::{Os, Output};
use hotkeys::{Registered, Target};
use placement::{Monitor, Position, Rect};
use serde::Serialize;
use session::{HelpOutput, IconRef, Row, Session};
use showing::Showing;
#[cfg(target_os = "macos")]
use showing::{KeyCheck, WatchStep, key_check, watch_step};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition, State, WebviewWindow, WindowEvent,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const LAUNCHER: &str = "launcher";
pub(crate) const SETTINGS: &str = "settings";
const CHAT: &str = agent::CHAT;
/// Same as the window size in `tauri.conf.json` (logical size).
const WINDOW_SIZE: (f64, f64) = (720.0, 480.0);

const EVENT_SHOWN: &str = "launcher-shown";
const EVENT_HIDDEN: &str = "launcher-hidden";
const EVENT_SETTINGS_SHOWN: &str = "settings-shown";
/// Sent to the chat window when a quick chat begins: it fetches the text with `chat_session`.
const EVENT_CHAT_OPENED: &str = "chat-opened";
/// Sent to the chat window when it was closed: its agent has been stopped.
const EVENT_CHAT_CLOSED: &str = "chat-closed";
/// Sent to every window after the configuration files changed on disk and were loaded again.
const EVENT_CONFIG_CHANGED: &str = "config-changed";
/// Sent to the launcher once the commands and apps read after it was shown are loaded, so it can search again.
const EVENT_REFRESHED: &str = "launcher-refreshed";

/// Keeps the configuration folder watched for as long as the app runs.
struct ConfigWatcher {
    _watcher: notify::RecommendedWatcher,
}

/// The configuration files changed on disk: load them again, register the hotkeys again, and tell the windows.
/// Can be called from any thread.
fn config_changed(app: &AppHandle) {
    app.state::<AppState>().icons.forget_local();
    app.state::<AppState>().session.lock().unwrap().reload_settings();
    reload_in_background(app, EVENT_CONFIG_CHANGED);
}

struct AppState {
    session: Mutex<Session>,
    hotkeys: Mutex<Registry>,
    /// Failures that happened after the window was hidden. Shown the next time the window appears.
    notices: Mutex<Vec<String>>,
    showing: Mutex<Showing>,
    icons: icons::Icons,
    /// Whether the window is the target of keyboard input.
    has_key: AtomicBool,
    /// Whether the window could be turned into a panel that receives keyboard input.
    #[cfg(target_os = "macos")]
    panel: AtomicBool,
    /// Output of scripts (`output: show`), oldest first, until a showing in which the page showed it ends. Kept in
    /// memory only.
    outputs: Mutex<output::Waiting>,
    /// A quick translation that finished while the window was hidden (by 1Password's prompt taking the focus).
    /// Handed to the page once, when the window appears for it.
    translated: Mutex<Option<Translated>>,
    /// Numbers quick translation requests. Only the latest may bring the window back, and the user hiding the window
    /// (Esc, running a row, copying) moves the number on, so none does after that.
    translations: AtomicU64,
    /// The text of a quick chat that has begun, until the chat window takes it.
    chat_text: Mutex<Option<String>>,
    /// Where the settings window was last asked to open, until its page takes it.
    settings_request: Mutex<Option<SettingsRequest>>,
    /// The user's home folder and Flintkey's state folder: where the chat's folder is resolved.
    home: std::path::PathBuf,
    state_dir: std::path::PathBuf,
}

/// A quick translation and the text it is for.
#[derive(Serialize)]
struct Translated {
    text: String,
    result: Option<flintkey_core::translate::Translation>,
    error: Option<String>,
}

/// The hotkeys that are registered.
#[derive(Default)]
struct Registry {
    /// Shortcut -> what happens when it is pressed, and the text written in the settings.
    registered: Registered,
    /// Problems from the last re-registration (unreadable, conflicting, could not be registered).
    problems: Vec<String>,
}

impl Registry {
    fn has_launcher(&self) -> bool {
        self.registered.values().any(|(target, _)| *target == Target::Launcher)
    }
}

/// What is passed to the page each time the window is shown.
#[derive(Serialize)]
struct View {
    rows: Vec<Row>,
    /// Failures that happened while the window was hidden. Handed over once.
    notices: Vec<String>,
    /// What scripts printed since the last time, oldest first. Handed over once.
    outputs: Vec<output::Shown>,
    problems: Vec<String>,
    config_dir: String,
    /// `window.opacity` from the settings, in percent.
    opacity: u8,
    /// The number of the current showing. The page attaches it to run requests.
    showing: u64,
    /// Quick translation, when `settings.yaml` turns it on.
    translate: Option<TranslateView>,
    /// A quick translation that finished while the window was hidden: show its text and answer.
    translated: Option<Translated>,
    /// Quick chat, when `settings.yaml` turns it on.
    chat: Option<ChatView>,
    /// The destinations of `send_to`.
    send_to: Vec<SendView>,
}

/// What the launcher needs to offer quick chat.
#[derive(Serialize)]
struct ChatView {
    /// The keys held with Enter to start a chat.
    modifier: flintkey_core::modifier::Modifiers,
    /// The name of the CLI, for the hint (`Claude Code`).
    provider: &'static str,
}

fn chat_view(session: &Session) -> Option<ChatView> {
    session.settings().quick_chat.as_ref().map(|chat| ChatView {
        modifier: chat.modifier,
        provider: chat.provider.label(),
    })
}

/// What the page needs to offer quick translation.
#[derive(Serialize)]
struct TranslateView {
    /// The keys held with Enter to translate.
    modifier: flintkey_core::modifier::Modifiers,
    /// The two languages: the code (or name) as written, and the name to show.
    languages: [TranslateLanguage; 2],
    /// Whether this OS can read a translation aloud.
    speak: bool,
    /// What translates: the provider, its model, a script's command. The page shows none of them: an answer shown
    /// under other settings goes away when these change, like the rest.
    provider: &'static str,
    model: String,
    run: Option<String>,
}

fn translate_view(session: &Session) -> Option<TranslateView> {
    session
        .settings()
        .quick_translate
        .as_ref()
        .map(|settings| TranslateView {
            modifier: settings.modifier,
            languages: settings.languages.clone().map(|code| TranslateLanguage {
                name: flintkey_core::translate::language_name(&code).to_string(),
                code,
            }),
            speak: Os::current() != Os::Linux,
            provider: settings.provider.name(),
            model: settings.model.clone(),
            // Only what the provider uses: a command kept for later changes nothing.
            run: settings
                .run
                .clone()
                .filter(|_| settings.provider == flintkey_core::translate::Translator::Script),
        })
}

#[derive(Serialize)]
struct TranslateLanguage {
    code: String,
    name: String,
}

/// The list and the problems in the configuration, as they are now. Sent again after a reload.
#[derive(Serialize)]
struct Refreshed {
    rows: Vec<Row>,
    problems: Vec<String>,
    /// Quick translation, when `settings.yaml` turns it on.
    translate: Option<TranslateView>,
    /// Quick chat, when `settings.yaml` turns it on.
    chat: Option<ChatView>,
    /// The destinations of `send_to`.
    send_to: Vec<SendView>,
}

/// A destination of `send_to` the launcher can send to from a row's menu, or with its keys and Enter, whatever the
/// list shows.
#[derive(Serialize)]
struct SendView {
    /// What `run` takes to send to it.
    id: String,
    title: String,
    /// `None` when it has no keys of its own.
    modifier: Option<flintkey_core::modifier::Modifiers>,
}

fn send_views(session: &Session) -> Vec<SendView> {
    session
        .destinations()
        .map(|(index, destination)| SendView {
            id: flintkey_core::send::id(index, destination),
            title: destination.title.clone(),
            modifier: destination.modifier,
        })
        .collect()
}

// The launcher's commands run off the main thread (`async`): the main thread delivers key presses to the window,
// and these may wait for the session while a reload holds it.

#[tauri::command(async)]
fn open_session(state: State<'_, AppState>, query: String) -> View {
    let notices = std::mem::take(&mut *state.notices.lock().unwrap());
    let outputs = state.outputs.lock().unwrap().all();
    let Refreshed {
        rows,
        problems,
        translate,
        chat,
        send_to,
    } = refreshed(&state, &query);
    let (config_dir, opacity) = {
        let session = state.session.lock().unwrap();
        (session.config_dir().display().to_string(), session.settings().opacity)
    };
    View {
        rows,
        notices,
        outputs,
        problems,
        config_dir,
        opacity,
        showing: state.showing.lock().unwrap().id(),
        translate,
        translated: state.translated.lock().unwrap().take(),
        chat,
        send_to,
    }
}

/// The page shows output `last` and those before it: they can go once the window hides.
#[tauri::command(async)]
fn outputs_shown(state: State<'_, AppState>, last: u64) {
    state.outputs.lock().unwrap().seen(last);
}

#[tauri::command(async)]
fn refresh(state: State<'_, AppState>, query: String) -> Refreshed {
    refreshed(&state, &query)
}

fn refreshed(state: &AppState, query: &str) -> Refreshed {
    let mut problems = state.hotkeys.lock().unwrap().problems.clone();
    let mut session = state.session.lock().unwrap();
    problems.extend(session.problems());
    Refreshed {
        rows: session.search(query),
        problems,
        translate: translate_view(&session),
        chat: chat_view(&session),
        send_to: send_views(&session),
    }
}

#[tauri::command(async)]
fn search(state: State<'_, AppState>, query: String) -> Vec<Row> {
    state.session.lock().unwrap().search(&query)
}

/// The image of one of a row's `icons` (PNG, ICO, SVG, …). May fetch it from the web, so it runs on a thread of
/// its own rather than on the shared async workers.
#[tauri::command]
async fn icon(app: AppHandle, icon: IconRef) -> Result<tauri::ipc::Response, String> {
    let wanted = icon.clone();
    let image = tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().icons.image(&wanted))
        .await
        .map_err(|error| error.to_string())?;
    image
        .map(tauri::ipc::Response::new)
        .ok_or_else(|| format!("no image for {icon:?}"))
}

/// Runs a command. If no plan can be made, returns the error and keeps the window open.
/// Otherwise hides the window and launches on another thread (so waiting for 1Password does not freeze the window).
#[tauri::command]
fn run(app: AppHandle, state: State<'_, AppState>, id: String, showing: u64, query: String) -> Result<(), String> {
    // Repeated Enter presses or clicks send several requests. The window hides on the first one, so the
    // rest are for a list the user no longer sees. Accept only the first.
    if !state.showing.lock().unwrap().claim(showing) {
        return Ok(());
    }
    // The calculator's row: copy the answer to the typed text. Worked out again from the query, so what is copied
    // is what the input says now.
    if id == calc::ID && state.session.lock().unwrap().answers_calculations() {
        let Some(answer) = calc::evaluate(&query) else {
            state.showing.lock().unwrap().release(showing);
            return Err("The input is no longer a calculation".to_string());
        };
        copy_and_hide(app, answer.text, showing);
        return Ok(());
    }
    // A destination of `send_to`: hand the typed text over.
    let shell = std::env::var("SHELL").ok();
    let handover = state.session.lock().unwrap().handover(&id, &query, shell.as_deref());
    if let Some(handover) = handover {
        let sent = handover.and_then(|handover| send(&app, &state, handover, shell.as_deref()));
        if sent.is_err() {
            // Keep the window open so the user can pick something else.
            state.showing.lock().unwrap().release(showing);
        }
        return sent;
    }
    // One of Flintkey's own commands: the app does it itself.
    let own = state.session.lock().unwrap().own_request(&id, &query);
    if let Some(request) = own {
        match &request {
            builtin::Request::Settings(pane) => show_settings(&app, SettingsRequest::pane(*pane)),
            builtin::Request::NewCommand { title } => show_settings(&app, SettingsRequest::new_command(title.clone())),
            builtin::Request::ConfigFolder => hide_launcher(&app),
        }
        // Off the main thread: opening the folder waits for the system's opener, and recording reads and writes a file.
        std::thread::spawn(move || {
            if request == builtin::Request::ConfigFolder {
                open_config_folder(&app);
            }
            if let Err(error) = app.state::<AppState>().session.lock().unwrap().record_use(&id) {
                eprintln!("could not record the use of `{id}`: {error}");
            }
        });
        return Ok(());
    }
    let job = match plan_command(&state, &id, &query) {
        Ok(job) => job,
        Err(message) => {
            // Keep the window open so the user can pick another command.
            state.showing.lock().unwrap().release(showing);
            return Err(message);
        }
    };
    hide_launcher(&app);

    std::thread::spawn(move || execute_and_record(&app, &id, &job));
    Ok(())
}

/// Hands the launcher's text over as `handover` says, and hides the window. An error is one found before anything
/// was started; the window stays open for it.
fn send(app: &AppHandle, state: &AppState, handover: Handover, shell: Option<&str>) -> Result<(), String> {
    match handover {
        Handover::Launch(action) => {
            let path = std::env::var("PATH").ok();
            let plan = state
                .session
                .lock()
                .unwrap()
                .plan_action(&action, shell, path.as_deref())?;
            hide_launcher(app);
            let app = app.clone();
            // On another thread, like a command: opening waits for the system's opener.
            std::thread::spawn(move || {
                if let Err(error) = launch::execute(&plan, &OnePassword::locate()) {
                    notify(&app, format!("Could not send: {error}"));
                }
            });
            Ok(())
        }
        Handover::Spotlight(text) => {
            if !cfg!(target_os = "macos") {
                return Err("Spotlight is part of macOS".to_string());
            }
            hide_launcher(app);
            show_in_spotlight(app, text);
            Ok(())
        }
    }
}

/// Asks the system for Spotlight's results for `text`, which it shows in a Finder window.
fn show_in_spotlight(app: &AppHandle, text: String) {
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        // AppKit is asked on the main thread.
        let _ = app.run_on_main_thread(move || {
            use objc2_app_kit::NSWorkspace;
            use objc2_foundation::NSString;
            if !NSWorkspace::sharedWorkspace().showSearchResultsForQueryString(&NSString::from_str(&text)) {
                notify(&handle, "Spotlight could not show its results".to_string());
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, text);
}

/// Copies `text` to the clipboard, then hides the window. Copying first means that pasting right after the window
/// goes away pastes `text`. The copy runs on another thread: the caller may be on the main thread. If it fails, the
/// window stays open with the error and showing `showing` may run something else.
fn copy_and_hide(app: AppHandle, text: String, showing: u64) {
    std::thread::spawn(move || match clipboard::copy(&text) {
        Ok(()) => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                // Not if the window was closed and opened again meanwhile.
                if handle.state::<AppState>().showing.lock().unwrap().id() == showing {
                    hide_launcher(&handle);
                }
            });
        }
        Err(error) => {
            app.state::<AppState>().showing.lock().unwrap().release(showing);
            notify(&app, format!("Could not copy to the clipboard: {error}"));
        }
    });
}

/// Translates the launcher's text (quick translation). May ask 1Password for the API key and waits for the API, so
/// it runs on a thread of its own.
#[tauri::command]
async fn translate(app: AppHandle, text: String) -> Result<flintkey_core::translate::Translation, String> {
    let request = app.state::<AppState>().translations.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn_blocking(move || {
        let settings = app
            .state::<AppState>()
            .session
            .lock()
            .unwrap()
            .settings()
            .quick_translate
            .clone()
            .ok_or_else(|| "Quick translation is not set up in settings.yaml".to_string())?;
        let (shell, path) = (std::env::var("SHELL").ok(), std::env::var("PATH").ok());
        let state = app.state::<AppState>();
        let work_dir = state.state_dir.join("translate");
        let place = translating::Place {
            machine: launch::Machine {
                os: Os::current(),
                home: &state.home,
                shell: shell.as_deref(),
                path: path.as_deref(),
                terminal: None,
            },
            work_dir: &work_dir,
        };
        let outcome = translating::translate(&settings, &text, &place);
        // 1Password's prompt takes the focus, which hides the window, and the page forgets the request. Bring the
        // window back with the text and the answer.
        let asks_1password = settings.provider == flintkey_core::translate::Translator::Anthropic
            && matches!(
                settings
                    .api_key
                    .as_deref()
                    .and_then(flintkey_core::translate::KeySource::parse),
                Some(flintkey_core::translate::KeySource::OnePassword(_))
            );
        if asks_1password {
            let translated = Translated {
                text,
                result: outcome.as_ref().ok().cloned(),
                error: outcome.as_ref().err().cloned(),
            };
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let state = handle.state::<AppState>();
                let latest = state.translations.load(Ordering::SeqCst) == request;
                let hidden = handle
                    .get_webview_window(LAUNCHER)
                    .is_some_and(|window| !window.is_visible().unwrap_or(true));
                if latest && hidden {
                    *state.translated.lock().unwrap() = Some(translated);
                    show_launcher_on_main(&handle, Focus::Take);
                }
            });
        }
        outcome
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Reads a translation aloud.
#[tauri::command]
async fn speak(text: String, language: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || translating::speak(&text, &language))
        .await
        .map_err(|error| error.to_string())?
}

/// Copies a translation and hides the window, once per showing like a run.
#[tauri::command]
fn copy_text(app: AppHandle, state: State<'_, AppState>, text: String, showing: u64) {
    if state.showing.lock().unwrap().claim(showing) {
        forget_translation(&state);
        copy_and_hide(app, text, showing);
    }
}

/// What a menu item needs, for the first request of a showing only (see [`run`]): `None` for the others. After an error
/// the window stays open for another pick.
fn claimed<T>(
    state: &AppState,
    showing: u64,
    find: impl FnOnce(&Session) -> Result<T, String>,
) -> Result<Option<T>, String> {
    if !state.showing.lock().unwrap().claim(showing) {
        return Ok(None);
    }
    let found = find(&state.session.lock().unwrap());
    if found.is_err() {
        state.showing.lock().unwrap().release(showing);
    }
    found.map(Some)
}

/// Copies the URL command `id` opens with the values typed in `query`, and hides the window, once per showing like a
/// run. On an error the window stays open.
#[tauri::command]
fn copy_url(app: AppHandle, state: State<'_, AppState>, id: String, showing: u64, query: String) -> Result<(), String> {
    if let Some(url) = claimed(&state, showing, |session| session.url(&id, &query))? {
        forget_translation(&state);
        copy_and_hide(app, url, showing);
    }
    Ok(())
}

/// Shows the installed app `id` in Finder / Explorer and hides the window, once per showing like a run.
#[tauri::command]
fn reveal_app(app: AppHandle, state: State<'_, AppState>, id: String, showing: u64) -> Result<(), String> {
    let file = claimed(&state, showing, |session| {
        // Finder and Explorer are only started, so they cannot report that it was removed since the apps were read.
        let file = session.app_file(&id)?;
        if file.exists() {
            Ok(file)
        } else {
            Err(format!("{} no longer exists", file.display()))
        }
    })?;
    let Some(file) = file else { return Ok(()) };
    hide_launcher(&app);
    std::thread::spawn(move || {
        if let Err(error) = settings_ui::reveal_path(&file, true) {
            notify(&app, format!("Could not show {}: {error}", file.display()));
        }
    });
    Ok(())
}

/// Opens the settings window on a new command that opens the installed app `id`, once per showing like a run.
#[tauri::command]
fn new_app_command(app: AppHandle, state: State<'_, AppState>, id: String, showing: u64) -> Result<(), String> {
    if let Some(new) = claimed(&state, showing, |session| session.new_app(&id))? {
        show_settings(&app, SettingsRequest::new_app(new));
    }
    Ok(())
}

/// Starts a quick chat with the launcher's text: stops the agent of any earlier chat, hides the launcher and shows the
/// chat window, which takes the text with [`chat_session`].
#[tauri::command]
fn quick_chat(app: AppHandle, state: State<'_, AppState>, text: String) -> Result<(), String> {
    if text.trim().is_empty() {
        return Ok(());
    }
    if state.session.lock().unwrap().settings().quick_chat.is_none() {
        return Err("Quick chat is not set up in settings.yaml".to_string());
    }
    app.state::<agent::Agents>().reset();
    *state.chat_text.lock().unwrap() = Some(text);
    hide_launcher(&app);
    let Some(window) = app.get_webview_window(CHAT) else {
        return Err("The chat window is missing".to_string());
    };
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
    let _ = window.emit(EVENT_CHAT_OPENED, ());
    Ok(())
}

/// What the chat window needs for a conversation.
#[derive(Serialize)]
struct ChatSession {
    /// The text of a quick chat that has just begun, handed over once. `None` when there is none waiting.
    text: Option<String>,
    provider: flintkey_core::chat::Provider,
    model: String,
    inherit: bool,
    /// Whether Claude Code runs its commands in its sandbox (`quick_chat.sandbox`).
    sandbox: bool,
    /// The folder the agent runs in, for showing (`~` expanded).
    directory: String,
}

/// The chat settings and the text of the quick chat that has just begun (taken: asked again, it is `None`).
#[tauri::command(async)]
fn chat_session(state: State<'_, AppState>) -> Result<ChatSession, String> {
    let chat = state
        .session
        .lock()
        .unwrap()
        .settings()
        .quick_chat
        .clone()
        .ok_or_else(|| "Quick chat is not set up in settings.yaml".to_string())?;
    let directory = flintkey_core::chat::working_directory(chat.directory.as_deref(), &state.home, &state.state_dir);
    Ok(ChatSession {
        text: state.chat_text.lock().unwrap().take(),
        provider: chat.provider,
        model: chat.model,
        inherit: chat.inherit,
        sandbox: chat.sandbox,
        directory: directory.display().to_string(),
    })
}

/// Opens a link from the chat in the browser. Only web links.
#[tauri::command]
fn open_link(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only web links can be opened".to_string());
    }
    open::that_detached(&url).map_err(|error| error.to_string())
}

/// The chat window was closed: stop its agent and hide it.
fn close_chat(app: &AppHandle) {
    // A quick chat the page has not picked up yet (it was still loading, so it missed `chat-closed`) must not start
    // when the page asks for it afterwards.
    app.state::<AppState>().chat_text.lock().unwrap().take();
    app.state::<agent::Agents>().reset();
    if let Some(window) = app.get_webview_window(CHAT) {
        let _ = window.hide();
        let _ = window.emit(EVENT_CHAT_CLOSED, ());
    }
    sync_activation_policy(app);
}

/// On macOS the app stays out of the Dock and the app switcher, except while the settings window or the chat window is
/// open: then it behaves like a regular app, so the window can be found again with ⌘Tab and gets keyboard input.
fn sync_activation_policy(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let open = [SETTINGS, CHAT].iter().any(|label| {
            app.get_webview_window(label)
                .is_some_and(|window| window.is_visible().unwrap_or(false))
        });
        let policy = if open {
            tauri::ActivationPolicy::Regular
        } else {
            tauri::ActivationPolicy::Accessory
        };
        let _ = app.set_activation_policy(policy);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// A command about to run.
struct Job {
    title: String,
    plan: Plan,
    /// What to do with what it prints. `None`: it is started and left alone.
    output: Option<Output>,
}

/// `typed` is the launcher's input: the values after the command's keyword are its parameters.
fn plan_command(state: &AppState, id: &str, typed: &str) -> Result<Job, String> {
    let shell = std::env::var("SHELL").ok();
    let path = std::env::var("PATH").ok();
    let session = state.session.lock().unwrap();
    let plan = session.plan(id, typed, shell.as_deref(), path.as_deref())?;
    let (title, output) = session.output(id)?;
    Ok(Job { title, plan, output })
}

/// The help of command `id`, running its `help_run` the first time since the files were read. Runs on a thread of
/// its own: the command may take up to [`help::LIMIT`].
#[tauri::command]
async fn help(app: AppHandle, id: String) -> Result<Option<help::Help>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let shell = std::env::var("SHELL").ok();
        let path = std::env::var("PATH").ok();
        let job = state
            .session
            .lock()
            .unwrap()
            .help(&id, shell.as_deref(), path.as_deref())?;
        let Some(job) = job else { return Ok(None) };
        let ran = match job.output {
            HelpOutput::None => None,
            HelpOutput::Known(known) => Some(known),
            HelpOutput::Run { process, reading } => {
                let ran = help::capture(&process, help::LIMIT);
                state.session.lock().unwrap().remember_help(&id, reading, ran.clone());
                Some(ran)
            }
        };
        Ok(Some(help::Help::new(job.text, ran)))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Executes the plan and records the use. Failures are shown as notices. May wait for 1Password
/// authentication and, with `output`, for the script to end, so give it a thread of its own.
fn execute_and_record(app: &AppHandle, id: &str, job: &Job) {
    let record = || {
        // Do not bother the user over a failure to record it.
        if let Err(error) = app.state::<AppState>().session.lock().unwrap().record_use(id) {
            eprintln!("could not record the use of `{id}`: {error}");
        }
    };
    if let (Some(output), Plan::Spawn(process)) = (job.output, &job.plan) {
        match launch::resolve(process, &OnePassword::locate()) {
            Ok(process) => {
                if let Err(message) = deliver(app, id, &job.title, output, process, record) {
                    notify(app, message);
                }
            }
            Err(error) => notify(app, format!("`{id}` did not start: {error}")),
        }
        return;
    }
    match launch::execute(&job.plan, &OnePassword::locate()) {
        // The command has already started.
        Ok(()) => record(),
        Err(error) => notify(app, format!("`{id}` did not start: {error}")),
    }
}

/// Runs a script to its end and does with its output what `output` says. `process` holds the values of the secrets it
/// uses, and is dropped as soon as the script has started; `started` is called then. What it printed is neither logged
/// nor written to disk. An error says why there is nothing, for the user.
fn deliver(
    app: &AppHandle,
    id: &str,
    title: &str,
    output: Output,
    process: Process,
    started: impl FnOnce() + Send,
) -> Result<(), String> {
    let what = format!("`{id}`");
    let running = help::start(&process, None, &what)?;
    drop(process);
    // On another thread: it may wait for a lock or the disk, and the script's time limit must be watched meanwhile.
    let ran = std::thread::scope(|scope| {
        scope.spawn(started);
        running.finish(output::LIMIT, &what)
    })?;
    match output::finish(output, title, &ran).map_err(|reason| format!("`{id}` {reason}"))? {
        output::Finished::Show(shown) => {
            app.state::<AppState>().outputs.lock().unwrap().add(shown);
            // Like a notice: the user may be typing in another app by now.
            show_launcher(app, Focus::Leave);
            Ok(())
        }
        output::Finished::Copy(text) => {
            clipboard::copy(&text).map_err(|error| format!("Could not copy the output of `{id}`: {error}"))
        }
    }
}

/// Queues a notice and shows it in the window without taking keyboard input.
fn notify(app: &AppHandle, notice: String) {
    app.state::<AppState>().notices.lock().unwrap().push(notice);
    show_launcher(app, Focus::Leave);
}

/// A hotkey was pressed. Call off the main thread (running a command may wait for 1Password authentication).
fn fire(app: &AppHandle, shortcut: Shortcut) {
    let state = app.state::<AppState>();
    let target = state
        .hotkeys
        .lock()
        .unwrap()
        .registered
        .get(&shortcut)
        .map(|(target, _)| target.clone());
    match target {
        Some(Target::Launcher) => toggle_launcher(app),
        // A hotkey types nothing: optional parameters are empty (a required one rules out a hotkey).
        Some(Target::Command(id)) => match plan_command(&state, &id, "") {
            Ok(job) => execute_and_record(app, &id, &job),
            Err(message) => notify(app, format!("hotkey for `{id}`: {message}")),
        },
        None => {}
    }
}

#[tauri::command]
fn hide(app: AppHandle) {
    hide_launcher(&app);
}

/// The user closed the window on purpose: a quick translation still on its way must not bring it back.
fn forget_translation(state: &AppState) {
    state.translations.fetch_add(1, Ordering::SeqCst);
}

/// Reloads commands and re-registers the launcher and command hotkeys before returning. Call from the main thread
/// (registration waits on the main thread, so calling it from another thread while holding a lock can deadlock).
/// The launcher uses [`reload_in_background`] instead, so the main thread stays free for key presses.
fn sync_hotkeys(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (launcher, commands) = {
        let mut session = state.session.lock().unwrap();
        session.reload();
        (session.settings().hotkey.clone(), session.hotkeys())
    };
    register_hotkeys(app, &launcher, &commands);
}

/// Reads the commands, usage counts and apps on another thread, then registers the hotkeys on the main thread and
/// sends `event` to the windows. Can be called from any thread.
///
/// The disk is read without holding the session, so searches answer from the previous list meanwhile.
fn reload_in_background(app: &AppHandle, event: &'static str) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let reading = state.session.lock().unwrap().reading();
        let read = reading.read();
        // A reading overtaken by a newer one (another reload, or a save in the settings window) is dropped; the
        // newer one registers the hotkeys. The page still searches again, which answers from the newer list.
        let applied = state.session.lock().unwrap().apply(read);
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if applied {
                // Registered from the session as it is now, not as it was read: a save may have come in between.
                let state = handle.state::<AppState>();
                let (launcher, commands) = {
                    let session = state.session.lock().unwrap();
                    (session.settings().hotkey.clone(), session.hotkeys())
                };
                register_hotkeys(&handle, &launcher, &commands);
            }
            let _ = handle.emit(event, ());
        });
    });
}

/// Call from the main thread without holding the session.
fn register_hotkeys(app: &AppHandle, launcher: &str, commands: &[(String, String)]) {
    let state = app.state::<AppState>();
    let wanted = hotkeys::wanted(launcher, commands);
    let shortcuts = app.global_shortcut();
    let mut registry = state.hotkeys.lock().unwrap();
    registry.problems = hotkeys::apply(
        &mut registry.registered,
        wanted,
        |shortcut| shortcuts.register(shortcut).is_ok(),
        |shortcut| {
            let _ = shortcuts.unregister(shortcut);
        },
    );
}

fn rect(position: PhysicalPosition<i32>, size: tauri::PhysicalSize<u32>) -> Rect {
    Rect {
        x: position.x.into(),
        y: position.y.into(),
        width: size.width.into(),
        height: size.height.into(),
    }
}

/// Decides where to put the window according to the settings. `None` if monitor information is unavailable.
fn launcher_position(app: &AppHandle) -> Option<Position> {
    let primary = app.primary_monitor().ok().flatten();
    let monitors: Vec<Monitor> = app
        .available_monitors()
        .ok()?
        .iter()
        .map(|monitor| Monitor {
            bounds: rect(*monitor.position(), *monitor.size()),
            work_area: rect(monitor.work_area().position, monitor.work_area().size),
            scale_factor: monitor.scale_factor(),
            primary: primary
                .as_ref()
                .is_some_and(|primary| primary.position() == monitor.position()),
        })
        .collect();
    let cursor = app.cursor_position().ok().map(|cursor| (cursor.x, cursor.y));
    let display = app.state::<AppState>().session.lock().unwrap().settings().display;
    placement::place(Os::current(), &monitors, cursor, display, WINDOW_SIZE)
}

/// Whether showing the window also makes it the target of keyboard input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    /// The user asked for the window. It receives keyboard input.
    Take,
    /// The app shows a notice on its own. The user may be typing in another app, so do not take keyboard input
    /// (otherwise an Enter meant for the other app would run a command).
    Leave,
}

/// Shows the window. Can be called from any thread.
///
/// Applying settings, registering hotkeys and window operations all run on the main thread. Hotkey
/// registration waits on the main thread, so registering from another thread while holding a lock
/// deadlocks with the main thread waiting for the same lock.
fn show_launcher(app: &AppHandle, focus: Focus) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || show_launcher_on_main(&handle, focus));
}

fn show_launcher_on_main(app: &AppHandle, focus: Focus) {
    let Some(window) = app.get_webview_window(LAUNCHER) else {
        return;
    };
    let visible = window.is_visible().unwrap_or(false);
    if focus == Focus::Leave && !visible && !shows_without_key(app) {
        // A normal window takes keyboard input just by appearing. The notice waits for the next showing.
        return;
    }
    app.state::<AppState>().session.lock().unwrap().reload_settings();
    match launcher_position(app) {
        Some(Position::Logical { x, y }) => {
            let _ = window.set_position(LogicalPosition::new(x, y));
        }
        Some(Position::Physical { x, y }) => {
            let _ = window.set_position(PhysicalPosition::new(x, y));
            // Moving to a monitor with a different scale changes the physical size, so set the logical size again.
            let _ = window.set_size(LogicalSize::new(WINDOW_SIZE.0, WINDOW_SIZE.1));
        }
        None => {}
    }
    present(app, &window, focus);
    log_window(&window, &format!("shown focus={focus:?} was_visible={visible}"));
    #[cfg(target_os = "macos")]
    if diag::enabled() {
        for delay in [0, 1000, 3000] {
            let handle = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(delay));
                let _ = handle.clone().run_on_main_thread(move || {
                    let current = handle.state::<AppState>().showing.lock().unwrap().id();
                    // SAFETY: main thread.
                    let state = unsafe { format!("{} {}", panel::system_state(), panel::app_windows()) };
                    diag::log(&format!("after {delay}ms showing={current} {state}"));
                });
            });
        }
    }
    // Refreshing an already visible window continues the same showing. Keep its number.
    let state = app.state::<AppState>();
    let id = {
        let mut showing = state.showing.lock().unwrap();
        if visible { showing.id() } else { showing.begin() }
    };
    let _ = window.emit(EVENT_SHOWN, id);
    #[cfg(target_os = "macos")]
    if focus == Focus::Take && shows_without_key(app) {
        make_sure_keys_arrive(app, id, KEY_RETRIES);
        let start = app.state::<AppState>().showing.lock().unwrap().take_watch();
        if start {
            keep_siri_away(app, id);
        }
    }
    // The files and the app folders are read after the window is shown and off the main thread, which delivers
    // the key presses typed meanwhile. The page shows the previous list until the new one is loaded.
    reload_in_background(app, EVENT_REFRESHED);
}

/// How many times a showing checks that key presses reach the page, a beat apart.
#[cfg(target_os = "macos")]
const KEY_RETRIES: u32 = 5;
#[cfg(target_os = "macos")]
const KEY_CHECK_DELAY: std::time::Duration = std::time::Duration::from_millis(80);

/// Checks, once the event loop has run, that the panel became the key window with the web view as first responder,
/// and asks again when it did not. Right after switching apps, macOS sometimes leaves a just-shown panel without
/// key status (or another responder in front of the web view), and then every key press is dropped until the
/// window is shown again. Stops when the showing `id` is over.
#[cfg(target_os = "macos")]
fn make_sure_keys_arrive(app: &AppHandle, id: u64, retries: u32) {
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(KEY_CHECK_DELAY);
        let main = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            let Some(window) = main.get_webview_window(LAUNCHER) else {
                return;
            };
            let Ok(ns_window) = window.ns_window() else {
                return;
            };
            let current = main.state::<AppState>().showing.lock().unwrap().id();
            // SAFETY: this window became a panel at startup and stays open until the app exits. Main thread.
            let receives_keys = unsafe { panel::receives_keys(ns_window) };
            log_window(&window, &format!("key check showing={id} current={current}"));
            if let KeyCheck::Retake { retries_left } = key_check(id, current, receives_keys, retries) {
                // SAFETY: as above.
                unsafe { panel::show(ns_window, true) };
                log_window(&window, "retook the keyboard");
                if retries_left > 0 {
                    make_sure_keys_arrive(&main, id, retries_left);
                }
            }
        });
    });
}

/// Writes the window's keyboard state to the focus log, when it is enabled.
fn log_window(window: &WebviewWindow, event: &str) {
    if !diag::enabled() {
        return;
    }
    #[cfg(target_os = "macos")]
    if let Ok(ns_window) = window.ns_window()
        && window.state::<AppState>().panel.load(Ordering::Relaxed)
    {
        // SAFETY: this window became a panel at startup and stays open until the app exits. Main thread.
        let state = unsafe { panel::describe(ns_window) };
        diag::log(&format!("{event} {state}"));
        return;
    }
    diag::log(&format!("{event} focused={:?}", window.is_focused()));
}

/// Whether the focus log is on, so the page sends lines only then.
#[tauri::command]
fn focus_log_enabled() -> bool {
    diag::enabled()
}

/// A line from the page for the focus log. The page sends only fixed event descriptions; anything outside a small ASCII
/// set is replaced, so typed text cannot reach the file even by mistake.
#[tauri::command]
fn focus_log(window: WebviewWindow, message: String) {
    let message: String = message
        .chars()
        .take(200)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '=' | '_') {
                c
            } else {
                '?'
            }
        })
        .collect();
    log_window(&window, &format!("page {message}"));
}

#[cfg(target_os = "macos")]
const SIRI_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

/// While showing `id` lasts, closes any Siri input window that comes up and takes the keyboard back. macOS 27 can
/// put one up in the app at any moment (a Siri mark at the text field); while it is there, every key goes to it.
#[cfg(target_os = "macos")]
fn keep_siri_away(app: &AppHandle, id: u64) {
    let handle = app.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(SIRI_CHECK_INTERVAL);
            if handle.state::<AppState>().showing.lock().unwrap().id() != id {
                return;
            }
            let main = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                let current = main.state::<AppState>().showing.lock().unwrap().id();
                // SAFETY: main thread.
                let up = unsafe { panel::siri_input_window_up() };
                if watch_step(id, current, up) != WatchStep::Retake {
                    return;
                }
                if let Some(Ok(ns_window)) = main.get_webview_window(LAUNCHER).map(|window| window.ns_window()) {
                    // SAFETY: this window became a panel at startup and stays open until the app exits. Main thread.
                    unsafe { panel::show(ns_window, true) };
                }
            });
        }
    });
}

/// Whether the window can be shown without taking keyboard input. Only on macOS, when the panel conversion worked.
fn shows_without_key(app: &AppHandle) -> bool {
    #[cfg(target_os = "macos")]
    return app.state::<AppState>().panel.load(Ordering::Relaxed);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        false
    }
}

/// Shows the window. With `Focus::Take` it also receives keyboard input. Call from the main thread.
fn present(app: &AppHandle, window: &WebviewWindow, focus: Focus) {
    #[cfg(target_os = "macos")]
    if app.state::<AppState>().panel.load(Ordering::Relaxed) {
        if let Ok(ns_window) = window.ns_window() {
            // SAFETY: this window became a panel at startup and stays open until the app exits.
            // This is the main thread.
            unsafe { panel::show(ns_window, focus == Focus::Take) };
        }
        return;
    }
    let _ = app;
    // A normal window receives keyboard input from `show()` alone. `Focus::Leave` only gets here when
    // refreshing an already visible window, so do nothing.
    if focus == Focus::Take {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn hide_launcher(app: &AppHandle) {
    forget_translation(&app.state::<AppState>());
    hide_window(app);
}

/// Hides the window without forgetting a quick translation on its way: for when the focus moved elsewhere, which
/// 1Password's prompt does (the answer then brings the window back).
fn hide_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LAUNCHER) else {
        return;
    };
    let state = app.state::<AppState>();
    state.showing.lock().unwrap().end();
    state.has_key.store(false, Ordering::SeqCst);
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    let _ = window.hide();
    state.outputs.lock().unwrap().drop_seen();
    diag::log("hidden");
    // Without the panel, Flintkey is the frontmost app. Hiding the window alone does not return
    // keyboard input to the previous app.
    #[cfg(target_os = "macos")]
    if !app.state::<AppState>().panel.load(Ordering::Relaxed) {
        let _ = app.hide();
    }
    let _ = window.emit(EVENT_HIDDEN, ());
}

/// Hides the window if visible, shows it if hidden. Can be called from any thread.
fn toggle_launcher(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let visible = handle
            .get_webview_window(LAUNCHER)
            .is_some_and(|window| window.is_visible().unwrap_or(false));
        if visible {
            hide_launcher(&handle);
        } else {
            show_launcher_on_main(&handle, Focus::Take);
        }
    });
}

/// Whether the window holds keyboard input when a focus event arrives. `reported` is the event's value.
///
/// On macOS the event arrives late. If the window was shown again in the meantime, a stale "lost" event
/// would hide the freshly shown window, so check the current state. Other OSes use the event's value as is
/// (on Windows the event is about the WebView and `is_focused()` about the parent window; they differ).
fn holds_key_now(window: &tauri::Window, reported: bool) -> bool {
    if cfg!(target_os = "macos") {
        window.is_focused().unwrap_or(reported)
    } else {
        reported
    }
}

fn open_config_folder(app: &AppHandle) {
    let folder = app
        .state::<AppState>()
        .session
        .lock()
        .unwrap()
        .config_dir()
        .to_path_buf();
    // On first run there is no `commands` folder. Create it before opening so users see where commands go.
    let result = std::fs::create_dir_all(folder.join("commands")).and_then(|()| open::that_detached(&folder));
    if let Err(error) = result {
        let notice = format!("could not open {}: {error}", folder.display());
        app.state::<AppState>().notices.lock().unwrap().push(notice);
        show_launcher(app, Focus::Leave);
    }
}

/// Where the settings window should open. Kept by the app until the window's page takes it (`settings_request`), so
/// it is not lost when the page has not loaded yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SettingsRequest {
    /// The pane to show. `None` stays where the window was left.
    pane: Option<&'static str>,
    /// Start a new command with this title (which may be empty).
    new_command: Option<String>,
    /// Start a new command that opens this app.
    new_app: Option<session::NewApp>,
    /// Open the command file with this id.
    edit_command: Option<String>,
}

impl SettingsRequest {
    fn pane(pane: builtin::Pane) -> Self {
        Self {
            pane: Some(pane.name()),
            ..Self::default()
        }
    }

    fn new_command(title: String) -> Self {
        Self {
            pane: Some(builtin::Pane::Commands.name()),
            new_command: Some(title),
            ..Self::default()
        }
    }

    fn edit_command(id: String) -> Self {
        Self {
            pane: Some(builtin::Pane::Commands.name()),
            edit_command: Some(id),
            ..Self::default()
        }
    }

    fn new_app(app: session::NewApp) -> Self {
        Self {
            pane: Some(builtin::Pane::Commands.name()),
            new_app: Some(app),
            ..Self::default()
        }
    }
}

/// Shows the settings window as `request` says. Can be called from any thread.
///
/// On macOS the app normally stays out of the Dock and the app switcher. While the settings window is open it
/// behaves like a regular app, so the window can be found again with ⌘Tab and gets keyboard input.
fn show_settings(app: &AppHandle, request: SettingsRequest) {
    // A plain "show" must not throw away a request the page has not taken yet.
    if request != SettingsRequest::default() {
        *app.state::<AppState>().settings_request.lock().unwrap() = Some(request);
    }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        hide_launcher(&handle);
        let Some(window) = handle.get_webview_window(SETTINGS) else {
            return;
        };
        #[cfg(target_os = "macos")]
        let _ = handle.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.emit(EVENT_SETTINGS_SHOWN, ());
    });
}

fn hide_settings(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(SETTINGS) {
        let _ = window.hide();
    }
    sync_activation_policy(app);
}

const MENU_LICENSES: &str = "licenses";

/// Opens the settings window on Flintkey's license and the third-party notices. In the tray menu and in the app menu.
fn licenses_menu_item<R: tauri::Runtime>(app: &AppHandle<R>) -> tauri::Result<MenuItem<R>> {
    MenuItem::with_id(app, MENU_LICENSES, "Third-Party Licenses", true, None::<&str>)
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let about = MenuItem::with_id(app, "about", "About Flintkey", true, None::<&str>)?;
    let licenses = licenses_menu_item(app)?;
    let check_updates = update::menu_item(app)?;
    let show = MenuItem::with_id(app, "show", "Show Flintkey", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings\u{2026}", true, None::<&str>)?;
    let config = MenuItem::with_id(app, "config", "Open Config Folder", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Flintkey", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &about,
            &licenses,
            &check_updates,
            &PredefinedMenuItem::separator(app)?,
            &show,
            &settings,
            &config,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let tray = TrayIconBuilder::with_id("main")
        .tooltip("Flintkey")
        .menu(&menu)
        // A tray's handler hears every menu event, so this also answers the app menu's item of the same id.
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_launcher(app, Focus::Take),
            "about" => show_settings(app, SettingsRequest::pane(builtin::Pane::About)),
            MENU_LICENSES => show_settings(app, SettingsRequest::pane(builtin::Pane::Licenses)),
            update::MENU_ID => update::check(app),
            "settings" => show_settings(app, SettingsRequest::default()),
            "config" => open_config_folder(app),
            "quit" => app.exit(0),
            _ => {}
        });
    // Use a template image in the macOS menu bar so its color follows light/dark mode.
    #[cfg(target_os = "macos")]
    let tray = tray
        .icon(tauri::include_image!("icons/tray-template.png"))
        .icon_as_template(true);
    // In system trays, left click conventionally opens the window and right click the menu.
    // The app icon's plate is as dark as the taskbar, so at tray size only the small shape inside it shows.
    // The tray image has no plate and its shape fills the canvas.
    #[cfg(not(target_os = "macos"))]
    let tray = tray
        .icon(tauri::include_image!("icons/tray-windows.png"))
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_launcher(tray.app_handle(), Focus::Take);
            }
        });
    tray.build(app)?;
    Ok(())
}

fn main() -> ExitCode {
    // A command-line request is answered here, before anything of the app exists: once the app is being built, a
    // second process only makes the running one show its launcher, and nothing is returned to the caller.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(status) = cli::run(&args) {
        return status;
    }
    let home = std::env::home_dir().expect("the user has a home directory");
    let config_dir = paths::config_dir().expect("the user has a home directory");
    let state_dir = paths::state_dir().expect("the user has a home directory");
    diag::init(&state_dir);
    let state = AppState {
        session: Mutex::new(Session::new(
            config_dir.clone(),
            &state_dir,
            home.clone(),
            Os::current(),
        )),
        hotkeys: Mutex::new(Registry::default()),
        notices: Mutex::new(Vec::new()),
        outputs: Mutex::default(),
        showing: Mutex::new(Showing::default()),
        icons: icons::Icons::new(state_dir.join("icon-cache"), config_dir.clone()),
        has_key: AtomicBool::new(false),
        #[cfg(target_os = "macos")]
        panel: AtomicBool::new(false),
        translated: Mutex::new(None),
        translations: AtomicU64::new(0),
        chat_text: Mutex::new(None),
        settings_request: Mutex::new(None),
        home,
        state_dir,
    };

    let builder = tauri::Builder::default()
        // Launching a second instance shows the window of the running one.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_launcher(app, Focus::Take)
        }));
    // macOS writes its login item itself (`login.rs`).
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_autostart::Builder::new().build());
    // ⌘Q asks first (`quit.rs`): the default menu's Quit gives way to an item without the shortcut.
    #[cfg(target_os = "macos")]
    let builder = builder
        .menu(|app| {
            let menu = Menu::default(app)?;
            match menu.items()?.first().and_then(|item| item.as_submenu().cloned()) {
                Some(app_menu) => {
                    // Item 0 of Menu::default's app menu is About.
                    app_menu.insert(&licenses_menu_item(app)?, 1)?;
                    app_menu.insert(&update::menu_item(app)?, 2)?;
                    quit::replace_menu_item(app, &app_menu)?;
                }
                None => eprintln!("flintkey: the default menu has no app menu; its Quit quits without asking"),
            }
            Ok(menu)
        })
        .on_menu_event(|app, event| {
            if event.id().as_ref() == quit::MENU_ID {
                app.exit(0);
            }
        });
    builder
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        // For macOS media keys, the library calls this while holding its own lock.
                        // Re-registering hotkeys here would wait for that same lock and hang, so go through
                        // another thread (which hands window operations to the main thread).
                        let app = app.clone();
                        let shortcut = *shortcut;
                        std::thread::spawn(move || fire(&app, shortcut));
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .manage(update::Updates::default())
        .manage(agent::Agents::default())
        .invoke_handler(tauri::generate_handler![
            focus_log,
            focus_log_enabled,
            open_session,
            outputs_shown,
            refresh,
            search,
            icon,
            run,
            help,
            hide,
            translate,
            speak,
            copy_text,
            copy_url,
            reveal_app,
            new_app_command,
            quick_chat,
            chat_session,
            open_link,
            agent::agent_reset,
            agent::agent_start,
            agent::agent_respond,
            agent::agent_write,
            agent::agent_stop,
            settings_ui::settings_page,
            settings_ui::command_warnings,
            settings_ui::settings_save,
            settings_ui::settings_save_source,
            settings_ui::hotkey_check,
            settings_ui::commands_list,
            settings_ui::command_page,
            settings_ui::command_preview,
            settings_ui::command_parse,
            settings_ui::command_save,
            settings_ui::command_save_source,
            settings_ui::command_delete,
            settings_ui::command_set_enabled,
            settings_ui::command_try,
            settings_ui::reveal,
            settings_ui::launch_at_login,
            settings_ui::launch_at_login_set,
            settings_ui::open_keyboard_settings,
            settings_ui::open_settings,
            settings_ui::edit_command,
            settings_ui::settings_request,
            settings_ui::pick_folder,
            settings_ui::send_to_warnings,
            about::about_info,
            about::open_repository,
            about::third_party_notices,
        ])
        .setup(|app| {
            // Keep the app out of the Dock and the app switcher.
            #[cfg(target_os = "macos")]
            {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                let window = app
                    .get_webview_window(LAUNCHER)
                    .expect("the launcher window is configured");
                // SAFETY: setup runs on the main thread, and the window was just created and is alive.
                let converted = unsafe { panel::convert(window.ns_window()?) };
                app.state::<AppState>().panel.store(converted, Ordering::Relaxed);
                login::upgrade(app.handle());
                quit::watch_command_q(app.handle());
            }
            build_tray(app.handle())?;
            app.state::<AppState>().session.lock().unwrap().reload_settings();
            sync_hotkeys(app.handle());
            // `sync_hotkeys` does not wait for the Windows shell, so have its apps ready for the first showing.
            if cfg!(windows) {
                reload_in_background(app.handle(), EVENT_REFRESHED);
            }
            let config_dir = app
                .state::<AppState>()
                .session
                .lock()
                .unwrap()
                .config_dir()
                .to_path_buf();
            let handle = app.handle().clone();
            match watch::start(&config_dir, move || config_changed(&handle)) {
                Ok(watcher) => {
                    app.manage(ConfigWatcher { _watcher: watcher });
                }
                Err(error) => app.state::<AppState>().notices.lock().unwrap().push(format!(
                    "{} is not watched ({error}); changes are picked up when the launcher is shown",
                    config_dir.display()
                )),
            }
            // Without a working launcher hotkey the user has no obvious way to open the window, so tell them up front.
            if !app.state::<AppState>().hotkeys.lock().unwrap().has_launcher() {
                show_launcher(app.handle(), Focus::Leave);
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } if window.label() == SETTINGS => {
                api.prevent_close();
                hide_settings(window.app_handle());
            }
            // Kept for the next quick chat (its page stays loaded); the agent stops.
            WindowEvent::CloseRequested { api, .. } if window.label() == CHAT => {
                api.prevent_close();
                close_chat(window.app_handle());
            }
            // Everything below is about the launcher.
            _ if window.label() != LAUNCHER => {}
            WindowEvent::Focused(true) => {
                diag::log(&format!("focused(true) is_focused={:?}", window.is_focused()));
                let has_key = holds_key_now(window, true);
                window.state::<AppState>().has_key.store(has_key, Ordering::SeqCst);
            }
            WindowEvent::Focused(false) => {
                diag::log(&format!("focused(false) is_focused={:?}", window.is_focused()));
                // Hide only when a window that had keyboard input no longer has it. A window shown for a notice
                // never had keyboard input, so it does not hide here.
                let had_key = window.state::<AppState>().has_key.load(Ordering::SeqCst);
                if had_key && !holds_key_now(window, false) {
                    hide_window(window.app_handle());
                }
            }
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                hide_launcher(window.app_handle());
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("the application starts")
        .run(|app, event| {
            // A chat's agent must not outlive the app.
            if let tauri::RunEvent::Exit = event {
                app.state::<agent::Agents>().stop_all_and_wait();
            }
        });
    ExitCode::SUCCESS
}
