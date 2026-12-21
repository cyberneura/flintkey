//! ⌘Q asks before quitting (macOS only; ported from cyberneura/dagscape's `quit.rs`).
//!
//! - ⌘Q in the settings or the chat window shows a "Quit Flintkey?" sheet on that window. ⌘Q in the
//!   launcher (a panel that hides when it loses the focus, so it cannot carry a sheet) shows a
//!   free-standing alert. Quit quits; on a sheet a second ⌘Q quits too. The free-standing alert is
//!   drawn by the system (rfd uses `CFUserNotificationDisplayAlert` without a parent window), so
//!   key presses go to it and not to this app: there only its buttons answer.
//! - Choosing `Quit Flintkey` in the app menu or the menu bar icon's menu with the mouse quits
//!   without asking.
//!
//! The Dock's Quit, logging out and shutting down go through `terminate:` and are not affected.

use std::ptr::{NonNull, null_mut};
use std::sync::{Arc, Mutex};

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSWindow};
use tauri::menu::{MenuItem, Submenu};
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

pub const MENU_ID: &str = "app-menu-quit";

/// kVK_ANSI_Q: the Q position, which is Q in the QWERTY layer that non-Latin layouts switch to
/// while ⌘ is held
const KEY_CODE_Q: u16 = 12;

/// The windows that carry the question as a sheet
const SHEET_WINDOWS: [&str; 2] = [crate::SETTINGS, crate::CHAT];

/// What the monitor remembers between two ⌘Q presses
enum Asking {
    No,
    /// The question is a sheet on the window `label`. `sheet` is the sheet's NSWindow (its address),
    /// read once AppKit has attached it; 0 until then. A second ⌘Q quits only while that same sheet
    /// is up, not another one (a folder picker that was waiting behind it)
    Sheet {
        label: String,
        sheet: usize,
    },
    /// A free-standing alert (⌘Q came from the launcher). Only its buttons answer it
    Alert,
}

/// Puts a shortcut-less `Quit Flintkey` where Menu::default's Quit (a `terminate:` item) was.
///
/// The predefined item sends `terminate:` straight to NSApp and cannot tell a click from ⌘Q. Ours has
/// no shortcut on purpose: a ⌘Q the monitor below does not see (a menu being tracked, a monitor that
/// failed to install) then does nothing instead of quitting without asking.
pub fn replace_menu_item<R: Runtime>(app: &AppHandle<R>, app_menu: &Submenu<R>) -> tauri::Result<()> {
    let position = app_menu.items()?.iter().position(|item| {
        item.as_predefined_menuitem()
            .and_then(|item| item.text().ok())
            .is_some_and(|text| text.starts_with("Quit"))
    });
    match position {
        Some(position) => {
            let label = format!("Quit {}", app.package_info().name);
            app_menu.remove_at(position)?;
            app_menu.insert(&MenuItem::with_id(app, MENU_ID, label, true, None::<&str>)?, position)?;
        }
        // Menu::default changed shape: its Quit (with ⌘Q, without asking) is still there
        None => eprintln!("flintkey: the app menu's Quit was not found; it quits without asking"),
    }
    Ok(())
}

/// Must run on the main thread. AppKit calls local monitors from `-[NSApplication sendEvent:]`,
/// on the main thread and before key equivalents reach the menu, and returning nil drops the event.
pub fn watch_command_q(app: &AppHandle) {
    let asking = Arc::new(Mutex::new(Asking::No));
    let app = app.clone();
    let handler = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: AppKit hands the monitor a valid event for the duration of the call
        let key = unsafe { event.as_ref() };
        if !is_command_q(key) {
            return event.as_ptr();
        }
        // Holding ⌘Q must not answer the question it has just asked
        if key.isARepeat() {
            return null_mut();
        }
        // The monitor runs on the main thread
        let Some(mtm) = MainThreadMarker::new() else {
            return null_mut();
        };
        let mut state = asking.lock().unwrap_or_else(|e| e.into_inner());
        // The answer reaches `ask`'s callback on another thread after the question has closed. A
        // ⌘Q in between must not count as agreeing to a question the user has just cancelled, so a
        // second ⌘Q quits only while the question is still up and the ⌘Q was sent to it
        let mut forward = None;
        let agreed = match &*state {
            Asking::No => None,
            Asking::Sheet { label, sheet } => app.get_webview_window(label).map(|window| {
                let asking_now = *sheet != 0 && attached_sheet(&window) == Some(*sheet);
                if asking_now && !sent_to_window_or_sheet(key, &window, mtm) {
                    // ⌘Q from another window (the launcher, the other of settings / chat): bring
                    // the question that is waiting to the front (below, without the lock) instead
                    // of swallowing the key
                    forward = Some(window);
                    return false;
                }
                asking_now
            }),
            Asking::Alert => Some(false),
        };
        if let Some(window) = forward {
            drop(state);
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
            return null_mut();
        }
        match agreed {
            Some(true) => app.exit(0),
            Some(false) => {}
            None => {
                let target = sheet_window(&app, key, mtm);
                // A sheet that is already up (a folder picker) would hide this one behind it, and a
                // second ⌘Q would then quit without the question ever being seen
                if !target.as_ref().is_some_and(has_sheet) {
                    *state = match &target {
                        Some(window) => Asking::Sheet {
                            label: window.label().to_string(),
                            sheet: 0,
                        },
                        None => Asking::Alert,
                    };
                    drop(state);
                    ask(&app, target, asking.clone());
                }
            }
        }
        null_mut()
    });
    // SAFETY: called on the main thread (from setup); the handler returns the event or nil
    let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler) };
    match monitor {
        // The monitor has to live as long as the app, so its token is never released
        Some(monitor) => std::mem::forget(monitor),
        None => eprintln!("flintkey: could not watch for ⌘Q; only the Quit menu items quit"),
    }
}

