//! Built-in commands for the operating system itself (System Settings and its common panes, the screen saver,
//! locking the screen, restarting, logging out, Launchpad), so they work without a command file. Windows has Settings
//! and its pages; Linux has none.
//!
//! Like apps, they are listed only once something is typed.

use crate::command::{Action, Command};
use crate::store::StoredCommand;
use std::collections::BTreeMap;
use std::path::Path;

/// The prefix of a built-in command's id. No command file can have it (`:` is not in file names Flintkey writes).
pub const ID_PREFIX: &str = "system:";

pub const SYSTEM_SETTINGS: &str = "/System/Applications/System Settings.app";
/// System Settings opens the pane whose extension id follows this scheme. The ids are the `CFBundleIdentifier`s of
/// the `.appex` bundles in `/System/Library/ExtensionKit/Extensions`.
const SETTINGS_PANE_SCHEME: &str = "x-apple.systempreferences:";

/// Title, keywords and pane extension id.
const SETTINGS_PANES: &[(&str, &[&str], &str)] = &[
    ("Bluetooth Settings", &["bluetooth"], "com.apple.BluetoothSettings"),
    (
        "Wi-Fi Settings",
        &["wifi", "wi-fi"],
        "com.apple.wifi-settings-extension",
    ),
    ("Network Settings", &["network"], "com.apple.Network-Settings.extension"),
    (
        "VPN Settings",
        &["vpn"],
        "com.apple.NetworkExtensionSettingsUI.NESettingsUIExtension",
    ),
    (
        "Accessibility Settings",
        &["accessibility"],
        "com.apple.Accessibility-Settings.extension",
    ),
    // The pane has no address of its own for the shortcuts sheet; its "Keyboard Shortcuts…" button opens it.
    (
        "Keyboard Settings",
        &["keyboard", "shortcuts", "keyboard shortcuts"],
        "com.apple.Keyboard-Settings.extension",
    ),
    (
        "Siri Settings",
        &["siri", "apple intelligence"],
        "com.apple.Siri-Settings.extension",
    ),
    (
        "Desktop & Dock Settings",
        &["desktop", "dock", "mission control", "stage manager"],
        "com.apple.Desktop-Settings.extension",
    ),
    (
        "Displays Settings",
        &["displays", "display arrangement"],
        "com.apple.Displays-Settings.extension",
    ),
    // Not `security`: on a fresh install `se` would put this pane above System Settings, as keyword prefix
    // matches with equal use are ordered by title. The title still matches `security`.
    (
        "Privacy & Security Settings",
        &["privacy"],
        "com.apple.settings.PrivacySecurity.extension",
    ),
    (
        "Sound Settings",
        &["sound", "audio"],
        "com.apple.Sound-Settings.extension",
    ),
    (
        "Notifications Settings",
        &["notifications"],
        "com.apple.Notifications-Settings.extension",
    ),
    (
        "Trackpad Settings",
        &["trackpad"],
        "com.apple.Trackpad-Settings.extension",
    ),
    (
        "Login Items Settings",
        &["login items", "startup"],
        "com.apple.LoginItems-Settings.extension",
    ),
    (
        "Software Update",
        &["software update", "update"],
        "com.apple.Software-Update-Settings.extension",
    ),
];

/// The Settings app of Windows, as an item of the Apps folder (see [`crate::apps::APPS_FOLDER`]).
pub const WINDOWS_SETTINGS: &str =
    r"shell:AppsFolder\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
const WINDOWS_SETTINGS_SCHEME: &str = "ms-settings:";

