//! The macOS login item: a LaunchAgent in `~/Library/LaunchAgents` that starts Flintkey when the user logs in.
//!
//! launchd limits the CPU use and I/O of a job that does not say what kind of process it is (`launchd.plist(5)`).
//! Measured on macOS 27, every thread of such a job runs at priority 20 where an ordinary process has 31, so on a
//! busy machine the app answers its hotkey seconds late while apps started from Finder stay quick. `ProcessType`
//! `Interactive` gives the job the limits of an app, which is none.

use crate::atomic::write_atomically;
use std::io;
use std::path::{Path, PathBuf};

const HEADER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
"#;

/// Where the login item named `label` is kept.
pub fn path(home: &Path, label: &str) -> PathBuf {
    home.join("Library").join("LaunchAgents").join(format!("{label}.plist"))
}

/// The LaunchAgent that starts `program` at login.
pub fn launch_agent(label: &str, program: &str) -> String {
    format!(
        "{HEADER}<dict>
  <key>Label</key>
  <string>{}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
</dict>
</plist>
",
        escaped(label),
        escaped(program)
    )
}

/// The login item to put in place of `existing`, when `existing` is the one Flintkey used to write, which has no
/// process type. `None` for anything else: a file that differs from that one anywhere but in the program path was
/// changed by its owner, and is theirs. The program path is carried over as it is.
///
/// Reading the property list to add the key to whatever it holds would also reach files changed by hand, but then
/// what is written back is only as faithful as the reader.
pub fn upgraded(existing: &str, label: &str) -> Option<String> {
    let program = existing
        .strip_prefix(&format!(
            "{HEADER}  <dict>
  <key>Label</key>
  <string>{label}</string>
  <key>AssociatedBundleIdentifiers</key>
  <array></array>
  <key>ProgramArguments</key>
  <array><string>"
        ))?
        .strip_suffix(
            "</string></array>
  <key>RunAtLoad</key>
  <true/>
  </dict>
</plist>",
        )?;
    // The old file was written without escaping: with one of these in it, the text between the tags is not
    // (or not only) the path.
    if program.is_empty() || program.contains(['<', '>', '&']) {
        return None;
    }
    Some(launch_agent(label, program))
}

/// Writes the login item, creating `LaunchAgents` when the user has none yet.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    // A login item that is a link (the file is kept somewhere else) is written where the link points: replacing
    // the file at `path` would replace the link itself.
    let target = match std::fs::canonicalize(path) {
        Ok(target) => target,
        // The link's target is away (a volume that is not mounted): do not replace the link with a file.
        Err(error) if path.is_symlink() => return Err(error),
        Err(_) => path.to_path_buf(),
    };
    write_atomically(&target, text)
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = "/Applications/Flintkey.app/Contents/MacOS/flintkey-desktop";

    /// The login item as Flintkey wrote it through `tauri-plugin-autostart` (`auto-launch` 0.6.0), byte for byte.
    const WITHOUT_PROCESS_TYPE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
  <dict>
  <key>Label</key>
  <string>Flintkey</string>
  <key>AssociatedBundleIdentifiers</key>
  <array></array>
  <key>ProgramArguments</key>
  <array><string>/Applications/Flintkey.app/Contents/MacOS/flintkey-desktop</string></array>
  <key>RunAtLoad</key>
  <true/>
  </dict>
