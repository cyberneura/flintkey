//! What the About pane of the settings window shows.

use serde::Serialize;

/// When this binary was built, in seconds since 1970 (UTC). Written by `build.rs`.
const BUILT_AT: &str = env!("FLINTKEY_BUILT_AT");

// Embedded rather than read from the bundle's resources, so the text always matches this binary, also when it runs
// outside a bundle (`tauri dev`).
const LICENSE: &str = include_str!("../../../../LICENSE");
const THIRD_PARTY_NOTICES: &str = include_str!("../../../../THIRD-PARTY-NOTICES.txt");

#[derive(Serialize)]
pub struct AboutInfo {
    version: &'static str,
    /// Seconds since 1970 (UTC). The page shows it in this machine's time zone.
    built_at: i64,
    /// The abbreviation of this machine's time zone at that moment (`JST`), where the OS has one to give.
    zone: Option<String>,
    repository: &'static str,
}

#[tauri::command]
pub fn about_info() -> AboutInfo {
    let built_at = BUILT_AT.parse().unwrap_or_default();
    AboutInfo {
        version: env!("CARGO_PKG_VERSION"),
        built_at,
        zone: zone_abbreviation(built_at),
        repository: env!("CARGO_PKG_REPOSITORY"),
    }
}

/// Flintkey's own license, then the licenses of the libraries it bundles.
#[tauri::command]
pub fn third_party_notices() -> String {
    format!(
        "Flintkey is licensed under the MIT License:\n\n{}\n\n{}",
        LICENSE.trim_end(),
        THIRD_PARTY_NOTICES
    )
}

/// Off the main thread: on macOS this waits for `/usr/bin/open` to finish.
#[tauri::command(async)]
pub fn open_repository() -> Result<(), String> {
    open::that_detached(env!("CARGO_PKG_REPOSITORY")).map_err(|error| error.to_string())
}

/// The abbreviation the system's time zone data has for the local time zone at `epoch` (`JST`, `PDT`; `+04` where
/// the zone has no letters).
///
/// Asked of the C library rather than of the WebView: `Intl` only knows the abbreviations its display language
/// uses, so an English-language system in Tokyo gets `GMT+9` from it.
#[cfg(unix)]
fn zone_abbreviation(epoch: i64) -> Option<String> {
    let time = epoch as libc::time_t;
    // SAFETY: `tm` is plain data for which all zeroes is a valid value, and `localtime_r` only writes to it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call.
    if unsafe { libc::localtime_r(&time, &mut tm) }.is_null() || tm.tm_zone.is_null() {
        return None;
    }
    // SAFETY: `localtime_r` set `tm_zone` to a NUL-terminated name in the C library's time zone data, which stays
    // allocated; it is copied before anything else can run.
    let name = unsafe { std::ffi::CStr::from_ptr(tm.tm_zone) }.to_str().ok()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Windows has no abbreviations for its time zones; the page asks the WebView instead.
#[cfg(not(unix))]
fn zone_abbreviation(_epoch: i64) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_build_script_embeds_the_build_time_as_a_number() {
        assert!(BUILT_AT.parse::<i64>().is_ok(), "{BUILT_AT}");
    }

    #[test]
    fn the_notices_start_with_flintkeys_own_license() {
        // Act
        let text = third_party_notices().replace("\r\n", "\n");

        // Assert
        assert!(
            text.starts_with("Flintkey is licensed under the MIT License:\n\nMIT License\n"),
            "{text:.80}"
        );
        assert!(text.contains("\n\nTHIRD-PARTY NOTICES\n"));
    }

    #[cfg(unix)]
    #[test]
    fn the_time_zone_has_a_short_name_without_spaces() {
        // Act
        let zone = zone_abbreviation(1_800_000_000);

        // Assert: which one depends on the machine, but a long name ("Japan Standard Time") would not be one.
        let zone = zone.expect("the C library names the local time zone");
        assert!(!zone.is_empty() && !zone.contains(char::is_whitespace), "{zone}");
    }
}