/// Title, keywords and the page's name after `ms-settings:`. Windows opens the home page of Settings for a name it
/// does not know (or a device without the hardware), so a wrong one fails without an error.
///
/// A keyword ranks above every app, so a page has one only where it does not push a common app away from the first
/// letters typed for it (`no` for Notepad, `po` for PowerPoint, `cl` for Claude). The title matches the rest.
const WINDOWS_SETTINGS_PAGES: &[(&str, &[&str], &str)] = &[
    ("Display Settings", &["display", "displays"], "display"),
    ("Night Light Settings", &["night light"], "nightlight"),
    ("Sound Settings", &["sound", "audio"], "sound"),
    ("Notifications Settings", &[], "notifications"),
    ("Power Settings", &["sleep", "battery"], "powersleep"),
    ("Storage Settings", &[], "storagesense"),
    ("Clipboard Settings", &[], "clipboard"),
    ("About This PC", &["about this pc", "pc name"], "about"),
    ("Bluetooth Settings", &["bluetooth"], "bluetooth"),
    ("Printers Settings", &["printers", "scanners"], "printers"),
    ("Mouse Settings", &["mouse"], "mousetouchpad"),
    ("Touchpad Settings", &["touchpad", "trackpad"], "devices-touchpad"),
    ("Keyboard Settings", &["keyboard"], "easeofaccess-keyboard"),
    ("Network Settings", &["network"], "network-status"),
    ("Wi-Fi Settings", &["wifi", "wi-fi"], "network-wifi"),
    ("Ethernet Settings", &["ethernet"], "network-ethernet"),
    ("VPN Settings", &["vpn"], "network-vpn"),
    ("Proxy Settings", &["proxy"], "network-proxy"),
    (
        "Personalization Settings",
        &["personalization", "wallpaper"],
        "personalization",
    ),
    ("Taskbar Settings", &[], "taskbar"),
    (
        "Installed Apps Settings",
        &["installed apps", "uninstall"],
        "appsfeatures",
    ),
    ("Default Apps Settings", &["default apps"], "defaultapps"),
    ("Startup Apps Settings", &["startup", "login items"], "startupapps"),
    ("Accounts Settings", &[], "yourinfo"),
    (
        "Sign-in Options Settings",
        &["sign-in", "windows hello"],
        "signinoptions",
    ),
    ("Date & Time Settings", &["time zone"], "dateandtime"),
    ("Language Settings", &["language"], "regionlanguage"),
    ("Accessibility Settings", &["accessibility"], "easeofaccess"),
    ("Privacy & Security Settings", &["privacy"], "privacy"),
    ("Windows Update", &["windows update", "update"], "windowsupdate"),
];

/// The settings app whose page `url` opens (so the row can show that app's icon), as an `app:` value.
pub fn settings_app(url: &str) -> Option<&'static str> {
    if url.starts_with(SETTINGS_PANE_SCHEME) {
        Some(SYSTEM_SETTINGS)
    } else if url.starts_with(WINDOWS_SETTINGS_SCHEME) {
        Some(WINDOWS_SETTINGS)
    } else {
        None
    }
}

const LAUNCHPAD: &str = "/System/Applications/Launchpad.app";
/// macOS 26 replaced Launchpad with the Apps app.
const APPS: &str = "/System/Applications/Apps.app";

/// Restart and log out go through the login window, which asks for confirmation (with its usual countdown) and
/// lets apps save their documents. These are the events that ask first: `rrst` (kAEShowRestartDialog) and `logo`
/// (kAELogOut). Not `rlgo` (kAEReallyLogOut) or `rest` (kAERestart), which act at once.
const RESTART: &str = "/usr/bin/osascript -e 'tell application \"loginwindow\" to «event aevtrrst»'";
const LOG_OUT: &str = "/usr/bin/osascript -e 'tell application \"loginwindow\" to «event aevtlogo»'";
/// Turns the display off, which locks the screen when "Require password after the screen saver begins or display
/// is turned off" is set to Immediately (the default). It needs no permission, unlike sending ⌃⌘Q.
const LOCK: &str = "/usr/bin/pmset displaysleepnow";

/// The built-in commands for macOS. `exists` tells whether a path exists, so Launchpad can open the Apps app on
/// systems that no longer have Launchpad.
pub fn macos_commands(exists: impl Fn(&Path) -> bool) -> Vec<StoredCommand> {
    let launchpad = if exists(Path::new(LAUNCHPAD)) { LAUNCHPAD } else { APPS };
    let mut commands = vec![
        entry(
            "settings",
            "System Settings",
            &["settings", "preferences"],
            app(SYSTEM_SETTINGS),
        ),
        entry(
            "screen-saver",
            "Start Screen Saver",
            &["screensaver", "screen saver"],
            app("/System/Library/CoreServices/ScreenSaverEngine.app"),
        ),
        entry("lock", "Lock Screen", &["lock"], script(LOCK)),
        entry("restart", "Restart…", &["restart", "reboot"], script(RESTART)),
        entry("log-out", "Log Out…", &["logout", "log out"], script(LOG_OUT)),
        entry("launchpad", "Launchpad", &["launchpad", "apps"], app(launchpad)),
    ];
    commands.extend(panes(SETTINGS_PANES, SETTINGS_PANE_SCHEME));
    commands
}

/// The built-in commands for Windows.
pub fn windows_commands() -> Vec<StoredCommand> {
    let settings = entry(
        "settings",
        "Settings",
        &["settings", "preferences"],
        app(WINDOWS_SETTINGS),
    );
    std::iter::once(settings)
        .chain(panes(WINDOWS_SETTINGS_PAGES, WINDOWS_SETTINGS_SCHEME))
        .collect()
}

