//! Which program puts text on the clipboard on each OS, and the bytes to write to its standard input.
//!
//! Each is part of the OS (`pbcopy` on macOS, `clip` on Windows), except on Linux, where `wl-copy` (Wayland) or
//! `xclip` (X11) has to be installed.

use crate::Os;

/// The program and its arguments. `wayland` is whether the session is a Wayland one (`WAYLAND_DISPLAY` is set);
/// only Linux looks at it.
pub fn program(os: Os, wayland: bool) -> (&'static str, &'static [&'static str]) {
    match os {
        Os::Macos => ("pbcopy", &[]),
        Os::Windows => ("clip", &[]),
        Os::Linux if wayland => ("wl-copy", &[]),
        Os::Linux => ("xclip", &["-selection", "clipboard"]),
    }
}

/// `text` as the program reads it. `clip` takes text in the console's code page unless it starts with a UTF-16
/// byte order mark, so on Windows it gets UTF-16LE with the mark (otherwise Japanese text arrives garbled). The others
/// read UTF-8.
pub fn input(os: Os, text: &str) -> Vec<u8> {
    match os {
        Os::Windows => [0xFF, 0xFE]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        Os::Macos | Os::Linux => text.as_bytes().to_vec(),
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

    #[test]
    fn windows_gets_utf16_with_a_byte_order_mark() {
        assert_eq!(input(Os::Windows, "aあ"), vec![0xFF, 0xFE, 0x61, 0x00, 0x42, 0x30]);
        assert_eq!(input(Os::Macos, "aあ"), "aあ".as_bytes());
    }
}