</plist>"#;

    #[test]
    fn the_login_item_is_kept_in_the_users_launch_agents() {
        // Arrange
        let home = Path::new("/Users/someone");

        // Act
        let path = path(home, "Flintkey");

        // Assert
        assert_eq!(path, Path::new("/Users/someone/Library/LaunchAgents/Flintkey.plist"));
    }

    #[test]
    fn the_launch_agent_starts_the_program_at_login_as_an_interactive_process() {
        // Act
        let plist = launch_agent("Flintkey", PROGRAM);

        // Assert
        assert!(plist.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist "));
        assert!(plist.contains("<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>Flintkey</string>\n"));
        assert!(plist.contains(&format!(
            "  <key>ProgramArguments</key>\n  <array>\n    <string>{PROGRAM}</string>\n  </array>\n"
        )));
        assert!(plist.contains("  <key>RunAtLoad</key>\n  <true/>\n"));
        assert!(plist.ends_with("  <key>ProcessType</key>\n  <string>Interactive</string>\n</dict>\n</plist>\n"));
    }

    #[test]
    fn characters_that_xml_reserves_are_escaped_in_the_program_path() {
        // Arrange
        let program = "/Users/someone/Apps & <Tools>/Flintkey.app/Contents/MacOS/flintkey-desktop";

        // Act
        let plist = launch_agent("Flintkey", program);

        // Assert
        assert!(plist.contains(
            "<string>/Users/someone/Apps &amp; &lt;Tools&gt;/Flintkey.app/Contents/MacOS/flintkey-desktop</string>"
        ));
    }

    #[test]
    fn the_login_item_flintkey_used_to_write_becomes_the_one_it_writes_now() {
        // Act
        let upgraded = upgraded(WITHOUT_PROCESS_TYPE, "Flintkey");

        // Assert
        assert_eq!(upgraded, Some(launch_agent("Flintkey", PROGRAM)));
    }

    #[test]
    fn the_program_path_of_the_old_login_item_is_kept() {
        // Arrange
        let program = "/Users/someone/My Apps/Flintkey.app/Contents/MacOS/flintkey-desktop";
        let existing = WITHOUT_PROCESS_TYPE.replace(PROGRAM, program);

        // Act
        let upgraded = upgraded(&existing, "Flintkey");

        // Assert
        assert_eq!(upgraded, Some(launch_agent("Flintkey", program)));
    }

    #[test]
    fn what_this_version_writes_needs_no_upgrade() {
        // Arrange
        let current = launch_agent("Flintkey", PROGRAM);

        // Act
        let upgraded = upgraded(&current, "Flintkey");

        // Assert
        assert_eq!(upgraded, None);
    }

    #[test]
    fn a_login_item_its_owner_changed_is_left_alone() {
        // Arrange
        let changed = [
            // A process type of the owner's choice.
            WITHOUT_PROCESS_TYPE.replace(
                "  <key>RunAtLoad</key>",
                "  <key>ProcessType</key>\n  <string>Background</string>\n  <key>RunAtLoad</key>",
            ),
            // An argument after the program.
            WITHOUT_PROCESS_TYPE.replace(
                "flintkey-desktop</string>",
                "flintkey-desktop</string><string>--verbose</string>",
            ),
            // Another key.
            WITHOUT_PROCESS_TYPE.replace(
                "  <key>RunAtLoad</key>",
                "  <key>KeepAlive</key>\n  <true/>\n  <key>RunAtLoad</key>",
            ),
            // A comment.
            WITHOUT_PROCESS_TYPE.replace("  <dict>", "  <dict>\n  <!-- mine -->"),
            // A line break at the end, as an editor adds on saving.
            format!("{WITHOUT_PROCESS_TYPE}\n"),
            // Another label.
            WITHOUT_PROCESS_TYPE.replace("<string>Flintkey</string>", "<string>Other</string>"),
            // No program.
            WITHOUT_PROCESS_TYPE.replace(PROGRAM, ""),
            // A path the old writer did not escape.
            WITHOUT_PROCESS_TYPE.replace(PROGRAM, "/Users/someone/Apps & Tools/flintkey-desktop"),
        ];

        // Act
        let upgraded: Vec<_> = changed.iter().map(|existing| upgraded(existing, "Flintkey")).collect();

        // Assert
        assert_eq!(upgraded, vec![None; changed.len()]);
    }

    #[test]
    fn a_file_that_is_not_the_login_item_is_left_alone() {
        // Arrange
        let files = ["", "bplist00", "<plist version=\"1.0\"><dict></dict></plist>"];

        // Act
        let upgraded = files.map(|existing| upgraded(existing, "Flintkey"));

        // Assert
        assert_eq!(upgraded, [None, None, None]);
    }

    #[cfg(unix)]
    #[test]
    fn a_login_item_that_is_a_link_is_written_where_the_link_points() {
        // Arrange
        let home = tempfile::tempdir().unwrap();
        let kept = home.path().join("kept.plist");
        std::fs::write(&kept, WITHOUT_PROCESS_TYPE).unwrap();
        let path = path(home.path(), "Flintkey");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&kept, &path).unwrap();

        // Act
        write(&path, "new").unwrap();

        // Assert
        assert!(path.is_symlink());
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "new");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_whose_target_is_away_is_not_replaced() {
        // Arrange
        let home = tempfile::tempdir().unwrap();
        let path = path(home.path(), "Flintkey");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(home.path().join("away").join("kept.plist"), &path).unwrap();

        // Act
        let written = write(&path, "new");

        // Assert
        assert!(written.is_err());
        assert!(path.is_symlink());
        assert!(!path.exists());
    }
}
