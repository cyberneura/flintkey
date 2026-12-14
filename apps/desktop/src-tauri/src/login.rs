//! Starting Flintkey when the user logs in.
//!
//! On macOS the login item is a LaunchAgent that Flintkey writes itself, so that it can say the process is
//! interactive (`flintkey_core::login_item` has the reason). On other systems `tauri-plugin-autostart` keeps the item.

pub use item::*;

#[cfg(target_os = "macos")]
mod item {
    use crate::AppState;
    use flintkey_core::login_item;
    use std::io::ErrorKind;
    use std::path::PathBuf;
    use tauri::{AppHandle, Manager};

    fn path(app: &AppHandle) -> PathBuf {
        login_item::path(&app.state::<AppState>().home, &app.package_info().name)
    }

    pub fn is_enabled(app: &AppHandle) -> Result<bool, String> {
        path(app).try_exists().map_err(|error| error.to_string())
    }

    pub fn set(app: &AppHandle, enabled: bool) -> Result<(), String> {
        let path = path(app);
        if !enabled {
            return match std::fs::remove_file(&path) {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error.to_string()),
                _ => Ok(()),
            };
        }
        let program = std::env::current_exe()
            .and_then(|program| program.canonicalize())
            .map_err(|error| error.to_string())?;
        let program = program
            .to_str()
            .ok_or_else(|| format!("{} is not UTF-8", program.display()))?;
        let plist = login_item::launch_agent(&app.package_info().name, program);
        login_item::write(&path, &plist).map_err(|error| error.to_string())
    }

    /// Replaces a login item an earlier version wrote, which has no process type. launchd reads the file at the
    /// next login.
    ///
    /// Call from the main thread, where the settings window's commands change the same file: on another thread this
    /// could write back an item the user has just turned off.
    pub fn upgrade(app: &AppHandle) {
        let path = path(app);
        let existing = match std::fs::read_to_string(&path) {
            Ok(existing) => existing,
            // No login item, or one that is not text: nothing Flintkey wrote.
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => return,
            Err(error) => {
                eprintln!("could not read {}: {error}", path.display());
                return;
            }
        };
        if let Some(upgraded) = login_item::upgraded(&existing, &app.package_info().name)
            && let Err(error) = login_item::write(&path, &upgraded)
        {
            eprintln!("could not upgrade {}: {error}", path.display());
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod item {
    use tauri::AppHandle;
    use tauri_plugin_autostart::ManagerExt;

    pub fn is_enabled(app: &AppHandle) -> Result<bool, String> {
        app.autolaunch().is_enabled().map_err(|error| error.to_string())
    }

    pub fn set(app: &AppHandle, enabled: bool) -> Result<(), String> {
        let manager = app.autolaunch();
        let changed = if enabled { manager.enable() } else { manager.disable() };
        changed.map_err(|error| error.to_string())
    }
}
