# Flintkey

A keyboard launcher. Its settings live in files, so they can be shared across machines with Git. The same settings are planned to be editable from a UI as well.

Website: https://www.cyberneura.com/app/flintkey

Supported OSes are macOS (primary) and Windows. The design is in [docs/design.md](docs/design.md).

It stays in the menu bar (the system tray on Windows) and opens an input window with a hotkey (`alt+space` by default).
Settings can be edited in the settings window (tray menu → Settings…, ⌘, in the launcher, or right-click a command in the launcher → Edit Command…) or directly as YAML files.
Changes to the files (an editor, `git pull`) take effect immediately.
Installed apps can be searched and opened too, with their icons, without writing a command for each (on Windows, desktop and Store apps alike).
On macOS, System Settings (and panes such as Bluetooth, Network, VPN, Keyboard and Privacy & Security), the screen saver, locking the screen, restarting, logging out and Launchpad are built in as well. On Windows, Settings and its pages (Bluetooth, Network, Display, Sound and more) are.
Flintkey's own settings are in the launcher too, on every OS: `config` opens the settings window, and `add command Team Wiki` (or `add command https://example.com/wiki`) starts a new command with that title or URL.
A calculation typed in the launcher (`2^10`, `sqrt(2)*3`, `sin(pi/4)`) is answered in the first row; Enter copies the result.
With `quick_translate` in `settings.yaml`, Option+Enter (configurable) translates the typed text between two languages, with the English pronunciation and a button to hear it. The translator is your choice: Claude Code or Codex (your installed CLI, no API key), the model on the Mac (`fm`), the Anthropic API, or a shell script of your own.
With `quick_chat`, Command+Enter (configurable) opens a chat with Claude Code or Codex (your installed CLI) in a folder you choose, or with the model on the Mac (`fm`, Apple Foundation Models, macOS 27 and later), starting with the typed text. Claude Code and Codex start knowing Flintkey's configuration, so you can ask them how something is set up or to add a launcher item, and they walk you through it.
The keys held with Enter can be several modifier keys, and the left or the right key of a pair (`shift+meta`, `right-alt`).
Both can be turned on in the settings window too.
When nothing matches what you typed, the list offers to send the text somewhere instead: Search Google, Send to ChatGPT, Send to Claude, Send to Spotlight. The list is yours to change (`send_to`: any web address or shell command), and a destination can have keys of its own that send to it with Enter. No prefixes: type first, choose where it goes afterwards.
Rows show the command's own icon, the site's favicon or app's icon, the tag's icon, or a default icon for the type.
There is no plugin support yet.

## Installing

