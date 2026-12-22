//! Check for Updates… (ported from cyberneura/dagscape's `update.rs`). Only the menu item checks: there is no
//! automatic check, and nothing is downloaded or installed without the user's consent.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::menu::MenuItem;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_dialog::{DialogExt, MessageDialogBuilder, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use tauri_plugin_updater::UpdaterExt;

pub const MENU_ID: &str = "check-for-updates";
const IDLE_LABEL: &str = "Check for Updates\u{2026}";
// The plugin has no timeout by default, so a stalled connection would leave the menu items disabled for good.
// reqwest's timeout covers the whole request until the body is read, so the download one is long enough to finish on
// a slow line.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// The menu items (the tray menu's and, on macOS, the app menu's) double as the progress display: nothing else is on
/// screen during the download, and keeping them disabled stops a second run from starting.
#[derive(Default)]
pub struct Updates {
    items: Mutex<Vec<MenuItem<Wry>>>,
    busy: AtomicBool,
    /// Windows only: the app was taken down for the installer (`on_before_exit`), which then failed to start.
    torn_down: AtomicBool,
}

impl Updates {
    fn show(&self, text: &str, enabled: bool) {
        for item in self.items.lock().unwrap().iter() {
            let _ = item.set_text(text);
            let _ = item.set_enabled(enabled);
        }
    }
}

/// A `Check for Updates…` item. Every item made here shows the same progress.
pub fn menu_item(app: &AppHandle) -> tauri::Result<MenuItem<Wry>> {
    let item = MenuItem::with_id(app, MENU_ID, IDLE_LABEL, true, None::<&str>)?;
    app.state::<Updates>().items.lock().unwrap().push(item.clone());
    Ok(item)
}

/// A sheet on the settings window, which is shown first (on About) when it is hidden. Without a parent, macOS shows
/// a system alert (`CFUserNotification`) at a place unrelated to any Flintkey window, sometimes on another display.
/// The window is looked at again for each dialog: one closed since the previous dialog would carry an invisible sheet
/// that nobody can answer, leaving the menu items disabled.
fn message(app: &AppHandle, text: String) -> MessageDialogBuilder<Wry> {
    let builder = app.dialog().message(text);
    let Some(window) = app.get_webview_window(crate::SETTINGS) else {
        return builder;
    };
    if !window.is_visible().unwrap_or(false) {
        // Queued on the main thread before the dialog plugin queues the sheet, so the window is up when it begins.
        crate::show_settings(app, crate::SettingsRequest::pane(flintkey_core::builtin::Pane::About));
    }
    builder.parent(&window)
}

pub fn check(app: &AppHandle) {
    let state = app.state::<Updates>();
    // Clicks queued before the items were disabled must not start a second run.
    if state.busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = run(&app).await;
        let state = app.state::<Updates>();
        state.show(IDLE_LABEL, true);
        state.busy.store(false, Ordering::Release);
        let Err(text) = outcome else {
            return;
        };
        if state.torn_down.load(Ordering::Acquire) {
            // The tray icon and the single-instance lock are gone and the agents are stopped, so the app cannot go on
            // as it was. The windows have been hidden too, hence no parent. The hotkeys are let go now, so a Flintkey
            // started again while this is up can take them.
            let _ = app.global_shortcut().unregister_all();
            let quitting = app.clone();
            app.dialog()
                .message(format!("{text}\n\nFlintkey will quit now. Start it again."))
                .title("Could not update Flintkey")
                .kind(MessageDialogKind::Error)
                .show(move |_| quitting.exit(0));
            return;
        }
        message(&app, text)
            .title("Could not update Flintkey")
            .kind(MessageDialogKind::Error)
            .show(|_| {});
    });
}

async fn run(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<Updates>();
    state.show("Checking for Updates\u{2026}", false);

    let quitting = app.clone();
    let update = app
        .updater_builder()
        .timeout(CHECK_TIMEOUT)
        // Windows only: the plugin then starts the installer and ends the process with `std::process::exit`, which
        // skips `RunEvent::Exit`, so a chat's agent is stopped here. Replaces the plugin's own hook, which only did
        // `cleanup_before_exit`.
        .on_before_exit(move || {
            quitting.state::<Updates>().torn_down.store(true, Ordering::Release);
            quitting.state::<crate::agent::Agents>().stop_all_and_wait();
            quitting.cleanup_before_exit();
        })
        .build()
        .map_err(|error| format!("Could not check for updates: {error}"))?
        .check()
        .await
        .map_err(|error| format!("Could not check for updates: {error}"))?;
    let Some(mut update) = update else {
        let current = app.package_info().version.to_string();
        message(app, format!("Flintkey {current} is the newest version."))
            .title("You're up to date")
            .kind(MessageDialogKind::Info)
            .show(|_| {});
        return Ok(());
    };

    let question = format!(
        "Flintkey {} is available. You have {}.\n\nDownload it, install it and restart Flintkey now?",
        update.version, update.current_version
    );
    let dialog = message(app, question)
        .title("A new version of Flintkey is available")
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Install and Restart".into(),
            "Later".into(),
        ));
    let install = tauri::async_runtime::spawn_blocking(move || dialog.blocking_show())
        .await
        .unwrap_or(false);
    if !install {
        return Ok(());
    }

    update.timeout = Some(DOWNLOAD_TIMEOUT);
    state.show("Downloading Update\u{2026}", false);
    let mut received: u64 = 0;
    let mut shown_percent = None;
    // On Windows this does not return once the installer has started: the plugin starts the NSIS installer (which
    // starts Flintkey again when it is done) and exits the process.
    update
        .download_and_install(
            |chunk, total| {
                received += chunk as u64;
                let Some(total) = total.filter(|total| *total > 0) else {
                    return;
                };
                let percent = (received * 100 / total).min(100);
                if shown_percent != Some(percent) {
                    shown_percent = Some(percent);
                    state.show(&format!("Downloading Update\u{2026} {percent}%"), false);
                }
            },
            || state.show("Installing Update\u{2026}", false),
        )
        .await
        .map_err(|error| format!("Could not install Flintkey {}: {error}", update.version))?;

    // Flintkey opens nothing that a new process would need to be told about, so the launch arguments do. The
    // single-instance lock is released before the new process starts, and a running chat's agent is stopped on the
    // way out (`RunEvent::Exit`).
    app.restart();
}
