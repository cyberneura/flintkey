//! Puts text on the clipboard with the OS's own program ([`flintkey_core::clipboard::program`]).

use flintkey_core::Os;
use std::io::Write;
use std::process::{Command, Stdio};

/// Copies `text`. Waits for the program, so call it off the main thread.
pub fn copy(text: &str) -> Result<(), String> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let os = Os::current();
    let (program, args) = flintkey_core::clipboard::program(os, wayland);
    let mut command = Command::new(program);
    // `pbcopy` reads its input in the locale's encoding, and an app started from the Dock may have no locale set.
    if os == Os::Macos {
        command.env("LC_CTYPE", "UTF-8");
    }
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("`{program}` could not start: {error}"))?;
    // Dropping the pipe after writing closes it, so the program sees the end of its input.
    let written = child
        .stdin
        .take()
        .ok_or_else(|| format!("`{program}` has no input"))
        .and_then(|mut stdin| {
            stdin
                .write_all(&flintkey_core::clipboard::input(os, text))
                .map_err(|error| error.to_string())
        });
    let status = child.wait().map_err(|error| error.to_string())?;
    written?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{program}` failed ({status})"))
    }
}
