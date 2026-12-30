# Flintkey design

A keyboard launcher for the same purpose as Alfred / Raycast. What sets it apart is **ease of configuration**:
the configuration is kept as files, can be shared across machines with Git, and the same content can also be edited from a UI.

## Status

| Part | Status |
|---|---|
| Core (`crates/flintkey-core`): reading and writing configuration, validation, actions, secrets, search | Implemented |
| Desktop app (`apps/desktop`): background process, tray, hotkey, launcher window | Implemented |
| Per-command hotkeys | Implemented |
| Command parameters and help (`github flintkey`) | Implemented |
| App search with icons (macOS, Windows) | Implemented |
| Built-in system commands (macOS; on Windows, Settings and its pages) | Implemented |
| Built-in commands for Flintkey itself (settings, adding a command, the configuration folder) | Implemented (not checked on a real machine) |
| Calculator in the launcher (`1+2*3`, `sqrt(2)`), with unit conversion (`10 in to cm`) | Implemented |
| Quick translation (`quick_translate`, modifier keys + Enter; the Anthropic API, Claude Code, Codex, fm or a script) | Implemented (not checked on a real machine; each translator was run for real from the tests) |
| Quick chat (`quick_chat`, modifier keys + Enter opens a chat with Claude Code, Codex or fm) | Implemented (not checked on a real machine; `fm respond` itself was run for real) |
| Several modifier keys, and the left or right key of a pair, for the quick features | Implemented (not checked on a real machine: the page was driven with synthetic key events in Chromium, not WebKit) |
| Send to (`send_to`: a web search, AI chats, Spotlight or a script, offered when nothing matches; optional modifier keys) | Implemented (not checked on a real machine: in particular, the Spotlight call was never made) |
| Migration from Alfred (`import-alfred` in the CLI) | Implemented |
| Checking the configuration from the command line (`flintkey-desktop check`) | Implemented |
| Skill for AI coding agents that edit the configuration (`skills/flintkey`) | Implemented |
| Widgets (above the launcher window) | Not implemented |
| Settings window (general settings, launcher hotkey, quick translation, quick chat, commands, About) | Implemented (not checked on a real machine: the quick feature panes, About, and the folder picker) |
| Plugin system, development-starter plugin | Not implemented |
| Release builds (signed and notarized macOS dmg, Homebrew cask; unsigned Windows NSIS installer) | Implemented |
| Check for Updates… (`tauri-plugin-updater`, signed update files and `latest.json` on each release) | Implemented (not checked on a real machine: the first update it can install is the release after the one that brought it) |

Not yet confirmed on real hardware:

- Windows behavior other than the launcher window, app search, and opening apps and the pages of Settings, which have
  been used on a real Windows 11 machine. Running scripts with PowerShell, Windows Terminal and the released installer
  are not checked: CI only shows that it builds and that the tests pass on Windows, and the assembled command lines
  are fixed by tests. This includes `flintkey-desktop.exe check`: the release build has no console, so its output may
  only arrive when it is captured or redirected.
- Resolving real 1Password secrets. The input and output format of `op inject` has been confirmed,
  and resolution itself is tested with a stand-in `op`.
- The Japanese IME has been checked on macOS (the display during composition, and that the Enter that commits does not run a command). Windows is not checked.
- The following points of the desktop app (macOS):
  - Key input in a window shown on an external display (the placement coordinates have been checked with a 5-display setup).
  - Appearing on top of a full-screen app.
  - Behavior in a signed (Hardened Runtime) `.app`. In particular, the Apple Events used by `type: terminal`.
  - The tray menu, Esc, and clicks outside the window.
  - Which app responds when both Alfred and Flintkey have the same hotkey.

## Layout

```
flintkey/
├── crates/flintkey-core/   Core that does not depend on a rendering engine. Everything can be tested without a window
├── apps/desktop/           Desktop app (Tauri 2 + Svelte 5 + Tailwind 4). A thin layer that calls the core
│   ├── src/                The pages of the launcher, settings and chat windows
│   ├── vendor/beckwell-ai-chat/  The chat engine (git submodule)
│   └── src-tauri/          Background process, tray, hotkey, window placement
├── docs/design.md
├── skills/flintkey/        Skill for AI coding agents that edit the configuration files
└── spikes/                 Experiments that design decisions were based on. Not part of the product
```

## UI engine: Tauri 2

Tauri 2 was chosen after comparing it with GPUI (gpui-kit). `spikes/` has a minimal launcher and measurement scripts for both.

Measurements on a MacBook (Apple M2, 60Hz) (median):

| Item | GPUI (gpui-kit 0.10.0) | Tauri 2.12.6 |
|---|---|---|
| Re-show a hidden window → drawn | 67–91 ms | 41–42 ms |
| Close and recreate the window → drawn | 34–67 ms | Not measured |
| Key input → result drawn (1000 candidates) | 16–33 ms | 15–16 ms |
| Idle memory (total RSS of all processes) | 84–98 MB | 166–168 MB |

The GPUI times are ranges because the completion of drawing cannot be observed directly. The lower bound was measured at "the start of the frame that draws the change",
and the upper bound at "the start of the next frame" (by then drawing and display are done). Tauri is measured at the point where the main thread's
drawing work is done (only for re-showing, at the point where that notification reaches the Rust side).
Neither is the point where the pixels appear on screen.

Reasons for the choice:

1. Within what was measured, GPUI did not come out faster. Re-showing is faster with Tauri,
   and the key input response is within one 60Hz frame with Tauri, 1–2 frames with GPUI.
2. GPUI has no per-window hide / show, and on Windows the per-app hide / activate is an empty implementation.
   Supporting Windows would need our own Win32 code.
3. Using a component set with GPUI means depending on `gpui-kit`, which is a re-publication of a Zed snapshot
   by a single individual, and its minor version goes up every week.
4. Tauri has standard APIs for global hotkeys, the tray, the cursor position and getting the displays.
5. The settings UI (form and YAML edited side by side) is easier to build with web components.

Weaknesses that come from choosing Tauri:

- About 70 MB more memory (the WebView helper processes stay resident).
- There are reports of a white flash and hangs on `show()` on Windows. Needs checking on a real Windows machine.
- Two languages: Rust and TypeScript.

## Background process and launcher window

### Background process

- Stays resident with an icon in the menu bar on macOS and in the task tray on Windows. On macOS it does not appear in the Dock or the app switcher.
- Tray menu: About Flintkey / Third-Party Licenses / Check for Updates… / Show Flintkey / Settings… / Open Config Folder /
  Quit Flintkey.
  On Windows, left-clicking the icon shows the window and right-clicking shows the menu.
- On macOS, Command+Q asks before quitting (`src-tauri/src/quit.rs`). In the settings or the chat window the question
  is a sheet on that window, and Quit or a second Command+Q quits. In the launcher (a panel that hides when it loses
  the focus) it is a free-standing alert that only its Quit / Cancel buttons answer: without a parent window the
  dialog plugin draws it through the system (`CFUserNotificationDisplayAlert`), so this app does not see the keys
  pressed while it is up. A held-down Command+Q does not answer the question. Choosing Quit Flintkey from the app
  menu or the tray menu with the mouse quits without asking; the app menu's Quit item has no shortcut, so a
  Command+Q the key monitor misses does nothing. While a sheet is waiting, Command+Q in another window brings that
  window forward instead. A `hotkey` set to `cmd+q` is registered with the system and takes the key before this
  check, so it runs the hotkey as configured. The Dock's Quit, logging out and shutting down are not affected.
- Pressing the `hotkey` in `settings.yaml` shows the window. Pressing it while the window is shown hides it.
- Pressing a command file's `hotkey` runs that command without showing the window.
  If it fails, the window reports it (handled the same way as in "Error display").
- Starting a second instance shows the window of the resident one (no multiple instances).
- If the hotkey cannot be registered (wrong format, used by another app), the window is shown at startup with the reason.
  The window can still be shown from the tray menu in the meantime.

### Window

- Frameless. No title bar (no macOS traffic-light buttons). The window itself is transparent; only the rounded panel is visible.
- The display to show it on can be chosen in the settings.
  - `cursor`: the display that has the mouse cursor when the hotkey is pressed (default)
  - `primary`: the main display
- The display is determined each time the window is shown. Horizontally, it is centered in the work area. Vertically, 22% of the
  free space (work area height − window height) is placed above it.
- The window is hidden, not closed. It hides on Esc, on a click outside the window, and when it loses focus.
  When hidden, key input goes back to the previous app.

On macOS, the window is made a "panel that receives key input without bringing the app to the front" (NSPanel, nonactivating)
(`apps/desktop/src-tauri/src/panel.rs`). macOS does not allow an app to bring itself to the front in response to a hotkey, so
a normal window cannot receive key input even when shown. Tauri cannot create an NSPanel, so the class of the created NSWindow
is swapped at runtime. On an OS where NSPanel and NSWindow differ in size, the class is not swapped and the window works as a normal window
(in that case the app is brought to the front when showing, and the whole app is hidden when hiding).

Keeping key input on the panel (macOS):

- When the panel is shown, the web view is made its first responder, and the page keeps the text input focused even while
  hidden, so keys typed right after the hotkey land in the input.
- macOS 27 can put a Siri input window (`NSCampoLightweightUIHostWindow`, shown as a Siri mark at the text field) inside the
  app. While it is up, every key goes to it, even though the panel still reports itself as the key window. Showing the panel
  hides it, and while the panel is up it is checked for every 250 ms and hidden again.
- After showing, the panel checks that it is the key window with the web view as first responder and no Siri input window up,
  and takes the keyboard again if not (a few times, a beat apart).

Creating an empty file `debug-focus` in the state folder (read at startup, so restart Flintkey after creating or deleting
it) turns on a log of where keyboard input goes (`focus.log` in the same
folder): window and first-responder state, the frontmost app, Secure Input, the app's windows, and that a key arrived.
Key values are never written.

The position calculation (`apps/desktop/src-tauri/src/placement.rs`) has different coordinate systems on each OS:

| OS | Coordinates consistent across the whole screen | Values returned by the window API |
|---|---|---|
| macOS | Points (logical coordinates) | Monitor position and size are "points × that monitor's scale factor"; the cursor is "points × the main monitor's scale factor" |
| Windows | Physical coordinates | As is |

On macOS, the values are converted back to points for the calculation, and the window is placed in logical coordinates. When monitors with different scale factors are side by side,
using the returned values as they are gets wrong which monitor the cursor is on.

### Colors

Dark theme only. The OS appearance setting is not followed (`theme: "Dark"` in `tauri.conf.json`, `color-scheme: dark` on the page).

A white background is never shown, not even for a moment.

- The window and page backgrounds are transparent; only the dark panel has a color. Before the page is drawn, nothing is visible.
- Transparency is specified directly in `index.html`. It does not wait for the stylesheet to load.
- The window is created hidden. The page usually finishes loading during that time. Even if the window is shown before it finishes,
  it is transparent, so nothing is visible.

### Controls