/// Reads the character ⌘ produces, as the menu does: without modifiers, "Dvorak - QWERTY ⌘" gives
/// `'` on the Q key and `q` on the X key. Layouts whose ⌘ layer is not ASCII are matched by position.
fn is_command_q(event: &NSEvent) -> bool {
    let held = event.modifierFlags()
        & (NSEventModifierFlags::Command
            | NSEventModifierFlags::Shift
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Control);
    // Shift-⌘Q is the system's Log Out and Option-⌘Q is AppKit's Quit and Keep Windows
    if held != NSEventModifierFlags::Command {
        return false;
    }
    match event.characters().map(|chars| chars.to_string()) {
        Some(chars) if chars.is_ascii() => chars.eq_ignore_ascii_case("q"),
        _ => event.keyCode() == KEY_CODE_Q,
    }
}

fn is_window(window: &NSWindow, tauri_window: &WebviewWindow) -> bool {
    tauri_window
        .ns_window()
        .is_ok_and(|pointer| std::ptr::eq(window, pointer as *const NSWindow))
}

/// The settings / chat window the key event went to (or to a sheet on it), if it is visible
fn sheet_window(app: &AppHandle, event: &NSEvent, mtm: MainThreadMarker) -> Option<WebviewWindow> {
    SHEET_WINDOWS
        .iter()
        .filter_map(|label| app.get_webview_window(label))
        .find(|window| window.is_visible().unwrap_or(false) && sent_to_window_or_sheet(event, window, mtm))
}

fn sent_to_window_or_sheet(event: &NSEvent, window: &WebviewWindow, mtm: MainThreadMarker) -> bool {
    let Some(target) = event.window(mtm) else {
        return false;
    };
    is_window(&target, window) || target.sheetParent().is_some_and(|parent| is_window(&parent, window))
}

fn attached_sheet(window: &WebviewWindow) -> Option<usize> {
    let pointer = window.ns_window().ok()?;
    // SAFETY: ns_window() returns the window's live NSWindow, and this runs on the main thread
    let window = unsafe { &*(pointer as *const NSWindow) };
    window.attachedSheet().map(|sheet| &*sheet as *const NSWindow as usize)
}

fn has_sheet(window: &WebviewWindow) -> bool {
    attached_sheet(window).is_some()
}

fn ask(app: &AppHandle, target: Option<WebviewWindow>, asking: Arc<Mutex<Asking>>) {
    let name = app.package_info().name.clone();
    let message = if target.is_some() {
        "Press ⌘Q again to quit."
    } else {
        "The hotkeys stop working until Flintkey is opened again."
    };
    let mut dialog = app
        .dialog()
        .message(message)
        .title(format!("Quit {name}?"))
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom("Quit".into(), "Cancel".into()));
    // A sheet on the window that got ⌘Q; without a parent rfd shows a system alert
    if let Some(window) = &target {
        dialog = dialog.parent(window);
    }
    let quitting = app.clone();
    let answered = asking.clone();
    dialog.show(move |quit| {
        // After Quit, `asking` stays set while the app exits, so a ⌘Q on the way does not ask again
        if quit {
            quitting.exit(0);
        } else {
            *answered.lock().unwrap_or_else(|e| e.into_inner()) = Asking::No;
        }
    });
    // On the main thread the dialog plugin (run_on_main_thread) and rfd (dispatch2's run_on_main)
    // run their closures at once, so `show` has begun the sheet before it returns. This closure
    // runs at once too; going through run_on_main_thread keeps the order if that ever changes
    if let Some(window) = target {
        let _ = app.run_on_main_thread(move || {
            let mut state = asking.lock().unwrap_or_else(|e| e.into_inner());
            if let Asking::Sheet { label, sheet } = &mut *state
                && *label == window.label()
            {
                *sheet = attached_sheet(&window).unwrap_or(0);
            }
        });
    }
}