fn panes(panes: &'static [(&str, &[&str], &str)], scheme: &'static str) -> impl Iterator<Item = StoredCommand> {
    panes.iter().map(move |(title, keywords, pane)| {
        let id = format!("settings-{}", slug(title.trim_end_matches(" Settings")));
        let url = format!("{scheme}{pane}");
        entry(&id, title, keywords, Action::Url { url })
    })
}

/// `Privacy & Security` → `privacy-security`.
fn slug(title: &str) -> String {
    title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join("-")
}

fn app(path: &str) -> Action {
    Action::App {
        app: path.to_string(),
        args: Vec::new(),
    }
}

fn script(run: &str) -> Action {
    Action::Script {
        run: run.to_string(),
        cwd: None,
        env: BTreeMap::new(),
    }
}

fn entry(id: &str, title: &str, keywords: &[&str], action: Action) -> StoredCommand {
    StoredCommand {
        id: format!("{ID_PREFIX}{id}"),
        aliases: Vec::new(),
        command: Command {
            title: title.to_string(),
            enabled: true,
            keywords: keywords.iter().map(|keyword| keyword.to_string()).collect(),
            params: Vec::new(),
            help: None,
            help_run: None,
            hotkey: None,
            pin: false,
            icon: None,
            tags: Vec::new(),
            os: [].into(),
            output: None,
            action,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launchpad_app(commands: &[StoredCommand]) -> String {
        let launchpad = commands.iter().find(|stored| stored.id == "system:launchpad").unwrap();
        match &launchpad.command.action {
            Action::App { app, .. } => app.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn restart_and_log_out_use_the_events_that_ask_for_confirmation() {
        // Act / Assert
        assert!(RESTART.contains("«event aevtrrst»"));
        assert!(LOG_OUT.contains("«event aevtlogo»"));
    }

    #[test]
    fn launchpad_opens_the_apps_app_where_launchpad_is_gone() {
        // Act
        let old = macos_commands(|_| true);
        let new = macos_commands(|path| path != Path::new(LAUNCHPAD));

        // Assert
        assert_eq!(launchpad_app(&old), LAUNCHPAD);
        assert_eq!(launchpad_app(&new), APPS);
    }

    #[test]
    fn every_built_in_command_has_a_system_id_and_a_keyword() {
        // Act
        let commands = macos_commands(|_| true);

        // Assert
        let ids: Vec<&str> = commands.iter().map(|stored| stored.id.as_str()).collect();
        assert_eq!(
            ids[..6],
            [
                "system:settings",
                "system:screen-saver",
                "system:lock",
                "system:restart",
                "system:log-out",
                "system:launchpad"
            ]
        );
        assert!(ids.contains(&"system:settings-privacy-security"));
        assert!(ids.contains(&"system:settings-wi-fi"));
        assert!(ids.contains(&"system:settings-software-update"));
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
        assert!(commands.iter().all(|stored| !stored.command.keywords.is_empty()));
    }

    #[test]
    fn settings_panes_open_by_their_extension_id() {
        // Act
        let commands = macos_commands(|_| true);

        // Assert
        let bluetooth = commands
            .iter()
            .find(|stored| stored.id == "system:settings-bluetooth")
            .unwrap();
        assert_eq!(bluetooth.command.title, "Bluetooth Settings");
        match &bluetooth.command.action {
            Action::Url { url } => {
                assert_eq!(url, "x-apple.systempreferences:com.apple.BluetoothSettings");
                assert_eq!(settings_app(url), Some(SYSTEM_SETTINGS));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(settings_app("https://example.com/"), None);
    }

    #[test]
    fn windows_settings_pages_have_ids_and_keywords_of_their_own() {
        // Act
        let commands = windows_commands();

        // Assert
        let mut ids: Vec<&str> = commands.iter().map(|stored| stored.id.as_str()).collect();
        let mut keywords: Vec<&str> = commands
            .iter()
            .flat_map(|stored| stored.command.keywords.iter().map(String::as_str))
            .collect();
        let (all_ids, all_keywords) = (ids.len(), keywords.len());
        ids.sort();
        ids.dedup();
        keywords.sort();
        keywords.dedup();
        assert_eq!(ids.len(), all_ids);
        assert_eq!(keywords.len(), all_keywords);
        let bluetooth = commands
            .iter()
            .find(|stored| stored.id == "system:settings-bluetooth")
            .unwrap();
        match &bluetooth.command.action {
            Action::Url { url } => {
                assert_eq!(url, "ms-settings:bluetooth");
                assert_eq!(settings_app(url), Some(WINDOWS_SETTINGS));
            }
            other => panic!("{other:?}"),
        }
    }
}