macOS, with [Homebrew](https://brew.sh):

```shell
brew install --cask cyberneura/tap/flintkey
```

Windows: download the installer (`Flintkey_<version>_x64-setup.exe`) from
[Releases](https://github.com/cyberneura/flintkey/releases). It is not signed, so SmartScreen asks before running it.
The launcher, app search and the Settings pages have been used on a real Windows machine; scripts, terminals and the
released installer have not.

## Example settings

`~/.config/flintkey/commands/deploy-blog.yaml`:

```yaml
title: Deploy blog
keyword: [deploy, blog]                     # can have aliases
hotkey: ctrl+alt+cmd+d                      # runs directly without opening the window
type: script
run: fab deploy
cwd: ~/workspace/blog
env:
  GITHUB_TOKEN: op://Private/GitHub/token   # resolved with the 1Password CLI at run time
icon: blog.png                              # from ~/.config/flintkey/icons/; a URL or full path also works
tags: [personal]                            # for grouping in the settings UI
```

One command per file. `type` is `url` / `app` / `script` / `terminal`.

A command can take values typed after its keyword. `~/.config/flintkey/commands/github.yaml`:

```yaml
title: GitHub
keyword: github
params:
  - name: repo                              # add `required: true` to refuse running without it
type: url
url: https://github.com/example/{repo}      # `github` opens example, `github flintkey` the repository
help: Opens a repository of example.        # shown below the input while `github` is typed
help_run: gh repo list example --limit 20   # its output is shown as help too
```

While `github` is typed, the launcher shows `github [repo]` faintly in the input.

## Checking the settings

The app shows problems in the settings at the bottom of the launcher. The same list is available from the command
line, without starting the app or showing a window:

```shell
/Applications/Flintkey.app/Contents/MacOS/flintkey-desktop check
```

```
/Users/me/.config/flintkey: 41 command files
commands/deploy-blog.yaml: hotkey `ctrl+alt+cmd+d` is already used by `build-blog`
settings.yaml: line 3, column 12: unknown display `left` (expected one of: cursor, primary)
2 problems
```

The exit status is `0` when there are no problems and `1` when there are. It only reads: it writes nothing and runs
no command. `--help` describes it. On Windows the binary is `flintkey-desktop.exe` in the
install folder; `check` has not been tried there on a real machine.

## Agent skill

The repository ships a skill that teaches an AI coding agent how to read and write these files: where they are,
what a command file may contain, the format to write so that Git diffs stay small, how to check the result with
`check`, and what to be careful about (a saved change is live at once, and a hotkey works in every application).

| Skill | What it covers |
|---|---|
| [`flintkey`](skills/flintkey/SKILL.md) | Command files, `settings.yaml`, `icons.yaml`, and checking them |

It is a plain `skills/<name>/SKILL.md` directory, so any tool that reads that layout can install it. With
`npx skills` (Claude Code, Codex, Cursor, OpenCode, …):

```shell
npx skills add cyberneura/flintkey --list               # see what the repository offers
npx skills add cyberneura/flintkey --skill flintkey     # into ./<agent>/skills (this project)
npx skills add cyberneura/flintkey --skill flintkey -g  # into ~/<agent>/skills (all projects)
```

Installing the skill does not install Flintkey; see [Installing](#installing) for that.

## Development

```shell
cargo test --workspace                                    # Rust unit tests
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all

cd apps/desktop
pnpm install
pnpm test                                                 # unit tests for the page
pnpm check                                                # type check
pnpm tauri dev                                            # start the app
```

`FLINTKEY_CONFIG_DIR` and `FLINTKEY_STATE_DIR` point the app at other folders, so it does not touch your real settings.

### Installing locally (macOS)

```shell
pnpm -C apps/desktop local-deploy
```

Builds the `.app`, signs it with a Developer ID, has Apple notarize it, staples the ticket and puts it in `/Applications`
(this needs a Developer ID certificate and a `cyberneura-notary` profile in the Keychain).
A running Flintkey is not stopped, so quit it from the menu bar and open it again.

If you use [j-menu](https://github.com/cyberneura/j-menu), the `j` menu has Tauri dev and Local deploy.

### Releasing

Raise the version in both `Cargo.toml` (`[workspace.package]`) and `apps/desktop/package.json`, and merge it into
`main`. `.github/workflows/release.yml` sees a version that has not been released, runs the tests on macOS and
Windows, builds a signed and notarized universal dmg and an NSIS installer, and publishes them as one release.
The Homebrew tap picks the new version up within the hour.

After adding or upgrading dependencies, run `scripts/generate-third-party-notices.sh` (needs `cargo install
cargo-about --locked --features cli`) and commit `THIRD-PARTY-NOTICES.txt`; a test fails when a direct dependency is
missing from it.

### Trying it from the command line

```shell
cargo run -p flintkey-core --example flintkey -- list [query]   # ranked list, plus files that are broken
cargo run -p flintkey-core --example flintkey -- plan <id> [value ...]   # what running it would do
cargo run -p flintkey-core --example flintkey -- run <id> [value ...]    # run it, with values for its parameters
cargo run -p flintkey-core --example flintkey -- import-alfred  # list the commands that would be made from Alfred workflows
cargo run -p flintkey-core --example flintkey -- import-alfred --write   # actually write them
```

Hotkeys moved over from Alfred stay assigned in Alfred too. On macOS, a hotkey that Alfred already uses can still be
registered without an error (Flintkey cannot detect the overlap). Disable the Alfred workflows around the time you run
`--write`.

## Folders

| Folder | Contents |
|---|---|
| `crates/flintkey-core` | Core that does not depend on a rendering engine |
| `apps/desktop` | Desktop app (Tauri 2 + Svelte 5 + Tailwind 4) |
| `docs` | Design |
| `skills` | The skill for AI coding agents that edit the settings |
| `spikes` | Experiments behind design decisions (YAML editing, UI engine comparison). Not part of the product |

## License

MIT. See [LICENSE](LICENSE). The licenses of the bundled libraries are in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