| Key | Action |
|---|---|
| Typing | Filter |
| ↓ / Tab / Ctrl+N | Next candidate (after the last comes the first) |
| ↑ / Shift+Tab / Ctrl+P | Previous candidate |
| Enter | Run and hide the window. If the command needs a value that is not typed yet, fill in its keyword instead (see [Parameters](#parameters)). On the calculator's row, copy the result (see [Calculator](#calculator)). While a quick translation is shown, copy it. When a script's output has just appeared, copy it (see [Script output](#script-output)) |
| The `quick_translate` modifier keys + Enter | Translate the input (see [Quick translation](#quick-translation)) |
| The `quick_chat` modifier keys + Enter | Start a chat with the input as the first message (see [Quick chat](#quick-chat)) |
| The modifier keys of a `send_to` destination + Enter | Send the input there (see [Send to](#send-to)) |
| ⌘K (Ctrl+K elsewhere) | Open the menu of the selected row, or close it |
| Esc | Hide the window |

- Keys during IME composition (including the Enter that commits) are not treated as launcher controls.
- A candidate row can also be run by clicking it.
- ⌘K (Ctrl+K elsewhere) opens the menu of the selected row under it, and closes it again; right-clicking a row opens
  the same menu at the pointer. On macOS, Ctrl+K stays the text field's own (delete to the end). What it offers:

  | Row | Items |
  |---|---|
  | A command file | Run, Copy URL (a `url` command), Edit Command… (the settings window at that command; unsaved edits there are asked about first) |
  | An installed app | Open, Show in Finder (Show in Explorer on Windows), Copy Path, Add Command for This App… |
  | A built-in command, the calculator's answer, a `send_to` destination | What Enter does |
  | Any of these but a destination, while something is typed | Also every `send_to` destination, below a line: the text can be sent although something matches (see [Send to](#send-to)) |

  - Copy URL copies the URL that Run would open, with the values typed after the keyword. While a required value is
    missing there is no such URL, so the item is left out.
  - Add Command for This App… opens the settings window on a new command of `type: app` with the app filled in, ready
    for a keyword or a hotkey. `app` is the app's name, so the file works on other machines, or its path when the name
    means another app here.
  - Windows gives only an id for many apps (those from the Store, and programs under Program Files), not where they are.
    Show in Explorer and Copy Path are left out for those.
  - A command file whose name the settings window refuses (one with `:`) has no Edit Command….
- In the menu, the arrow keys (and Tab, Ctrl+N / Ctrl+P) move, Enter chooses the highlighted item (the first when none
  is), Esc closes only the menu, and a click outside it only closes it. The items act on the row the menu was opened on,
  even if the list changes meanwhile. Enter with modifier keys closes the menu and does a quick feature's work if they
  are its keys, and nothing otherwise. Any other key (except a modifier key on its own) closes the menu and does what it
  does in the launcher. An Enter or Esc that closed the menu does nothing more while it is held down (its repeats do not
  reach the launcher).
- Like Enter, ⌘K waits for the search results for the typed text. An Enter or arrow key pressed before the menu is there
  does nothing: the row it would act on is not known yet. Esc or typing calls the menu off.
- When nothing matches what is typed, the list offers where the text can be sent (see [Send to](#send-to)).
- Enter runs only after the search results for the typed text are reflected in the list.
- When the input is a command's keyword (alone or followed by values), the parameters still to type are shown
  faintly after the text (`github <repo>`), and the command's help is shown below the input.
- Only one item is run per showing. A second or later request from repeated Enter presses or successive clicks is discarded.
- Each run request carries the showing's number. A request from an earlier showing that arrives after the window is closed and reopened is discarded.

### When things are reloaded

The configuration folder is watched (`apps/desktop/src-tauri/src/watch.rs`, with the `notify` crate). When
`settings.yaml`, `icons.yaml`, a file in `commands/` or a file in `icons/` changes, whether from an editor,
`git pull` or the settings window, the app loads the files again, registers the hotkeys again, and refreshes the
open windows. Nothing has to be reopened.

- Changes are applied once the folder has been quiet for 300 ms, so a save that touches a file several times, or a
  pull that changes hundreds of files, is loaded once.
- Hidden files (the app's own temporary files, editor swap files), files in subfolders of `commands/` and other
  files are ignored, as they are when loading. Files in `icons/` count at any depth.
- A configuration folder reached through a symlink (for example kept in a Git checkout) is watched at its real path.
  A `settings.yaml` or command file that is itself a symlink to a file outside the folder is not watched.
- The folder and its `commands` folder are created at startup if they are missing, so they can be watched.
- If watching cannot start, a notice says so and the files are still loaded each time the launcher is shown.

The files are also loaded again each time the launcher is shown: `settings.yaml` just before (it decides where the
window goes), and `commands/*.yaml`, usage counts and the app folders just after, on a background thread.

Typing must never wait for loading. The main thread delivers key presses to the window, so nothing slow runs on it
while the launcher is open:

- The input takes focus as soon as the window appears, before the list is fetched.
- Files and app folders are read on another thread without holding the session, so searches answer from the
  previous list meanwhile. When the new list is in, the hotkeys are registered on the main thread (registration
  must happen there; it is quick) and the page searches again for what has been typed.
- Searching and app icons are answered off the main thread.

When hotkeys overlap, the launcher's takes priority, and between commands the one that comes first by id is used.
Different spellings of the same key combination count as an overlap (`Ctrl+Alt+C` and `ctrl+alt+KeyC`).
Unreadable, overlapping and unregistrable hotkeys are shown as errors.
However, on macOS, registering a hotkey that another app uses can succeed (confirmed with Alfred).
Hotkeys that could not be registered are tried again the next time hotkeys are registered.

### Error display

Errors are shown in a red band at the bottom of the window.

- Broken command files (`commands/x.yaml: line 3, column 1: ...`). Valid files are not hidden.
- Problems in `settings.yaml`. While it cannot be read, the last settings that could be read stay in use.
- The reason a hotkey is unreadable, overlapping or unregistrable.
- Run failures. If a plan cannot be made (for example, a type that is not available on that OS), it is shown with the window kept open.
  If launching fails (the process cannot be started, 1Password does not return the secret), the hidden window is shown again to report it.
  In this case key input is not taken (the user may be typing in another app). The notification window
  hides when its transparent area is clicked, or when the panel is clicked and then Esc is pressed. If the hotkey is usable, the hotkey also hides it.
  The window that reports hotkey problems at startup is handled the same way.
  Only the macOS panel can show a window without taking key input, so on Windows the notification window is not shown;
  the error is shown the next time the user shows the window.

Launching is done on a separate thread. While waiting for 1Password authentication, the window stays hidden and does not block anything.

## Updates

Check for Updates… is in the tray menu after Third-Party Licenses, and on macOS in the app menu after About and
Third-Party Licenses. It is the only check: Flintkey never checks by itself. `src-tauri/src/update.rs` does it all in
Rust, so the pages have no updater permission and there is no npm dependency.

1. Both menu items change to `Checking for Updates…` and are disabled (an `AtomicBool` also stops clicks queued before
   that). The plugin reads `plugins.updater.endpoints` in `tauri.conf.json`
   (`https://github.com/cyberneura/flintkey/releases/latest/download/latest.json`).
2. No newer version: "Flintkey <version> is the newest version." A newer one: "Flintkey <new> is available. You have
   <current>." with Install and Restart / Later. Nothing is downloaded without that answer.
3. While downloading, the menu items show `Downloading Update… NN%`, then `Installing Update…`. The file is verified
   against `plugins.updater.pubkey`; with `requireSignedVersion` the version in the signature's trusted comment must
   match too. On macOS the app is replaced and Flintkey starts again (`AppHandle::restart()`: Flintkey opens nothing a
   new process would have to be told about); the single-instance lock is released and a chat's agent stopped on the
   way out. On Windows the plugin runs the NSIS installer, which starts Flintkey again, and ends the process at once;
   a chat's agent is stopped and the tray icon removed just before. If the installer then fails to start, Flintkey
   says so and quits (its tray icon is already gone).
4. A failure shows "Could not update Flintkey" and the menu items come back.

The dialogs are sheets on the settings window. When it is hidden, it is shown first, on About: without a parent the
dialog would be a system alert (`CFUserNotification`) at a place unrelated to any Flintkey window. The window is looked
at again for each dialog, because a sheet on a window closed in between could not be answered. The check gives up
after 30 seconds and the download after 15 minutes (the plugin has no timeout of its own, and a stalled connection
would leave the menu items disabled).

## Command line

The app's binary answers a few arguments instead of starting the app (`apps/desktop/src-tauri/src/cli.rs`):

| Arguments | What happens |
|---|---|
| none | The app starts. If it is already running, the running one shows its launcher |
| `check` | The problems in the configuration files are printed, one per line |
| `--help`, `-h`, `help` | The usage is printed |
| `--version`, `-V` | The version is printed |
| one of the above with anything else (`check x`, `--json check`, `--help x`) | An error on standard error, exit status 2 |
| another word first (`chek`) | An error on standard error, exit status 2 |
| only flags and values it does not know (`--x`, `-x value`) | The app starts, as with no arguments |

Anything that looks like a request is refused rather than passed on, because starting the app instead would show the
launcher over whatever the user is typing, and would never return to a caller waiting for output. Arguments that
start with an unknown flag and contain none of the words above still start the app: the OS or a tool that launches
the app may pass its own, and refusing them would keep the app from starting.

The arguments are handled at the top of `main`, before the app is built. Past that point a second process is
caught by the single-instance check and only makes the running app show its launcher. A command-line request
therefore creates no window, tray icon, hotkey or folder watch, and does not contact the running app.

### check

```
$ /Applications/Flintkey.app/Contents/MacOS/flintkey-desktop check
/Users/me/.config/flintkey: 41 command files
commands/deploy-blog.yaml: hotkey `ctrl+alt+cmd+d` is already used by `build-blog`
settings.yaml: line 3, column 12: unknown display `left` (expected one of: cursor, primary)
2 problems
```

- The first line names the folder that was read (so `FLINTKEY_CONFIG_DIR` is visible) and the number of files in
  `commands/` that were read as commands, valid or not. A folder that does not exist is reported as
  `the folder does not exist`; it is still an empty configuration without problems, as it is for the app. If the
  path is something other than a folder, that is the one problem reported.
- Then the problems, worded as in the launcher's error band and in the same order: hotkeys first, then
  `settings.yaml`, the command files, and icons. Then warnings, each line starting with `warning: ` (a parameter
  placed in `run` where its value cannot be quoted; see [Parameters](#parameters)). The last line is the count, or
  `no problems`, followed by `, N warnings` when there are any. Warnings do not change the exit status.
- Exit status: `0` no problems, `1` problems, `2` the check could not be done (wrong arguments, no home directory)
  or its result could not be written to standard output. A reader that closes the pipe early is not a failure.
- It reads the files through the same code as the app (`Session`, `hotkeys::wanted`) for this machine's OS, so it
  reports what the app would report when started here. As in the app, the hotkeys of commands that are disabled or
  for another OS are not looked at.
- It writes nothing (not even a missing configuration folder, which the app creates when it starts), runs no
  command, does not resolve secrets, and does not read the Applications folders. Besides the configuration it
  reads the usage counts, which the shared loading code reads; they do not affect the result.
- It cannot tell whether the OS accepts a hotkey: that only shows when the app registers it. Another application
  may hold it, or the OS may have no such key (macOS has none beyond F20, so `f21` to `f24` pass the check and then
  fail to register). It does not warn about shortcuts macOS uses itself either; the settings window does.
- An icon value is checked for being allowed, not for its image existing or loading.

The CLI of the core (`examples/flintkey.rs`) has no `check`: hotkeys are validated by the desktop app, so a check
there would pass files that the app then reports.

## Agent skill

`skills/flintkey/SKILL.md` teaches an AI coding agent to read and write the configuration files directly: where they
are, the keys and rules of each file, the format the app writes for new files, how to verify with `check`, and what
to be careful about (a saved change is live at once; hotkeys are global; scripts run later with the user's rights;
secrets stay references). It is installed with `npx skills add cyberneura/flintkey --skill flintkey`.

The skill repeats facts from this document and the code. It is not checked by any test, so a change to one of those
facts must change the skill too.

## Widgets (planned)

Allow parts that show information to be placed above the input field of the launcher window.

- Kinds: clock, CPU usage, CPU temperature, memory usage, file contents, script output.
- Which ones to place, and in what order, is set in a configuration file.

Undecided:

- Where the settings live. Some things should differ per machine (such as whether a temperature sensor exists), so
  whether to put them in `settings.yaml`, which is shared with Git, or in a separate file.
- How often to update, and whether to stop updating while the window is hidden.
- How to get the CPU temperature. macOS (Apple Silicon) has no public API for it.

## Configuration folder

```
~/.config/flintkey/            The same on every OS (on Windows, %USERPROFILE%\.config\flintkey)
├── settings.yaml
├── icons.yaml                 Named icons and tag icons (optional)
├── icons/                     Images that icon values refer to by relative path (optional)
└── commands/
    ├── open-github.yaml       One command per file. The file name (without the extension) is the id
    └── deploy-blog.yaml
```

- Only `*.yaml` directly under `commands/` is read. Files starting with `.`, `.yml` files and subfolders are ignored.
- The folder can be replaced with the environment variable `FLINTKEY_CONFIG_DIR`.

Rules that make Git conflicts less likely:

| Rule | Reason |
|---|---|
| One command per file | Two machines adding different commands do not touch the same file |
| No ordering in the configuration | An ordered list is the first thing to conflict. Ranking is computed at search time |
| State such as usage counts lives outside the configuration folder | Avoids a diff on every launch |
| On save, only keys whose meaning changed are rewritten | Keeps hand-written comments, blank lines and quotes, and keeps the diff minimal |
| New keys are inserted at a position given by a fixed order | When two machines add different keys, the changed lines are less likely to overlap |
| New files use a fixed format (fixed key order, indent 2, LF, trailing newline) | The text is the same no matter who creates it |

State is kept in `~/.local/state/flintkey/` (on Windows, `%LOCALAPPDATA%\flintkey\`).
It can be replaced with the environment variable `FLINTKEY_STATE_DIR`.

## Command files

```yaml
title: Deploy blog
keyword: deploy
hotkey: ctrl+alt+cmd+d
type: script
run: fab deploy
cwd: ~/workspace/blog
env:
  GITHUB_TOKEN: op://Private/GitHub/token
pin: true
tags: [blog]
when:
  os: [macos, linux]
```

Common keys:

| Key | Required | Description |
|---|---|---|
| `title` | Required | The name shown in the list |
| `enabled` | | `false` (or `0`) turns the command off without deleting its file: it is not listed in the launcher, its hotkey is not registered, and it does not count when checking for overlapping hotkeys. Default `true` |
| `type` | Required | `url` / `app` / `script` / `terminal` |
| `icon` | | The icon shown in the launcher: a path, a URL or a named icon. See [Icons](#icons) |
| `keyword` | | A short word that is chosen first when typed as an exact match. For aliases, use a list (`[today, 今日]`) |
| `params` | | Values typed after the keyword. See [Parameters](#parameters) |
| `help` | | Text shown below the launcher's input while the keyword is typed |
| `help_run` | | A shell command whose output is shown as help. See [Help](#help) |
| `hotkey` | | A global shortcut that runs this command without showing the window (format below) |
| `pin` | | If `true`, the command is listed first when the search field is empty |
| `tags` | | Categories. A string for one, a list for several. Used for filtering and grouping in the settings UI. Not searched |
| `when.os` | | The OSes it is shown on. `macos` / `windows` / `linux`. A string for one, a list for several. All OSes if omitted |

Keys per `type`:

| type | Keys | Description |
|---|---|---|
| `url` | `url` (required) | A URL with a scheme. Besides `https://`, custom schemes such as `claude://` are allowed |
| `app` | `app` (required), `args` | An app name or path. `args` is a list of strings |
| `script` | `run` (required), `cwd`, `env`, `output` | A command run in a shell. `env` values can be `op://` references. `output`: what to do with what it prints. See [Script output](#script-output) |
| `terminal` | `run` (required), `cwd` | A command run in a newly opened terminal app |

`hotkey` format: modifier keys and a key joined with `+`. Case-insensitive.

- Modifier keys: `ctrl` (`control`), `alt` (`option`), `shift`, `cmd` (`command`, `super`; the Windows key on Windows)
- Keys: letters, digits, `space`, `enter`, `tab`, `escape`, `f1`–`f24`, arrows (`up` etc.), symbols (`quote`, `comma`, `slash` etc.)

The `hotkey` in `settings.yaml` uses the same format. The format is validated by the desktop app (the core only keeps it as a string).
Command hotkeys need a modifier key (only F keys can be used alone). Some OSes allow registering `a` without a modifier,
and if that registration succeeds, the command would run every time `a` is typed in another app.

`/` in `tags` has no special meaning. Commands migrated from Alfred get the workflow name (such as `Work/URLs`) as a single tag, unchanged.

Validation:

- Empty values and duplicates in `keyword` and `tags` are errors.
- Unknown keys, values of the wrong type, and keys that do not fit the `type` (such as `cwd` with `type: url`) are errors.
  A key without a value (`cwd:`) is treated the same as a missing key. `env` values may be empty.
- Rule violations (a missing required key, a key that does not fit the `type`, an empty value in `title` `keyword` `url` `app` `run` `cwd`,
  a URL without a scheme, an unknown OS name, an invalid environment variable name) are all returned. Those with a known position get a line and column (some, such as a missing required key, have no position).
- If the file cannot be read as YAML, has an unknown key, or has a value of the wrong type, only the first problem is
  returned, with its line and column.
- One broken file does not stop the other commands from loading.
- Files are read as YAML 1.2. `title: no` and `keyword: on` become strings. Values that look like numbers are kept
  exactly as written (`keyword: 1.0` stays `1.0`, `keyword: +1` stays `+1`).
  For keys that expect a boolean (`enabled`, `pin`), `yes` / `no` / `on` / `off` / `y` / `n`, `1` / `0` and quoted
  `"true"` / `"false"` are also accepted.
- A new file written by the app has `enabled: false` right under `title` when the command is off, and no `enabled`
  line when it is on. Turning a command back on removes the line.
- A new file has its keys in this order: `title`, `enabled`, `keyword`, `params`, `hotkey`, `type` and the keys of
  the type, `help`, `help_run`, `pin`, `icon`, `tags`, `when`.

### Parameters

```yaml
title: GitHub
keyword: github
params:
  - name: repo
  - name: path
type: url
url: https://github.com/example/{repo}/{path}
help: Opens a repository of example. Without a name, the organization.
help_run: gh repo list example --limit 20
```

`github` opens the organization, `github flintkey` the repository, `github flintkey issues` its issues.

- `params` is a list of `name` (required), `required` (default `false`) and `raw` (default `false`). A name uses
  ASCII letters, digits, `-` and `_`. A command whose required value is missing does not run.
- What follows the keyword is split at whitespace, one word per parameter in order. The last parameter takes the
  rest of the line, spaces included (`google how to tie a tie`). There is no quoting in the input, so only the last
  value can contain a space.
- Each parameter is written as `{name}` where its value goes, in `url`, an `args` item, `run` or `cwd`. Each value is
  written the way its place needs:

  | Place | Written as |
  |---|---|
  | `url` | Percent-encoded. After the host, `/` is kept, so a value can be a path (`github example/flintkey`); in the host it is encoded, so a value cannot change which site is opened |
  | `args` | As typed, as one argument. An item that was only placeholders and got no value is left out |
  | `run` | Quoted so the shell reads it back as typed, as one word, for the quotes it stands in: `{name}` becomes `'it'\''s'`, and `"say {name}"` becomes `"say it's"` with `\ " $` and backquotes escaped. The shell is PowerShell on Windows (`'it''s'`, backquote escapes inside `"…"`), and otherwise the login shell: fish gets its own escapes inside single quotes |
  | `cwd` | As typed. A folder that comes out empty means no folder |

  A missing optional value becomes nothing, not `''`, so `gh repo view {repo}` runs `gh repo view` without an empty
  argument. `${name}` is shell syntax and is not replaced; nor is `{word}` when no parameter has that name, or when
  it is escaped for the shell in `run` (`\{word}`; `` `{word} `` in PowerShell), so `awk '{print $1}'` and `{a,b}`
  are left alone. A placeholder counts as used if the shell of one of the command's OSes (`when.os`) replaces it.
- `raw: true` puts the value in as typed everywhere: not quoted in `run`, whatever quotes it stands in, and not
  percent-encoded in `url`. In `run` the shell then reads it, so a last parameter with `raw` passes the rest of the
  line as separate arguments (`run: github {args}` with `github my-repo 123` runs `github my-repo 123`), and `;`,
  `*`, quotes or `$(…)` in it act as shell syntax. A quote in a raw value also changes how the shell reads the
  values after it, which Flintkey quoted for the template alone. Raw placeholders get no warning (below). A value
  that is not valid shell syntax, such as an unclosed quote, makes the command fail, which a `script` command does
  silently.
- Limits of `run`: only plain text, `'…'` and `"…"` are followed, as on one command line. Inside `$(…)` within
  double quotes, backquotes, `$'…'`, `$((…))`, a here-document (a here-string in PowerShell) or a comment the value is
  written as if it stood outside quotes, and quotes inside a comment or a here-document throw off what follows. Text
  in such a value, like `;` or `$(…)`, may run as a command, or the value may split. This is no wider than what the
  user can already do in a terminal (the configuration and the values are both theirs), but a pasted value can do
  something unexpected, so it is reported as a warning: below the editor in the settings window as it is typed, and
  by `check`. The warning compares, for each placeholder, the quotes Flintkey assumes with those a POSIX shell (and,
  for a command that can run on Windows, PowerShell) would see. It does not stop the command from loading. Also, the
  quoting follows Flintkey's `$SHELL`: a Terminal.app profile that runs another shell, and Windows Terminal (which
  rebuilds the command line and may drop `"`), can read the value differently.
- Rules: `params` needs a `keyword`; every parameter must appear as `{name}`; names may not repeat; a required
  parameter may not follow an optional one (values are typed in order); a command with a required parameter may not
  have a `hotkey` (the hotkey has nowhere to type it). A hotkey or the settings window's Try runs a command with
  optional parameters as if nothing had been typed.

In the launcher:

- `<keyword> <values>` lists the commands with that keyword and parameters right after commands whose keyword is
  the whole text (`git log` above `git` taking `log`), then the usual search results for the whole text
  (`google chrome` may be a search for "chrome" or the app Google Chrome).
- A required parameter is shown as `<name>` and an optional one as `[name]` after the text.
- Enter on a command whose required value is missing puts `<keyword> ` in the input instead of running. With the
  keyword already typed, Enter says which value is missing.
- Usage counts are kept by command, whatever values were typed.

### Help

`help` and `help_run` are shown below the input while the input is the command's keyword, with or without values. A
command can have both: the text comes first.

- `help_run` runs in the login shell like `type: script` (`$SHELL -l -c`, PowerShell on Windows, without a console
  window), in the command's
  `cwd` when it is a `script` or `terminal` command (unless the folder is made from a parameter), with the command's
  `env` except secret references: help runs as the user types and never asks to unlock 1Password.
- It runs at most once each time the launcher is shown and the keyword typed, and again after the files change. It
  may take 5 seconds; after that it is stopped, with what it started (it runs in a process group of its own), and the
  help says so. A background job it leaves running is stopped too once its output has been read. The command is
  reaped only after that, so the group's id cannot have gone to another process. If Flintkey was started with
  `SIGCHLD` ignored (children reaped by the system), no signal is sent at all, and a command that runs too long keeps
  running. On Windows only the command itself is stopped (Windows finds children by a recorded parent id, which may
  belong to an earlier process), so what it started keeps running.
- The launcher asks for a command's help once per reading of the files (typing the keyword again uses the same
  answer, even while `help_run` still runs), and again when the files have been read again: after the reading that
  starts each showing, and after a change on disk.
- Its standard output is shown, or its standard error when the output is empty (many tools print their usage
  there). A failing exit status is ignored if something was printed (`tool --help` often exits with `1` or `2`).
  Terminal colors and cursor movement are removed, and the text is cut at 200 lines or 32 KB.
- Running it is a side effect of typing a keyword. Use a command that only prints.

## settings.yaml

```yaml
hotkey: alt+space
window:
  display: cursor
terminal:
  app: terminal
quick_translate:
  modifier: alt
  languages: [ja, en]
  provider: claude
quick_chat:
  modifier: meta
  provider: claude
  directory: ~/notes
send_to:
  - title: Search Google
    url: https://www.google.com/search?q={query}
    modifier: ctrl
  - title: Send to Spotlight
    spotlight: true
```

| Key | Default | Description |
|---|---|---|
| `hotkey` | `alt+space` | The global shortcut that shows the launcher |
| `window.display` | `cursor` | `cursor` / `primary` |
| `window.opacity` | `95` | Opacity of the launcher background in percent, `30` to `100` |
| `terminal.app` | OS default | `terminal` (Terminal.app on macOS) / `astragal` (macOS) / `windows-terminal` |
| `quick_translate` | absent (off) | Turns on [quick translation](#quick-translation) |
| `quick_translate.modifier` | `alt` | The keys held with Enter (see [Modifier keys of the quick features](#modifier-keys-of-the-quick-features)): `alt`, `shift+meta`, `right-alt` |
| `quick_translate.languages` | `[ja, en]` | Two different languages (`[ja, Japanese]` is the same one twice), as codes (`ja`, `en`, `zh`, `ko`, `fr`, `de`, `es`, … shown by name) or names |
| `quick_translate.provider` | `anthropic` with `api_key`, `claude` without | What translates: `anthropic` (the Anthropic API), `claude` (Claude Code), `codex` (Codex), `fm` (Apple Foundation Models; macOS 27 and later) or `script` (the command in `run`) |
| `quick_translate.model` | `claude-haiku-5-5` (anthropic, claude) / `gpt-6.2-sol` (codex) / `system` (fm) | The model, as the provider names it; not empty. A script has none |
| `quick_translate.api_key` | none; `anthropic` needs it | Where the Anthropic API key comes from: a 1Password reference (`op://vault/item/field`; fewer parts are refused) or `env:NAME`. The key itself is refused whatever the provider (the folder is meant to be shared with Git) and is never repeated in an error |
| `quick_translate.run` | none; `script` needs it | The shell command that translates, run like a `type: script` command |
| `quick_chat` | absent (off) | Turns on [quick chat](#quick-chat). `quick_chat: {}` turns it on with the defaults |
| `quick_chat.modifier` | `meta` | The keys held with Enter, written like `quick_translate.modifier`. The two must not overlap when both are on |
| `quick_chat.provider` | `claude` | `claude` (Claude Code) / `codex` (Codex) / `fm` (Apple Foundation Models, the model on the Mac; macOS 27 and later) |
| `quick_chat.model` | `claude-sonnet-5-5` (claude) / `gpt-6.2-sol` (codex) / `system` (fm) | The model, as the CLI names it; not empty |
| `quick_chat.directory` | `chat` in the state folder | The folder the agent runs in: an absolute path or one starting with `~`. Must exist (the default folder is made on first use). Not used by `fm` |
| `quick_chat.inherit` | `false` | `true` lets the CLI load the user's own settings, skills, MCP servers and hooks (see [Quick chat](#quick-chat)). Not used by `fm` |
| `quick_chat.sandbox` | `true` | `false` runs Claude Code's shell commands outside its sandbox (see [Quick chat](#quick-chat)). Only used by `claude` |
| `send_to` | four destinations (see [Send to](#send-to)) | Where the typed text can be sent, in the order offered. `send_to: []` offers nothing |
| `send_to[].title` | required | The row's title |
| `send_to[].url` / `run` / `spotlight` | exactly one | `url`: a web address with `{query}`. `run`: a shell command with `{query}`. `spotlight: true`: Spotlight's results (macOS) |
| `send_to[].modifier` | none | Keys that send to it with Enter, written like `quick_translate.modifier`. Must not overlap those of the quick features that are on, or of a destination before it |

The settings window has a switch for each of `quick_translate` and `quick_chat`. Off is the section being absent:
turning one off and saving removes the section and its values from the file.

If the file is missing or empty, the defaults are used.

### Modifier keys of the quick features

`quick_translate.modifier` and `quick_chat.modifier` name the keys held while Enter is pressed
(`crates/flintkey-core/src/modifier.rs`, `apps/desktop/src/lib/modifier.ts`).

- One or more of `ctrl`, `alt`, `shift` and `meta`, joined with `+`: `alt`, `shift+meta`, `ctrl+alt+shift`. The names
  hotkeys use are read too (`control`, `option`, `opt`, `cmd`, `command`, `super`, `win`). Each key at most once.
- A key may be the left or the right one of its pair: `right-alt`, `ctrl+left-shift`. Without `left-` / `right-`
  either one counts.
- Exactly these keys must be down: `alt` does not start with Option and Shift held. Enter with keys that belong to
  no quick feature is the plain Enter, as before.
- When both quick features are on, their keys must not overlap: no way of holding the keys may start both. `alt` and
  `right-alt` overlap (the right Option fits both); `left-alt` and `right-alt`, or `alt` and `alt+shift`, do not.
- The file is written in the order `ctrl`, `alt`, `shift`, `meta` (`shift+meta`, `right-alt`).

How the side is known: an Enter press only says that Option is down, not which one. The launcher follows the
modifier keys' own key-down and key-up events (`KeyboardEvent.code`: `AltLeft`, `AltRight`, …), and forgets a key as
soon as any key event says that modifier is no longer down (the release may have gone to another window).

- A key that was already down when the launcher appeared has no known side. Enter with the keys of a quick feature
  on the wrong or an unknown side does nothing (it is not passed on as a plain Enter, which would run the selected
  row); release the key and press it again.
- A combination without `left-` / `right-` does not depend on any of this: it is read from the Enter press alone.

## Saving

Saving from the form (`Store::save_command`) does one of the following to the file.

| Result | Condition |
|---|---|
| `Unchanged` | The file already has the same meaning. Nothing is written |
| `Created` | There was no file. It is created in the fixed format |
| `Edited` | Only the keys whose meaning changed were rewritten. Comments and formatting are kept |
| `Rewritten` | The whole file was rewritten in the fixed format. Comments are lost |

- Keys are compared by meaning, not by text. Keys with the same value are not written
  (writing them would normalize the quoting and produce unrelated diffs).
- The result of the in-place edit is read back and validated; if it does not have the same meaning as the requested command, the save switches to `Rewritten`.
  It is also `Rewritten` if the original file was not a valid command.
- Saving from raw YAML (`Store::save_command_source`) rejects text that is not a valid command.
- Saving from the form reads the text back before writing, and rejects the save if it cannot be read as the same command
  (so that a command with an invalid value, such as an empty title, does not break the file).
- Writes go to a temporary file, which is then renamed.
- The id becomes the file name, so ids containing a path separator, `:`, or a leading `.` are rejected.

Reading uses `serde-saphyr`, and in-place editing uses `yaml-edit`.

## Secrets

- Only references are written in the configuration: `op://<vault>/<item>/<field>`.
- They are resolved with the 1Password CLI (`op inject`) just before running, and passed to the child process as environment variables.
- All references needed for one run are resolved with a single `op inject` (so the unlock prompt appears once).
- The run plan (`launch::plan`) does not resolve references. Just showing a plan never asks
  to unlock 1Password. Resolution happens in `launch::execute` (`launch::resolve` for a script with `output`), and the resolved values are discarded once they are passed to the child process.
- Resolved values are not written to disk. Debug output shows only the environment variable names.
- The command is not launched if a resolved value is empty, the number of values does not match the number of references, or a reference remains unreplaced.
- `help_run` never resolves references: they are left out of its environment (see [Help](#help)).
- Resolution has no timeout. The calling thread blocks while waiting for 1Password to be unlocked, so
  do not call it from the UI thread.
- `op` is looked up in `/opt/homebrew/bin` and `/usr/local/bin` (GUI apps do not inherit the shell's PATH).

## Running actions

| type | macOS | Windows | Linux |
|---|---|---|---|
| `url` | Passed to the OS (`open`) | Passed to the OS | Passed to the OS |
| `app` | `open -a <app> [--args ...]` | Without arguments, passed to the OS. With arguments, launched directly | Launched directly |
| `script` | `$SHELL -l -c <run>` | `powershell.exe -NoProfile -Command <run>` | `$SHELL -l -c <run>` |
| `terminal` | Terminal.app (AppleScript), or `astragal --working-directory <cwd or home> -e <run>` | `wt.exe [-d <cwd>] powershell.exe -NoExit -Command <run>` | Not supported |

- A leading `~` in `cwd` and `app` is expanded to the home directory (`app` is passed without going through a shell).
- On macOS, scripts get `/opt/homebrew/bin` and `/usr/local/bin` prepended to `PATH` if they are missing.
  The `PATH` of an app launched from the Dock does not contain them. If the command sets `PATH` in `env`,
  they are not added.
- `-l` is added only for zsh / bash / fish / ksh.
- The command line is passed to Terminal.app as an AppleScript argument (not embedded in the source).
  If Terminal was not running, the empty window it opens at launch is used.
- Astragal is run through the command-line tool in `/Applications/Astragal.app`; `run` is one `-e` argument, so
  Astragal's shell receives it as is. An Astragal installed elsewhere is not found.
- Running does not wait for the command to finish, except a script with `output`.
- Values typed for `params` are put into the action before the plan is made (see [Parameters](#parameters)).

Limitations:

- Once the helper process used for launching (`osascript`, `open` etc.) has started, the run is treated as a success. Later failures
  (such as macOS not allowing control of Terminal.app) are not detected. The output of a script without `output` is discarded, and
  its failure is not noticed.
- With `terminal`, specifying `cwd` types `cd <cwd> && <run>` into the terminal. If `run` is split into
  several statements by `;` or newlines, the second and later statements run even if `cd` fails.
- Quoting of `cwd` follows POSIX shell rules. In fish, a path containing a backslash cannot be passed correctly.

- iTerm2 is not supported. With the approach of sending text right after creating a window, the input gets mixed with the replies to
  queries that the shell's startup sends to the terminal, and the command can be broken.
- "Type into the terminal without running" is not supported.

### Script output

```yaml
title: My IP address
keyword: ip
type: script
run: curl -s https://example.com/ip
output: copy
```

| `output` | What happens |
|---|---|
| none (default) | The script is started and left alone. Its output is discarded |
| `show` | When it ends, the launcher shows what it printed. Enter copies it |
| `copy` | When it ends, its standard output, without the newlines at its end, is copied to the clipboard |

- The launcher hides as for any command, and the script runs on a thread of its own, with the runner of `help_run`
  (`help::run`): a process group of its own, no input, terminal colors and cursor movement removed from the output.
- **It may take 10 minutes.** Long enough for a deploy, and a script that waits for something that never comes still
  ends. After that it is stopped, with what it started, and the launcher says so. On Windows only the script's shell
  is stopped (see [Help](#help)).
- What the script leaves running in the background is stopped when the script ends, since it could keep the output
  open; the output is read for at most 5 seconds more then, and `show` shows what had arrived. To start something that
  stays, leave `output` out.
- An exit status other than 0 is a failure: the launcher shows the status and the standard error, as an error, and
  nothing is copied. With PowerShell that is the status of the last command.
- `show` shows standard output, or standard error when that is empty (many tools report there even when all went
  well), cut at 200 lines or 32 KB. Copying it copies the whole, unless there was more than 1 MB, of which the rest is
  not kept. A script that printed nothing is reported as done.
- `copy` says nothing when it worked. It leaves the clipboard alone and shows an error when nothing was printed, when
  there was more than 1 MB, when a background job still held the output open, and when it is not UTF-8: part of a value or a damaged one must not be pasted as if
  it were the whole. Windows PowerShell prints in the system's code page, so only ASCII is sure to work there.
- The result does not take key input, like a run failure (see [Error display](#error-display)): the user may be typing
  in another app by the time the script ends. A click in the window gives it the keyboard. On Windows, where the window
  cannot appear without taking key input, the result waits and is shown the next time the user shows the launcher.
  Copying works there while the launcher stays hidden.
- Enter copies the newest output only while nothing is typed and the selection has not been moved, with keys or the
  pointer, since it appeared. Output that arrives while the launcher is in use is shown with a Copy button and does not
  change what Enter does. Output of several scripts is listed newest first. It goes away when the window hides.
- Hotkeys and Try in the settings window work the same (Try reports a failure in the settings window).
- Secret references are resolved just before the script runs, as always. What it printed is kept in memory until the
  launcher has shown it, and is neither logged nor written to disk.
- Quitting Flintkey does not stop a script that still runs; its result is lost, and so is its time limit.

## Search ranking

When the input is empty: pinned → most used → by title.

When there is input:

1. A `keyword` (any of its aliases) exactly matches the input (case-insensitive)
2. A `keyword` followed by whitespace and values, for a command with `params` (see [Parameters](#parameters))
3. The input has a space or a symbol, and a `keyword` starts with it as typed (`git-` for the keyword `git-log`)
4. A `keyword` is the input once spaces and symbols are dropped from both (`gitlog`, `git log` and `git_log` for the
   keyword `git-log`)
5. A `keyword` starts with the input, compared the same way
6. A fuzzy match on `title`, `keyword` or an app's aliases (characters may be skipped; word order does not matter)

Within the same tier: for 6, match quality, then usage count, then title. For 1 to 5, usage count, then title.
Commands that do not match are not shown.

Spaces and symbols in the input:

- 4 and 5 compare only letters and digits (as Unicode defines them). Everything else is dropped from the keyword and
  from the input.
- 3 keeps a keyword that is still being typed above a shorter one: without it, `git-` would list the keyword `git`
  (4) above `git-log` (5). It needs a space or a symbol in the input, so `gitlog` lists `git-log` (4) above
  `gitlogger` (5).
- In 6, a symbol in the input does not have to be in the name (`git-hub` finds `GitHub`). When the name has it, it
  adds to the match quality (`notepad++` lists `Notepad++` above `Notepad`). Symbols have no special meaning (`!`
  and `^` do not work as in fzf). Whitespace of any kind, a full-width space included, separates the words.
- An input without a letter or a digit (`!!`) is matched as typed.
- 2 needs the keyword as it is written, because values are split from it at whitespace. It stays above 4: `g mail`
  is `g` taking `mail` first, and a command whose keyword is `gmail` after it.

Usage counts are kept in `usage.json` in the state folder.

## Icons

Every row of the launcher shows an icon. The first of these that loads is shown:

1. The command's own `icon`.
2. For `type: url`, the site's favicon; for `type: app`, the app's icon.
3. The icon of the command's first tag that has one (`tags` in `icons.yaml`).
4. The icon of the command's type (built into the app: globe, tiles, code brackets, terminal).

While a better icon is still loading, a lower one is not shown (it would flash and be replaced); the type icon
stands in.

An icon value (a command's `icon`, a tag's icon in `icons.yaml`) is one of:

| Written as | Meaning |
|---|---|
| `https://…` or `http://…` | An image on the web |
| `/full/path.png`, `~/path.png` | A file anywhere |
| A name defined in `icons.yaml` | That icon |
| Anything else (`work.png`, `sites/docs.svg`) | A file in the `icons` folder of the configuration folder. `..` and `.` are refused, and a link in the folder that leads outside it is not followed |

Names are looked up before paths, so a name hides a file of the same name in the `icons` folder.

`icons.yaml`:

```yaml
icons:                          # named icons, for a picture used by several commands or tags
  - name: work
    path: work/briefcase.svg    # same rules as an icon value, except it cannot be another name
  - name: wiki
    url: https://wiki.example.com/logo.png
tags:                           # tag → icon value
  work: work
  web: globe.png
```

They are called named icons: an icon value can be the name instead of the path or URL. A problem in `icons.yaml` is
shown like other configuration problems, and only costs the icons it defines.

Formats: PNG, JPEG, GIF, WebP, ICO, BMP and SVG, up to 2 MB. A file or response that is not one of these (an HTML
error page, for example) counts as not loading.

Loading:

- App icons are drawn by the system (`NSWorkspace`; on Windows the shell's `IShellItemImageFactory`), so icons kept
  in an asset catalog or a Store package work.
- Favicons: the root page of the site (`scheme://host:port/`) is fetched, never the command's own URL (opening it
  may do something, such as signing out). The `<link rel="icon">` / `apple-touch-icon` it declares are tried,
  scalable and larger first, then `/favicon.ico`. An icon link to another host that is `localhost`, `*.local` or a
  loopback, private, link-local or other non-public address (including one written as an IPv4-mapped IPv6 address)
  is not followed, so a page cannot make the app send requests into the local network. Redirects are followed one
  hop at a time (at most 5) and each hop is checked the same way. For a host other than the site's, the name is
  resolved first, refused if any address is not public, and the connection is pinned to the checked address
  (`curl --resolve`), so the name cannot resolve differently in between. URLs with credentials are refused. A favicon is looked up only when its row is shown; this sends a request to the site of every
  `type: url` command that appears in the list, and of every `send_to` destination with a `url` when those are
  offered (the built-in ones included: www.google.com, chatgpt.com and claude.ai). Only the site's root is asked
  for, never the typed text.
- Images from the web (favicons and `https://` icons) are fetched with `curl` (5 second limit) and kept in
  `icon-cache/` in the state folder. They are fetched again after 7 days; until that succeeds the old one is shown.
- A picture that does not load is not tried again for 5 minutes. Changing a file in the configuration folder
  forgets local images and failures, so a replaced image or a fixed value shows at once.
- Fetching and drawing happen off the main thread, so typing never waits for an icon.

The settings window has an Icon field for commands. Named icons and tag icons are edited in `icons.yaml`.

## Built-in system commands

On macOS, these are available without a command file (`crates/flintkey-core/src/system.rs`). Like apps, they are
listed only once something is typed; the keywords rank them first.

| Title | Keywords | What it does |
|---|---|---|
| System Settings | `settings`, `preferences` | Opens System Settings |
| Start Screen Saver | `screensaver`, `screen saver` | Opens `ScreenSaverEngine.app` |
| Lock Screen | `lock` | `pmset displaysleepnow`: turns the display off, which locks the screen when a password is required immediately after the display turns off (the default). Sending ⌃⌘Q would need the Accessibility permission |
| Restart… | `restart`, `reboot` | Asks the login window to restart. macOS shows its confirmation with a countdown, and apps can save first |
| Log Out… | `logout`, `log out` | Asks the login window to log out, with the same confirmation |
| Launchpad | `launchpad`, `apps` | Opens Launchpad, or the Apps app on macOS 26 and later, which replaced it |

System Settings panes open through `x-apple.systempreferences:` URLs with the pane's extension id (the
`CFBundleIdentifier` of its bundle in `/System/Library/ExtensionKit/Extensions`). Their rows show the System
Settings icon, as do command files whose `url` uses that scheme.

| Title | Keywords |
|---|---|
| Bluetooth Settings | `bluetooth` |
| Wi-Fi Settings | `wifi`, `wi-fi` |
| Network Settings | `network` |
| VPN Settings | `vpn` |
| Accessibility Settings | `accessibility` |
| Keyboard Settings | `keyboard`, `shortcuts`, `keyboard shortcuts` (the shortcuts sheet has no address; the pane's button opens it) |
| Siri Settings | `siri`, `apple intelligence` |
| Desktop & Dock Settings | `desktop`, `dock`, `mission control`, `stage manager` |
| Displays Settings | `displays`, `display arrangement` |
| Privacy & Security Settings | `privacy` (not `security`, so `se` still ranks System Settings first) |
| Sound Settings | `sound`, `audio` |
| Notifications Settings | `notifications` |
| Trackpad Settings | `trackpad` |
| Login Items Settings | `login items`, `startup` |
| Software Update | `software update`, `update` |

Their ids start with `system:`. A command file that opens System Settings (or any app) without arguments hides
the duplicate app search entry, as other commands do.

On Windows, Settings (`settings`, `preferences`) and its pages are built in. The pages open through `ms-settings:`
URLs and show the Settings icon, as do command files whose `url` uses that scheme. Settings is also found by the name
Windows gives it (`設定`). Some pages have no keyword, so that they do not rank above apps starting with the same
letters; their title finds them.

| Title | Keywords | Page (`ms-settings:…`) |
|---|---|---|
| Display Settings | `display`, `displays` | `display` |
| Night Light Settings | `night light` | `nightlight` |
| Sound Settings | `sound`, `audio` | `sound` |
| Notifications Settings | | `notifications` |
| Power Settings | `sleep`, `battery` | `powersleep` |
| Storage Settings | | `storagesense` |
| Clipboard Settings | | `clipboard` |
| About This PC | `about this pc`, `pc name` | `about` |
| Bluetooth Settings | `bluetooth` | `bluetooth` |
| Printers Settings | `printers`, `scanners` | `printers` |
| Mouse Settings | `mouse` | `mousetouchpad` |
| Touchpad Settings | `touchpad`, `trackpad` | `devices-touchpad` |
| Keyboard Settings | `keyboard` | `easeofaccess-keyboard` |
| Network Settings | `network` | `network-status` |
| Wi-Fi Settings | `wifi`, `wi-fi` | `network-wifi` |
| Ethernet Settings | `ethernet` | `network-ethernet` |
| VPN Settings | `vpn` | `network-vpn` |
| Proxy Settings | `proxy` | `network-proxy` |
| Personalization Settings | `personalization`, `wallpaper` | `personalization` |
| Taskbar Settings | | `taskbar` |
| Installed Apps Settings | `installed apps`, `uninstall` | `appsfeatures` |
| Default Apps Settings | `default apps` | `defaultapps` |
| Startup Apps Settings | `startup`, `login items` | `startupapps` |
| Accounts Settings | | `yourinfo` |
| Sign-in Options Settings | `sign-in`, `windows hello` | `signinoptions` |
| Date & Time Settings | `time zone` | `dateandtime` |
| Language Settings | `language` | `regionlanguage` |
| Accessibility Settings | `accessibility` | `easeofaccess` |
| Privacy & Security Settings | `privacy` | `privacy` |
| Windows Update | `windows update`, `update` | `windowsupdate` |

Linux has none.

## Built-in commands for Flintkey itself

On every OS, these are available without a command file (`crates/flintkey-core/src/builtin.rs`). Like apps, they are
listed only once something is typed.

| Title | Keywords | What it does |
|---|---|---|
| Flintkey Settings | `flintkey`, `flintkey settings`, `config` | Opens the settings window on General |
| Flintkey Commands | `commands`, `edit commands` | Opens the settings window on Commands |
| Add New Command… | `new command`, `add command` | Opens Commands with a new command started. What is typed after the keyword fills it in: a web address (`add command https://example.com/wiki`) becomes the URL to open, anything else (`add command Team Wiki`) the title |
| Quick Translation Settings | `quick translation` | Opens the settings window on Quick translation |
| Quick Chat Settings | `quick chat` | Opens the settings window on Quick chat |
| Send To Settings | `destinations` (not `send to`, so `se` still ranks System Settings first) | Opens the settings window on Send to |
| About Flintkey | `about flintkey`, `version` | Opens the settings window on About |
| Open Flintkey Config Folder | `config folder` | Opens the configuration folder in the file manager |

- Their ids start with `flintkey:`, their rows show `flintkey` as the type, and uses are counted like any command's.
  They launch nothing: the app does what they ask itself, and they cannot be given a hotkey.
- A command file given one of these ids by hand (a file name with `:`, which Flintkey never writes) takes the
  built-in command's place, here and for the system commands.
- Where the settings window should open (a pane, a new command) is kept by the app until the window's page takes it,
  so it is not lost when the page has not loaded yet. Unsaved edits in the Commands pane are asked about before a
  new command replaces them.

## Calculator

When the input is a calculation, its answer is the first row (`crates/flintkey-core/src/calc.rs`); the matching
commands follow as usual. The exception is a command whose keyword is exactly the input: it keeps the first row, and
the answer comes second. Enter (or a click) on the answer copies it to the clipboard, then hides the window. The copy
uses the OS's own program (`pbcopy` on macOS, `clip` on Windows; `wl-copy` or `xclip` on Linux), so no permission is
needed; if it fails, the window stays open with the error. The answer is worked out again from the input when it is
run, and a click on an answer the list has not updated yet does nothing.

The row's id is `calc:result`; it is not counted in `usage.json`. A command file given that name by hand keeps the
id, and the calculator is turned off.

- Operators: `+ - * / %` (`%` is the remainder), `^` or `**` (power, right-associative; `-2^2` is `-4`), `!`
  (factorial, whole numbers up to 170), parentheses, and a sign before any operand (`3 * -2`, `2^-1`).
- Numbers: `12`, `.5`, `1.5e3`. No thousands separators.
- Constants: `pi` (or `π`), `tau`, `e`.
- Functions of one argument, angles in radians: `sqrt cbrt abs exp ln log` (base 10) `log10 log2 sin cos tan asin
  acos atan sinh cosh tanh floor ceil round trunc`. Names ignore case.
- Full-width characters typed with a Japanese input method (`１＋２`) and `×`, `÷`, `−` are read as ASCII.
- The result is rounded to 12 significant digits (`0.1+0.2` is `0.3`), written plainly from 1e-6 to 1e16 and with an
  exponent outside (`1.15292150461e18`). Results that are not finite numbers (`1/0`, `sqrt(-1)`) show no row.

So that typing a keyword is never taken over, an input is only answered when it is clearly a calculation: it must
use an operator, a function or `!`. `42`, `-5`, `(5)` and `pi` alone are not answered, nor is anything that does not
parse whole (`c++`, `2fa`, `g foo`). Starting the input with `=` answers anything that parses (`=pi`). Inputs longer
than 256 bytes, or nested more than 64 deep (parentheses, function arguments, signs and exponents each count), are
not read.

### Unit conversion

`<number or calculation> <unit> to <unit>` (or `in` for `to`) is answered in the same row
(`crates/flintkey-core/src/units.rs`): `10 in to cm`, `72 F in C`, `(3+2) km to mi`. The row shows the value with its
unit (`25.4 cm`); Enter copies the value alone (`25.4`). Everything above applies: the exact-keyword rule, full-width
characters, 12 significant digits, the length limit.

- Length, mass, temperature, volume, area, speed, data and time. Units of different kinds (`5 km to kg`), an unknown
  unit, and an input without the unit to convert to (`10 in`) show no row, nor do searches such as `log in` and
  `how to tie a tie`.
- Units are read by symbol or English name, singular or plural, in any case; the exceptions are the data units
  below. `m²`, `m^2`, `m2` and `sq m` are the same.
- Where a spelling could mean two units:

| Typed | Read as |
| --- | --- |
| `gal`, `qt`, `pt`, `cup`, `fl oz`, `tbsp`, `tsp` | US liquid measures. The imperial ones are `uk gal`, `uk pt`, `uk fl oz` |
| `ton` | The US ton (2000 lb). `t` and `tonne` are 1000 kg; `uk ton` is 2240 lb |
| `oz` | Mass. The volume is `fl oz` |
| `kB`, `MB`, `GB`, `TB`, `PB` | Powers of 1000. `KiB`, `MiB` and so on are powers of 1024 |
| `Kb`, `Mb`, `Gb`, `Tb`, `b` | Bits, only when written exactly so (`100 Mb to MB` is `12.5 MB`). In any other case, including all lowercase (`mb`), they are bytes, except `b` |
| `m`, `mi`, `min` | Metre, mile, minute |
| `nm` | Nanometre. The nautical mile is `nmi` |
| `c`, `f`, `k` | Degrees Celsius, degrees Fahrenheit, kelvin |

- Months and years are not units here, because their length varies. Currencies (`100 usd in jpy`) are not either:
  they need exchange rates from the network.

## Quick translation

With `quick_translate` in `settings.yaml`, the launcher translates what is typed between the two languages
(`crates/flintkey-core/src/translate.rs`, `apps/desktop/src-tauri/src/translating.rs`, `apps/desktop/src/lib/translate.ts`).

- While the modifier keys are held and something is typed, a line below the input says what they do with Enter:
  `⌥↵ Quick translate (Japanese → English)` (`right ⌥↵` when a side is named). The direction there is a guess from the letters used (kana and kanji,
  Hangul, Latin…); `Japanese ⇄ English` when it cannot tell.
- The modifier keys + Enter send the text to the translator `provider` names (see below). The model detects the
  language: text in the first language is translated into the second, anything else into the first. Every model
  gets the same instructions and the same JSON schema, which makes the answer the detected and target languages,
  the translation, and the IPA of the English side when either side is English.
- The answer is shown below the input, with the pronunciation. Enter copies the translation (as the calculator
  does) and hides the window; Speak reads it aloud (`say` with a voice for the language on macOS; System.Speech on
  Windows, with an installed voice of the language's culture when there is one; no button on Linux); the modifier + Enter again translates again (a held-down repeat is ignored, and does not reach Enter either). Typing
  hides the answer; it comes back if the text is the same again. When the settings change while the window is open,
  a shown answer goes away.
- `provider: anthropic` asks the Anthropic Messages API (`output_config.format` with the schema; forced tool use
  is refused by some models). The request is made with curl. The URL, headers (with the API key) and body go through curl's standard input
  (`--config -`), so the key is not in the process list or on disk; with `env:NAME`, that variable is also removed
  from curl's environment. A 1Password reference is resolved for each translation, like a command's secrets, and
  the key is not kept. 1Password's prompt takes the focus, which hides the launcher; when the answer arrives and the
  launcher is hidden, it comes back with the text and the answer (the request is kept in the app, not the page). Only the latest request does this, and not after the user closed
  the window (Esc, the launcher hotkey, running a row, copying): every hide except one caused by losing the focus
  cancels it.
- Text over 2000 characters is not sent; the API's answer may use up to 8192 tokens (an answer cut off there is
  reported as too long); curl gives up after 30 seconds.
- Copying sets `LC_CTYPE=UTF-8` for `pbcopy` (an app started from the Dock may have no locale), and gives `clip`
  UTF-16 with a byte order mark, so non-ASCII text is copied intact.

The other translators are programs on this machine, started once for each translation with the text on their
standard input (never in an argument) and stopped after 60 seconds (`help::run`; with everything they started on
macOS and Linux, the program alone on Windows). They need no API key. Claude Code and Codex are found the way the quick chat finds them (through the
login shell) and run in a folder of the app's own (`translate` in the state folder), so no project of the user's is
in reach. Without `provider`, a section with `api_key` uses the API, as it did before `provider` existed, and one
without uses Claude Code.

- `provider: claude`: `claude -p --output-format json --json-schema <schema> --system-prompt <instructions>`, with
  no tools at all (`--tools ""`), none of the user's own, project or local settings, MCP servers, skills or commands
  (`--setting-sources ""`, `--strict-mcp-config`, `--disable-slash-commands`) and no saved session. Settings an
  organization manages for the machine cannot be skipped; hooks set there still run. The answer is the
  `structured_output` of what it prints. It uses the account Claude Code is signed in to. About 6 seconds for a
  sentence on the machine it was tried on.
- `provider: codex`: `codex exec --sandbox read-only --ephemeral --ignore-rules --output-schema <file>
  --output-last-message <file> -`, contained exactly like the isolated Codex of quick chat
  (`agent::isolated_codex_process`): the features that run commands, hooks, plugins, app connectors, browser and
  computer use and sub-agents are turned off (`--disable …`), `notify` is cleared, every MCP server its config or a
  project config above the work folder names is turned off by name, and `CODEX_HOME` is the folder whose config was
  read. The read-only sandbox alone would leave it able to run commands that read any file, so text to translate
  that carries instructions could make it send a file's content to the model. A config that cannot be read refuses
  the translation. Codex takes one prompt, so the instructions and the text go in together, the text last and
  marked off. The schema and the answer are files in a folder made for the translation and removed after it; a
  folder an earlier run left behind (the app was quit meanwhile) is removed before the next one. About 10 seconds,
  and many more tokens than the others (the agent's own prompt comes along).
- `provider: fm`: `/usr/bin/fm respond --no-stream --schema <schema> --instructions <instructions>`. fm refuses a
  schema without `title` and `x-order`, so it gets those too. Nothing leaves the machine. The model is small: it
  names languages by code (shown by name all the same) and its pronunciation is unreliable. As with quick chat,
  Apple's terms must be agreed to once (`sudo fm license`).
- `provider: script`: `run` is started like a `type: script` command (the login shell on macOS and Linux,
  PowerShell on Windows), with the two languages by name in `FLINTKEY_FIRST_LANGUAGE` and
  `FLINTKEY_SECOND_LANGUAGE`. What it prints is the translation; when that is a JSON object with `translation`
  (and optionally `source_language`, `target_language`, `pronunciation`), it is read as the whole answer. A script
  that prints plain text names no languages, so the line that shows them is left out. A script that fails shows
  the first line it wrote to standard error. The text is UTF-8 both ways; on Windows a PowerShell script has to
  set its console encodings to read and write it (not checked on a real machine).
- These programs inherit the app's environment, like any command the launcher runs.
- A translator that is not installed, not signed in, or answers in another shape shows a one-line reason below
  the input.

## Quick chat

With `quick_chat` in `settings.yaml`, the modifier keys + Enter in the launcher open a chat with what is typed as the
first message: with an AI coding agent's CLI, Claude Code (`claude`) or Codex (`codex app-server`), or with the
model on the Mac, fm (`fm respond`, Apple Foundation Models)
(`crates/flintkey-core/src/chat.rs`, `apps/desktop/src-tauri/src/agent.rs`, `apps/desktop/src/lib/chat/`,
`apps/desktop/src/chat/`). It is a port of Kayoiji's text pad chat, and uses the same chat engine,
[beckwell-ai-chat](https://github.com/cyberneura/beckwell-ai-chat), as a git submodule
(`apps/desktop/vendor/beckwell-ai-chat`).

- While the modifier is held and something is typed, a line below the input says `⌘↵ Quick chat (Claude Code)`.
  The modifier + Enter hides the launcher and shows the chat window (a second window, `chat.html`, created hidden
  with a dark background at startup). A held-down repeat is ignored and does not reach Enter. On Windows, `meta` is
  the Windows key, which the system may take; pick another modifier there. On Windows only `provider: codex` starts:
  Claude Code's sandbox, which the chat requires, is not available there, so `claude` is refused with a message.
- Each quick chat starts a new conversation: the agent of an earlier one is stopped. The text is kept in the app
  until the window takes it (`chat_session`), and sent once the CLI accepts messages.
- The window shows the conversation (Markdown, tool calls, permission requests, `AskUserQuestion` questions), the
  CLI, the model and the folder. ⌘Enter (Ctrl+Enter elsewhere) sends; Stop interrupts the answer; New chat starts
  again with the same settings. The buttons show icons (Bootstrap Icons, an icon font) and name themselves in a
  tooltip that appears as soon as the pointer is over them; Allow and Deny on a permission request also keep their
  word next to the icon. Closing the window (Close, ⌘W / Ctrl+W) stops the agent; the window is hidden, not
  destroyed. Links open in the browser (web links only). Quitting the app stops the agent too (SIGTERM, then a kill
  after 2 seconds). On macOS and Linux the agent leads a process group of its own, and the signals go to the whole
  group, so the tools and MCP servers it started end with it; once the agent has ended, whatever is left in the group
  is killed. On Windows only the agent itself is stopped.
- What Claude Code or Codex writes to standard error is shown in the window as an error, line by line. When the
  agent ends by itself, the note that it exited waits for the end of its standard error, so that the lines it wrote
  come first, but for at most 1 second: something the agent started may keep standard error open (on Windows nothing
  ends what it started, so the note can come that much later). Lines that arrive after the note are not shown.
- The end of the agent is noticed from the process itself, not from the end of its standard output, which a tool or
  MCP server it started may hold open. The lines the agent wrote to standard output before it ended come before the
  note: while they are being relayed they are waited for, and the wait stops once the reader has waited for more output
  for 1 second after the end (5 seconds at most in all). Standard error's 1 second is counted from the end too, so the
  two waits run together. A stop that arrives while the last lines are relayed still means no note (and an fm turn
  stopped that way is not kept).

  | The agent ended, and something it started holds… | macOS / Linux | Windows |
  |---|---|---|
  | standard output | The group is killed, which closes the output; the agent's last lines, then the note | Nothing is stopped; the note after the agent's last lines, once the output has been quiet for 1 second |
  | standard error | The group is killed; the note after the last error lines (1 second at most) | Nothing is stopped; the note after 1 second at most |
  | both | As above | The note after about 1 second |
  | nothing | The note at once, after the last lines | The same |

  A process that left the group (a new session) is not killed on macOS / Linux either, and is treated as on Windows.
  On Windows the threads reading what the leftover process holds end only when it ends; what they read after the note
  is not shown.
- Claude Code and Codex start with a guide to Flintkey (`apps/desktop/src-tauri/src/chat_guide.rs`): that they run
  inside Flintkey, this machine's configuration folder and the app binary that answers `check`, how to work out a
  new launcher item with the user (asking for what is missing, and pointing out what would go wrong when it runs:
  a `script` that needs a terminal, one that never ends, a missing `cwd`, `raw` values, secrets written as text),
  and the Flintkey skill (`skills/flintkey/SKILL.md`, built into the binary, without its front matter). Claude Code
  gets it with `--append-system-prompt`, isolated Codex as `developerInstructions` in `thread/start` and
  `thread/resume` (written by the app; what the page sends there is dropped). The guide tells each what it can do:
  Claude Code reads the folder and writes after Allow; isolated Codex can neither read nor change files, so it gives
  the whole file for the user to save. Codex with `inherit: true` gets no guide: `developerInstructions` would
  replace the `developer_instructions` of the user's Codex config. fm gets no guide either: the skill alone is larger
  than its context.
- The CLI is started through the user's login shell (`$SHELL -lc`, falling back to zsh / sh for shells that do not
  run sh scripts), so it is found on the PATH a terminal has; an app started from the Dock lacks it. Whatever the
  shell's startup files print is kept out of the JSON stream. On Windows the CLI is started directly and must be an
  `.exe` on the app's PATH (npm's `.cmd` shims are not found).
- What contains the agent:
  - Claude Code runs with its sandbox on (`failIfUnavailable`: it refuses to start without one; no retry outside
    it; sandboxed commands are not approved automatically), in its `default` permission mode even when the user's own
    default is `auto` (`--permission-mode default`, `--permission-prompt-tool stdio`). In that mode it reads files and
    runs some read-only commands without asking; editing files and other commands ask in the window first. Its shell
    commands run inside the OS sandbox. Flintkey's configuration folder is added to its folders (`--add-dir`), so it
    reads the configuration without asking; writing there still asks. `FLINTKEY_CONFIG_DIR` is set to that folder
    (as an absolute path) after the login shell's startup files, so `check` reads the folder the guide names.
    The folder is also in the sandbox's write scope then: with `inherit: true`, a Bash command the user's own
    permission rules allow can change the configuration without asking, as it can change the chat folder.
  - The one exception the user can choose: `quick_chat.sandbox: false` (the sandbox switch in the settings window's
    Quick chat pane; on by default) starts Claude Code with `sandbox.enabled: false` in `--settings`, so its shell
    commands run outside the sandbox with the user's own permissions. Written explicitly, it also overrides a sandbox
    the user's own settings turn on with `inherit: true`. Everything else stays: the `default` permission mode, the
    prompts in the window (commands other than reading ones still ask before they run), `inherit` as set. With
    `inherit: true` the user's own permission rules apply as well, so a command they allow runs outside the sandbox
    without asking. The page cannot turn it off: `settings_save` and `settings_save_source` refuse a call that does
    not come from the settings window (every window can call the app's own commands), and `agent_start` reads the
    key from `settings.yaml`. The calls that write, delete or run command files (`command_save`,
    `command_save_source`, `command_set_enabled`, `command_delete`, `command_try`) are refused the same way, since a
    command's script runs outside any sandbox. The chat page still answers the agent's permission requests (Allow /
    Deny), as it always has. The
    chat window shows `no sandbox` in its header while it is off. It does not apply to Codex, which stays in its
    read-only sandbox with approval `never` (without the sandbox that would run every command without asking), nor
    to fm. Claude Code is still refused on Windows.
  - Codex runs in its `read-only` sandbox with approval `never`: with `on-request`, a command approved in the window
    would run outside the sandbox.
  - With `inherit: false` (the default), neither loads the user's own CLI settings, since some of what they hold runs
    outside the sandbox (MCP tools, hooks, Claude Code's `sandbox.excludedCommands`, Codex's approval rules in
    `~/.codex/rules`). Claude Code gets `--setting-sources ""` and `--strict-mcp-config`. Codex's app-server always
    reads its config and rules, so the features that run commands, hooks, plugins, app connectors, browser and
    computer use and sub-agents are turned off (`--disable …`), `notify` is cleared (`-c notify=[]`), and every MCP
    server Codex could load is turned off by name (`-c mcp_servers.<name>.enabled=false`): those in the user's
    `config.toml` and those in the project config `.codex/config.toml` of the chat folder and of every folder above it
    (Codex reads project layers from its folder up to the project root of a trusted project; all ancestors are a
    superset). A server only a project config names also gets a placeholder transport of its kind
    (`command="false"` or a local `url` that is never contacted): Codex reads the config without the project layer
    for `mcpServerStatus/list`, and refuses an entry that has only `enabled`. Any of those files that cannot be read
    or parsed, or a server name that is not a bare TOML key (letters, digits, `-`, `_`), refuses the start instead of
    being skipped. Codex has no option to skip project config layers that we could confirm, so there is no override
    for that. After the start the page asks Codex for its MCP servers and does not begin while one with tools is left. As a result, isolated Codex can only answer: it cannot run
    commands or read files. Codex is started as `env CODEX_HOME=<folder> codex …` after the login shell's startup
    files, with the folder whose `config.toml` the app read, so a `CODEX_HOME` set by the shell cannot bring in MCP
    servers the app did not turn off.
  - The page is not trusted with any of this. `agent_start` takes the CLI, the model, the folder and `inherit` from
    `settings.yaml` as it is then, not from the page, and reports what it started so the page reads the output with
    the right protocol. Every line the page writes goes through `checked_line` (`agent.rs`): it must be a JSON object;
    for Codex only the methods the engine sends are passed (`initialize`, `initialized`, `mcpServerStatus/list`,
    `thread/start`, `thread/resume`, `thread/list`, `turn/start`, `turn/interrupt`, and responses), `thread/start` and
    `thread/resume` get `sandbox: read-only`, `approvalPolicy: never` and the model from the settings with
    `sandboxPolicy`, `cwd` and `config` removed, and `turn/start` loses any sandbox, approval or folder override; for
    Claude Code only user messages, responses (without `updatedPermissions`) and the `initialize` / `interrupt`
    control requests are passed.
  - `inherit: true` lets the CLI use the user's settings, skills, MCP servers and hooks; they run outside the
    sandbox with the user's own permissions.
- Unlike Kayoiji, writes to the folder are not forbidden: the folder is the user's chosen working folder (Kayoiji's
  holds the text pad's backups). Claude Code still asks in the window before editing a file, and Codex stays read-only.
- Output from a process that was replaced (New chat, another quick chat) is dropped: processes are numbered, and the
  app refuses a start or a stop sent before the last reset.

fm (`provider: fm`) is not an agent: it has no tools, reads no files and runs no commands, so there is nothing to
contain, and `directory` and `inherit` are not used.

- It is part of macOS 27 and later (`/usr/bin/fm`, called by that path: other tools are named `fm` too). On another
  OS, or a Mac without it, the chat says so instead of starting. Before the first use Apple's terms have to be agreed
  to once (`sudo fm license`); until then fm exits with 69, and the chat says what to run.
- Each message starts one `fm respond --model <model> --save-transcript <turn file>` (with
  `--resume <transcript>` once the conversation has one). The message goes through standard input (given a prompt argument as well, fm drops its input),
  and the answer is relayed to the window as text while it is written. What fm writes to standard error is shown only
  when it fails.
- The conversation continues through the transcript fm writes: one file per conversation in a folder of the app
  under the system's temporary folder. fm saves each turn to a file of its own, which replaces the conversation's
  transcript only when fm ended successfully by itself; what a failed or stopped turn saved is thrown away, so it is
  never continued from. A conversation's files are removed when it is over (New chat); all of them when a quick chat
  begins, when the window is closed and when the app quits.
- The page gives only the message. `agent_respond` refuses unless the settings say `provider: fm` at that moment and
  the conversation was begun with `agent_start` and not stopped since, takes the model from the settings, and names
  the files itself from the conversation's and the process's numbers. Nothing can be written to a running fm.
- Stop ends the process of the answer (it leads a process group of its own, like the agents). New chat starts
  another conversation with no transcript.
- An answer has no time limit, as with the agents; Stop ends one that hangs.

## Send to

The text typed in the launcher can be handed to something else: a web search, an AI chat on the web, Spotlight, a
script (`crates/flintkey-core/src/send.rs`). The text is typed first and where it goes is chosen afterwards; no
prefix or keyword is needed.

- When nothing matches what is typed (no command, app or calculation), the list shows the destinations of
  `send_to` instead, in their order. They are rows like any other: the arrow keys choose, Enter sends. Uses are not
  counted. A row's id is `send:`, its position, and a mark of its title and target: the list is shown before it is
  chosen from, and if the settings change in between, the app refuses to send rather than send to whatever stands at
  that position now.
- While something is typed, the menu of a row (⌘K, see [Controls](#controls)) offers them all, whatever matches.
- A destination with `modifier` can also be sent to at any time, with those keys and Enter, whatever the list shows.
  While the keys are held and something is typed, a line below the input says so (`⌃↵ Search Google`). The keys
  follow the rules of [the quick features' keys](#modifier-keys-of-the-quick-features), and must not overlap theirs.
- Without `send_to` in the file there are four: Search Google (`https://www.google.com/search?q={query}`), Send to
  ChatGPT (`https://chatgpt.com/?q={query}`), Send to Claude (`https://claude.ai/new?q={query}`) and Send to
  Spotlight. A file without the key gains it only when the list differs from these. The list is the same on every OS, so a
  shared file means the same everywhere; a machine leaves out what it does not have (Spotlight off macOS).
- `url`: `{query}` is replaced by the text, percent-encoded, and the address is opened like a `type: url` command.
  A web address shows its site's icon.
- `run`: `{query}` is replaced by the text, quoted as one argument for the shell, and the command is run like a
  `type: script` command (see [Parameters](#parameters) for the quoting). Where the text cannot be quoted (inside
  `$(…)` within double quotes, after a here-document, …) the destination still works, with the same warning a
  command file gets: in the Send to pane under the command, and from `check`. As for commands, nothing is reported
  once the shell has started, and a failure to start shows what could not be started.
- `spotlight: true`: the system is asked to show Spotlight's results for the text
  (`NSWorkspace.showSearchResults(forQueryString:)`), which it does in a Finder window. The Spotlight panel itself
  has no way to be opened with text.
- A destination needs `title` and exactly one of `url`, `run` and `spotlight: true`; `url` and `run` must contain
  `{query}`. Problems are reported at the destination's line.
- Saving edits the list table by table: a destination that did not change keeps its text and the comments around
  it. A list added to a file that had none is written with its items at the start of the line, where a new file
  indents them; both read the same.

## App search

On macOS and Windows, installed apps are searched along with the commands, without a command file for each
(`crates/flintkey-core/src/apps.rs`).

On macOS:

- An app is an `.app` bundle in `~/Applications`, `/Applications` or `/System/Applications`, or in a folder directly
  inside one of them (`Utilities`, the `… Apps.localized` folders browsers make for web apps), plus Finder. Bundles
  inside other bundles are not apps. When two folders have an app with the same name, the first in that order is
  used.
- Symlinks are followed, so an app built elsewhere can be made searchable by linking it into `~/Applications`.
- The folders are read each time the launcher is shown (a few milliseconds); Spotlight is not used.
- An app is matched by its file name as Finder shows it (`System Settings`, not a localized name such as
  `システム設定`).

On Windows:

- An app is an item of the shell's Apps folder (`shell:AppsFolder`), which holds the Start menu's desktop apps, Store
  apps, web apps and Steam games alike (`apps/desktop/src-tauri/src/shell_apps.rs`). The manuals, web pages and
  uninstallers that installers put there are left out, told by what they open and by name (`apps::from_shell`).
- An app is matched by the name the Start menu shows, which may be in the user's language (`メモ帳`), and by aliases:
  its program (`mstsc`) and the name of its Store package (`Notepad`). Aliases are not keywords, so an app never takes over a keyword of a command.
- An app is opened through its `shell:AppsFolder\…` path, which the shell resolves.
- A command whose `app:` is the name of an app, or an alias only one app has, opens that app the same way (Windows
  itself cannot start an app by its Start menu name). A program given by its full path starts too, but is not matched
  to an app: it shows no app icon and does not hide the app's row.
- The shell takes about half a second to list the folder, so it is asked only off the main thread, and a list is used
  for a minute before the next showing of the launcher (or change of a file) asks again. A newly installed app can be
  missing until then.

On both:

- An app has no keywords, so it ranks as a fuzzy title match (tier 6).
- Apps are not listed while the input is empty; only commands are.
- An app that a command opens without arguments (`app:` naming it or its path) is not listed separately, so it does
  not appear twice. A command that passes arguments does not hide the app.
- An app's id is `app:` followed by its path. Usage counts are kept by that id, like a command's.
- Rows for apps, and for `type: app` commands whose app is found, show the app's icon (see [Icons](#icons)).

Linux has no app search.

## Migrating from Alfred

```shell
flintkey import-alfred            # List the files to create and what was not converted (writes nothing)
flintkey import-alfred --write    # Write to commands/ in the configuration folder
flintkey import-alfred --from <Alfred.alfredpreferences>
```

Without `--from`, it reads `current` (the sync folder) from `~/Library/Application Support/Alfred/prefs.json`.
Workflow `info.plist` files are converted to JSON with `plutil` and then read, so this only works on macOS.

What is converted is a "one keyword or hotkey → one action" connection.

| Alfred | Flintkey |
|---|---|
| Keyword (including `a||b` aliases) | `keyword` (aliases as a list). The title is the Alfred title |
| The keyword's argument (required / optional) and `{query}` | A parameter named `query`, required or optional as in Alfred. `{query}` stays in the URL or terminal command and is filled by it |
| Hotkey | `hotkey`. If one keyword and one hotkey connect to the same action, they are merged into one command |
| Open URL | `type: url`. If a browser is specified, `type: script` with `open -b <bundle ID> <URL>` |
| Launch Apps / Files (one item) | `type: app` for an app (`.app`). For a folder or document, `type: script` with `open <path>` |
| Open File (folder) | `type: script` with `open <path>` |
| Run Script (zsh / bash / AppleScript / JavaScript), Run NSAppleScript | `type: script` that passes the script to the original interpreter (`/bin/zsh` etc.) as a here-document. A script set to take its input as an argument (`with input as argv`), with a keyword that takes one, gets the `query` parameter as its first argument (`/bin/zsh -s -- {query}`, `osascript - {query}`), however it reads it. A Run NSAppleScript handler `on alfred_script(q)` gets it as `q` |
| Terminal Command | `type: terminal` |
| Browse in Terminal | `type: terminal` with `cd <path>` |

- Commands other than URLs get `when.os: macos`. The workflow name is added as a tag.
- The id is made from the keyword (or the app name if there is none). It is lowercased, and `-2` is added on a collision.
  Workflows are processed in order of name, so the same Alfred configuration always gives the same ids.
- If a file with the same id already exists, it is not overwritten even if the contents differ (the list shows `exists`).
- Alfred's hotkeys also stay in Alfred. On macOS, registering a hotkey that another app uses succeeds
  (with Alfred still holding `ctrl+alt+cmd+c`, Flintkey's registration did not fail). The overlap cannot be detected, so
  the Alfred workflow needs to be disabled. Which app responds when both have the hotkey has not been checked.
- If a script touches `token`, `password`, `.env` and so on, the list shows a warning to check it before sharing it with Git.
- If a workflow has variables, a warning says that those variables are not passed to the script (variables are not migrated, since they may contain secrets).
- Converted scripts assume a shell that can read here-documents (zsh, bash).
  Flintkey passes `run` to the login shell (`$SHELL`), so with fish the here-document part does not work.
- Run NSAppleScript code is an `on alfred_script(q)` handler that Alfred calls, so a call to it is appended at the end.
- The "hide if frontmost" (toggle) option of Launch Apps / Files cannot be migrated. A warning is shown, and the command only brings the app to the front.

- `{query}` in a terminal command is quoted for where it stands (see [Parameters](#parameters)), so `grep "{query}"`
  keeps working.
- A hotkey cannot type a value, so a hotkey connected to an action that uses `{query}` is not converted, and is not
  merged into a keyword whose value is required.

Not converted (listed with the reason):

- `{query}` written into a script's text (`with input as {query}`): it would need quoting for each language. Scripts
  that read their argument (`$1`, `argv`) are converted only when Alfred passes the input as an argument and the
  keyword takes one.
- `{query}` with a trigger that takes no argument, and `{query}` in a path (Open File, Browse in Terminal) or in a URL
  opened in a chosen browser.
- Other placeholders (`{clipboard}`, `{date}`, `{var:name}`, …), which Flintkey has no equivalent of.
- One trigger that connects to several actions, or an action whose result is passed on to another.
- Output to the clipboard, and triggers such as Script Filter / List Filter / External Trigger.
- Alternative behavior when run with a modifier key held (a warning is shown, and only the behavior without a modifier is converted).
- Hotkeys that work only in specific apps (Related Apps). Flintkey's hotkeys work in every app.
- Disabled workflows.

## Plugins (planned)

Plugins will be external processes (any language, a crash does not stop the main app, works on Windows too).

- The manifest describes "a command that produces candidates" and "actions per candidate (chosen with modifier keys)".
- The candidate command returns a JSON array. The main app calls it once when the window is shown and keeps the result;
  filtering is done by the main app's search (starting a process on every key press would be slow).
- The development-starter feature (pick a project in `~/workspace` and open it in an editor or on GitHub) is
  shipped as one of these plugins, not as a built-in feature.

## Settings window

Opened from the tray menu (Settings…, or About Flintkey for the About pane), with ⌘, (Ctrl+, elsewhere) in the
launcher, with one of the launcher's [built-in commands](#built-in-commands-for-flintkey-itself), or at a command
with Edit Command…, or on a new command for an app, from a row's menu (see [Controls](#controls)). The panes are,
in order: General, Commands, one per quick feature (Quick translation, Quick chat), Send to, About. Everything it changes is
written
to the YAML files through `Store`, so hand-written comments and formatting survive (see "Saving"). A file can also be
edited as raw YAML in the same window; text that is not valid is refused and nothing is written.

On macOS the app normally stays out of the Dock and the app switcher. While the settings window is open it behaves
like a regular app (Dock icon, ⌘Tab), so the window can be found again and receives keyboard input. Closing it (the
close button or ⌘W) hides it and returns to the background mode.

The window is dark from the first paint: its background color is set in `tauri.conf.json`, and `settings.html` sets
it inline before any stylesheet loads.

### General

- Launcher hotkey, display (`cursor` / `primary`), background opacity and terminal app.
- Start at login: a checkbox that changes the OS login item at once (a LaunchAgent in `~/Library/LaunchAgents` on
  macOS, the `Run` registry key on Windows). It is not stored in `settings.yaml`. The checkbox shows whether
  that item exists; turning Flintkey off under System Settings > Login Items on macOS leaves the item in place, so
  the checkbox stays on.
  - The LaunchAgent (`Flintkey.plist`) sets `ProcessType` to `Interactive`. Without it launchd limits the CPU use
    and I/O of the job (`launchd.plist(5)`): measured on macOS 27, all its threads run at priority 20 where an
    ordinary process has 31, and on a busy machine the hotkey is answered seconds late, while a Flintkey started
    from Finder is not affected.
  - At startup Flintkey replaces a `Flintkey.plist` that is exactly what it used to write (no `ProcessType`) with
    the one it writes now, keeping the program path the file names. A file that differs from the old one anywhere
    else was changed by its owner and is left alone; turning the checkbox off and on writes a new one. launchd reads
    the file at the next login.
  - A `Flintkey.plist` that is a symbolic link is written where the link points, and not at all while the link's
    target is missing.
- Saving registers the hotkeys again at once; a hotkey that cannot be registered is shown as a problem.

### Quick translation, Quick chat

A pane for each quick feature (and one for `send_to`, see below): a switch, and under it the keys of `quick_translate` (the keys held with Enter,
languages, what to translate with, and, as that needs them, the model, the source of the API key or the script's
command) or `quick_chat` (the keys held with Enter, AI, model, folder,
`inherit` and, for Claude Code, `sandbox`).

- The keys held with Enter are chosen with one menu per modifier key: not held, either side, left or right. A line
  under them shows how the launcher will write the combination (`left ⌥ ⇧↵`). A warning appears while the two quick
  features overlap, or while no key is chosen.
- The folder has a Choose… button that opens the system's folder picker (`tauri-plugin-dialog`), starting at the
  folder in the field when it exists. A folder in the home directory is written from `~` with `/` between folders
  on every OS (`~/notes/work`), so the file works on another machine. The working folder of a script or terminal command has the same button.
- With fm chosen, the folder and `inherit` are not shown (fm has no use for them); their values are kept.
- The sandbox switch (`quick_chat.sandbox`) is shown only with Claude Code chosen; its value is kept for the others.
  While it is off a warning says that shell commands run outside the sandbox.

- These panes and General all edit `settings.yaml`, so they share one form and one Save
  (`apps/desktop/src/settings/state.svelte.ts`): Save on any of them saves what all of them changed, and Revert
  reverts all of them. With a form per pane, saving one would change the file under the others, whose saves would
  then be refused. While the file is edited as YAML on General, these panes show no fields.
- The fields are kept while a section is off, so turning it off and on again does not lose what was typed; they are
  saved only while it is on.
- The same rules as the file apply and every problem is listed at once. The source of the API key is a reference
  (`op://vault/item/field`, `env:NAME`); a key typed there is refused and not repeated.
- Choosing another AI, or another translator, moves a model that was at the old one's default to the new one's
  default.
- The API key's source and the script's command stay in the file when another translator is chosen, so coming back
  finds them. A key typed where its source belongs is refused whatever the translator, and its field stays shown
  until it is cleared.

### Send to

The destinations of `send_to`, each with its title, what it is (a web address, a command, or Spotlight on macOS),
the address or the command, and optional keys (the same menus as the quick features, with "no keys" allowed).

- Add, remove and move up or down; the launcher offers them in this order. Restore the defaults puts the four
  built-in ones back; with exactly those, saving leaves the key out of the file.
- The address and the command are both kept while editing, so switching between them does not lose what was typed;
  only the chosen one is saved.
- It edits `settings.yaml`, so it shares the form and the Save of General and the quick panes. Keys that would also
  start a quick feature or another destination are refused when saving.

### About

The app's icon and name, the two lines below, a one-line description, the repository (opened in the browser), and
Third-Party Licenses:

```
Version 0.22.0
(2026-12-03 10:20 JST)
```

The second line is when the binary was built, in the time zone of the machine showing it, to the minute. The build
script embeds the time as seconds since 1970 (`SOURCE_DATE_EPOCH` when set, otherwise the clock); release builds run
the script every time, development builds only when Cargo has another reason to, so theirs can be old. The zone is
the abbreviation in the system's time zone data (`tm_zone` of `localtime_r`) on macOS and Linux. The WebView's
`Intl` is not asked there: it only has the abbreviations its display language uses, so an English-language system in
Tokyo would get `GMT+9`. Windows has no abbreviations, so there the WebView's name is shown.

Third-Party Licenses (also in the tray menu and, on macOS, in the app menu after About) opens a page of About with
Flintkey's own MIT license followed by `THIRD-PARTY-NOTICES.txt`. Both texts are embedded in the binary when it is
built (`about.rs`), so they are the ones that ship with it.

### Hotkey picker

Used for the launcher hotkey and for command hotkeys.

- Modifier buttons (Control, Option/Alt, Shift, Command/Win) and a key menu, so every hotkey can be set with the mouse.
- Record: press the combination instead. It reads the physical key (`KeyboardEvent.code`), so Option or a non-US
  layout does not change the key. A hotkey that is already registered (by Flintkey or another app) never reaches the
  window, so it cannot be recorded; pick it with the buttons.
- While choosing, the hotkey is checked:
  - Error: it cannot be read, or it has no modifier (only F keys may be used alone).
  - Warning: another command or the launcher has it, or macOS uses it for one of its own shortcuts. The macOS
    shortcuts checked are Spotlight (⌘Space), Finder search (⌥⌘Space) and input source switching (⌃Space, ⌃⌥Space).
    They are read from `~/Library/Preferences/com.apple.symbolichotkeys.plist`; a shortcut missing from that file
    has its default and is enabled. The warning links to System Settings → Keyboard.
  - Whether Flintkey or macOS receives a hotkey that both have has not been checked.

### Commands

- Three panes: tags, the commands under the chosen tag, and the editor for the chosen command.
- The tag pane lists All, every tag in use with its number of commands, and Untagged (commands with no tag). A
  command with several tags is under each of them. When the chosen tag is no longer used, the pane goes back to All.
  New, while a tag is chosen, starts the command with that tag.
- The list holds every command file, for every OS, including broken files (which open as raw YAML so they can be
  fixed). The text filter matches title, id and keywords within the chosen tag.
- Each row has a checkbox that turns the command on or off (`enabled`) without opening it. Commands that are off are
  dimmed and marked "off". The form has the same switch.
- A form for the selected command. Every field of every action type is kept while editing, so switching the type
  does not lose what was typed; only the fields of the chosen type are saved.
- Form / YAML views. Switching to YAML shows exactly the text that saving the form would write; switching back reads
  the YAML into the form.
- New: the file name (id) defaults to the title in lowercase with hyphens. An id that is already taken is refused,
  so a new command never overwrites a file.
- Parameters (name, required, as typed), Help and Help command fields, and for a script what to do with its output. A parameter row with an empty name is not saved.
- Try runs the saved command once without counting it as a use, with nothing typed for its parameters (a required
  one stops it with a reason). Show in Finder reveals the file. Delete asks for a
  second click.

Protecting the files:

- A save sends the file text the window loaded. If the file changed since (an editor, `git pull`), the save is
  refused instead of putting the window's old values back. Revert / Reload loads the file again.
- If `settings.yaml` cannot be read, General opens it as YAML, and the form cannot be saved: the form would show the
  last settings that could be read, not what the file says.
- Switching from YAML to the form is refused while the YAML has unsaved edits, because the form cannot hold
  comments or layout typed there.
- Reloading when the window is shown again keeps unsaved edits.
- Saving keeps the file's permissions (a private file stays private).
- A command hotkey without a modifier is refused when saving, not only shown as an error.

Limitations:

- The window reloads when the files change on disk. Unsaved edits are kept, and a banner says the files changed;
  if the edited file was one of them, Save is refused and Revert loads it again.
- Renaming a command (its file) is not supported in the window.
