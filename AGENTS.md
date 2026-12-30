# Flintkey

A keyboard launcher. The specification is `docs/design.md`; the overview is `README.md`.

## Layout

- `crates/flintkey-core`: Core that does not depend on a rendering engine. Reading, writing and validating settings,
  actions, parameters (`params.rs`: splitting the input, putting values into actions, warnings), secrets, search, and
  the built-in commands (`system.rs` for the OS, `builtin.rs` for Flintkey itself), the places typed text can be sent
  to (`send.rs`),
  conversion from Alfred (`alfred.rs`; the CLI turns the plist into JSON with `plutil`
  and passes that in).
  - `examples/flintkey.rs`: CLI (`list` / `plan` / `run` / `import-alfred`).
- `spikes/`: Experiments behind design decisions. Not part of the workspace (`exclude` in `Cargo.toml`).
  Each is an independent Cargo project, and product code does not reference them.
- `apps/desktop`: Desktop app (Tauri 2 + Svelte 5 + Tailwind 4). A thin layer that calls the core.
  - `src-tauri/src/main.rs`: Background process, tray, hotkeys, showing / hiding the window.
  - `src-tauri/src/cli.rs`: What the binary does when given arguments (`check`, `--help`, `--version`). Answered at
    the top of `main`, before the app is built.
  - `src-tauri/src/placement.rs`: Computes where to put the window (pure functions).
  - `src-tauri/src/session.rs`: State that does not depend on the window (loading, search, planning a run).
  - `src-tauri/src/showing.rs`: A number per showing of the window, and accepting run requests (pure state).
  - `src-tauri/src/hotkeys.rs`: Decides the set of shortcuts to register from the hotkeys in the settings (pure functions).
  - `src-tauri/src/shell_apps.rs`: Lists the Windows shell's Apps folder and draws its icons (Windows only). Which items
    are apps, and their aliases, are decided in the core's `apps.rs`.
  - `src-tauri/src/panel.rs`: Replaces the window with an NSPanel on macOS.
  - `src-tauri/src/watch.rs`: Watches the configuration folder; a change reloads the files and the hotkeys.
  - `src-tauri/src/help.rs`: Runs a command's `help_run` (time limit, process group) and cleans its output.
    Its `run` is also how quick translation runs a CLI or a script (`translating.rs`), and how a script with
    `output` runs; `src-tauri/src/output.rs` decides what becomes of what that printed (pure functions).
  - `src-tauri/src/settings_ui.rs`: Commands for the settings window. `forms.rs` converts its forms to and from
    the core types (pure functions).
  - `src-tauri/src/about.rs`: What the About pane shows: the version and the build time that `build.rs` embeds, and
    the license texts of its Third-Party Licenses page (`LICENSE` and `THIRD-PARTY-NOTICES.txt`, embedded).
  - `src-tauri/src/update.rs`: Check for Updates… in the tray menu and the macOS app menu (`tauri-plugin-updater`, from
    Rust only). How it behaves is "Updates" in `docs/design.md`.
  - `src-tauri/src/login.rs`: Start at login. On macOS it writes the LaunchAgent itself (the core's `login_item.rs`
    builds the plist, with `ProcessType` `Interactive`); elsewhere `tauri-plugin-autostart` keeps the item.
  - `src/`: The launcher window's page. Key handling is in `src/lib/keys.ts`; the hint after a keyword and Enter on
    a missing value in `src/lib/params.ts` (the same splitting rule as the core's `params.rs`).
  - `src/settings/` and `settings.html`: The settings window's page. The panes that edit `settings.yaml` (General
    and one per quick feature) share one form and one Save, `src/settings/state.svelte.ts`; a new quick feature gets
    its own pane on that state, placed after the other quick features and before About. Hotkey strings are read and
    written in `src/lib/hotkey.ts`; the build time on the About pane is written in `src/lib/built.ts`.
  - The modifier keys held with Enter for a quick feature (several keys, left or right): read and written by the
    core's `modifier.rs` and, with the same rules, by `src/lib/modifier.ts`, which also follows which side is down in
    the launcher. Change both together.
  - Quick chat (`quick_chat` in `settings.yaml`): `src-tauri/src/agent.rs` starts Claude Code / Codex through the
    login shell and relays their JSON lines to the chat window (`src/chat/` and `chat.html`), or starts `fm respond`
    once per message and relays its text; the conversation state is `src/lib/chat/chat.svelte.ts`. Reading each CLI's protocol is the shared chat engine
    `vendor/beckwell-ai-chat` (https://github.com/cyberneura/beckwell-ai-chat), a git submodule imported as
    `$ai-chat/<name>.ts`. After cloning run `git submodule update --init`; without it the page does not build.
    To change the engine, change it in its repository and push, then move the submodule here. The isolation of
    the agent (sandbox, permission mode, `inherit`) is described in "Quick chat" in `docs/design.md`; do not loosen it.
    The only exception is the user's own `quick_chat.sandbox: false` (Claude Code, settings window only); keep it
    read from `settings.yaml` in Rust, never from the page.
    What Claude Code and Codex are told before the first message (the Flintkey guide, with `skills/flintkey/SKILL.md`
    built in) is `src-tauri/src/chat_guide.rs`.
- `skills/flintkey/SKILL.md`: The skill for AI coding agents that edit the configuration files. Distributed with
  `npx skills add cyberneura/flintkey`.

## Commands

```shell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
pnpm -C apps/desktop test
pnpm -C apps/desktop check
```

The `cargo` commands pass even if the page has not been built (development builds do not embed the page).

CI also runs clippy on Windows, where an item used only by `#[cfg(unix)]` code is reported as unused. The core can be
checked for Windows locally (`cargo clippy -p flintkey-core --all-targets --target x86_64-pc-windows-msvc -- -D
warnings`); the desktop crate cannot (Tauri's build script fails when cross-compiling), so look over its `cfg` code
for items left unused on the other OS.

`.j-menu.yaml` has entries for Tauri dev / Local deploy / installing the CLI / migrating from Alfred (a list that writes nothing) / clippy.
Local deploy (`apps/desktop/scripts/local-deploy.sh`) builds the `.app` and, after verifying the Developer ID signature,
Apple notarization and stapling, puts it in `/Applications`. Notarization uses `cyberneura-notary` in the Keychain
(override with `NOTARY_PROFILE`); on failure the existing app is not replaced. `DEST_DIR` changes the destination.
Signing is fixed to Cyberneura's Developer ID, and `notarize-app.sh` checks it before notarizing.

Releases are made by `.github/workflows/release.yml` when `main` carries a version that has not been released (raise it in
both `Cargo.toml` and `apps/desktop/package.json`; `scripts/read-version.sh` refuses a mismatch). After changing
dependencies, regenerate `THIRD-PARTY-NOTICES.txt` with `scripts/generate-third-party-notices.sh`. A crate whose build
script compiles third-party C or assembly into the app goes into its `NATIVE_CRATES` (cargo-about lists only Cargo
packages).

## Updates

Check for Updates… (`update.rs`, described under "Updates" in `docs/design.md`) installs the files that each release
signs with the updater key:

- Only release builds make them: `apps/desktop/src-tauri/tauri.release.conf.json` (passed with `--config` in CI) turns
  on `bundle.createUpdaterArtifacts`. It stays out of `tauri.conf.json` because the bundler then requires
  `TAURI_SIGNING_PRIVATE_KEY`, and local builds would fail. On macOS the update is `Flintkey.app.tar.gz`, made only
  when `app` is in `--bundles`; on Windows it is the NSIS `setup.exe` itself.
- The repository secrets `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` hold the key (kept in
  1Password). The build stops when either is missing. Losing the key, or replacing it and `plugins.updater.pubkey`
  after a release, means the installed apps can no longer be updated: they verify with the public key built into them.
- tauri-action's own `latest.json` is off (`includeUpdaterJson: false`). The publish job downloads the draft's update
  files and `.sig`s, and `scripts/make-latest-json.sh` verifies every signature against `plugins.updater.pubkey` (key
  id, Ed25519 over the file, the trusted comment and its `version:`) before writing `latest.json` to the draft. A
  private key that does not match the public key is only a warning in the build, so this is the check that stops such
  a release. `latest.json` lists one universal macOS file (for both `darwin-aarch64` and `darwin-x86_64`) and the x64
  Windows installer.
- Check for Updates… reads `releases/latest`; `scripts/release-decide.sh` refuses to publish a version older than the
  latest release, so the latest one never moves back.

To try it locally, make a throwaway key (`pnpm -C apps/desktop tauri signer generate --ci -p <pw> -w <file>`), build
the new version with `TAURI_SIGNING_PRIVATE_KEY=<file>` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD=<pw>`, `--bundles app`,
`--config src-tauri/tauri.release.conf.json` and a `--config` that sets that key's `pubkey`; build the old one with a
lower version, an `http://127.0.0.1:<port>/latest.json` endpoint and `dangerousInsecureTransportProtocol: true`, and
serve a hand-written `latest.json` and the `.app.tar.gz`. Use separate configuration folders and quit the everyday
Flintkey first (see "Checking on a real machine").

## Rules

- Keep the core testable without a window. Make OS-specific behavior a "pure function that takes the machine's
  information as arguments", like `launch::plan`, and test the behavior for every OS locally.
- Write to settings files through `Store`. Do not break the property that only keys whose meaning changed are
  rewritten ("Saving" in `docs/design.md`).
- Never put resolved secret values into logs, on disk, or in `Debug` output.
- Everything in the repository is written in English: code comments, documentation, messages shown to users
  (error text etc.), commit messages and PR descriptions. Japanese is fine as test input data.
- Use dependency crate versions that were published at least 7 days ago. This includes indirect dependencies that
  end up in `Cargo.lock` (adding a crate resolves to the latest versions at that moment). On the npm side,
  `minimumReleaseAge` in `apps/desktop/pnpm-workspace.yaml` enforces this.
- Dark theme only. Do not use Tailwind's `dark:`; write the dark colors directly.
- Never show a white background, even for a moment. When adding a window, create it hidden and give it a
  transparent or dark background (so it does not turn white if it appears before the page is drawn).
- Do not put personal names, company names or other data from a real setup into tests and documents; use neutral
  examples (the project is open source).
- `skills/flintkey/SKILL.md` repeats facts of the implementation, and agents act on what it says (it is also built
  into the app as part of quick chat's guide). When adding or
  changing a feature, update the skill in the same pull request: the keys and validation of command files,
  `settings.yaml` and `icons.yaml`; how values typed after a keyword are put into the action (`params.rs`); which
  files are read and watched; the format of new files (`document.rs`); the hotkey rules; the output, exit status and
  limits of `check`. A new feature a user could ask an agent to set up belongs in the skill too. Nothing fails when
  the text goes stale.
- Arguments to the app's binary are handled in `cli.rs`, at the top of `main`. Past that point a second process only
  makes the running app show its launcher (single instance), so a command-line request must never reach
  `tauri::Builder`, and must not create the window, the tray, hotkeys, the folder watch or any file.
- Window coordinates mean different things on each OS. Keep position calculations inside `placement::place`, and
  do not compare values returned by the window API directly.

## Checking on a real machine

- Launching a terminal (`type: terminal`) uses AppleScript, so after changing it, run it for real in the three states
  of Terminal.app (not running / running with no windows / with a window). The unit tests only look at the assembled
  command line.
- GUI apps cannot draw inside the Claude Code sandbox. Do checks that need the screen outside the sandbox.
- When trying the app locally, use separate folders via `FLINTKEY_CONFIG_DIR` / `FLINTKEY_STATE_DIR`, and set
  `hotkey` in `settings.yaml` to a combination you do not normally use (so the everyday hotkey is not taken).
  Launching the app again while it is running shows the window, so you can open the window without pressing the hotkey.
  Single-instance detection does not depend on the settings folder, so if your everyday Flintkey is running, quit it
  first (otherwise only the everyday instance's window appears and the test settings are not used).
- Only part of the Windows behavior has been checked on a real machine. After checking more of it, update "Status" in
  `docs/design.md`.
