//! Which program puts text on the clipboard on each OS. The text is written to its standard input.
//!
//! Each is part of the OS (`pbcopy` on macOS, `clip` on Windows), except on Linux, where `wl-copy` (Wayland) or
//! `xclip` (X11) has to be installed.

use crate::Os;

/// The program and its arguments. `wayland` is whether the session is a Wayland one (`WAYLAND_DISPLAY` is set);
/// only Linux looks at it.
pub fn program(os: Os, wayland: bool) -> (&'static str, &'static [&'static str]) {
    match os {
        Os::Macos => ("pbcopy", &[]),
        // `clip` reads the console code page; the calculator only copies ASCII.
        Os::Windows => ("clip", &[]),
        Os::Linux if wayland => ("wl-copy", &[]),
        Os::Linux => ("xclip", &["-selection", "clipboard"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_os_uses_its_own_clipboard_program() {
        assert_eq!(program(Os::Macos, false), ("pbcopy", &[][..]));
        assert_eq!(program(Os::Windows, true), ("clip", &[][..]));
        assert_eq!(program(Os::Linux, true), ("wl-copy", &[][..]));
        assert_eq!(program(Os::Linux, false), ("xclip", &["-selection", "clipboard"][..]));
    }
}
