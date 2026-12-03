use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    emit_build_time();
    tauri_build::build()
}

/// Embeds the time of the build as `FLINTKEY_BUILT_AT` (seconds since 1970, UTC), which the About pane shows.
fn emit_build_time() {
    // The convention of reproducible builds: when it is set, it stands for the time of the build.
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let built_at = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs())
        });
    println!("cargo:rustc-env=FLINTKEY_BUILT_AT={built_at}");
    // Cargo runs this script again only when something it watches has changed, so a build that only changed the
    // sources would keep an old time. Watching a path that never exists runs it on every release build.
    // Development builds leave that out so that they are not recompiled every time; their time can be old.
    if std::env::var("PROFILE").is_ok_and(|profile| profile == "release") {
        println!("cargo:rerun-if-changed=rerun-on-every-release-build");
    }
}
