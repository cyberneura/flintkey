# Flintkey

A keyboard launcher. Its settings live in files, so they can be shared across machines with Git.

Website: https://www.cyberneura.com/app/flintkey

Supported OSes are macOS (primary) and Windows.

![Typing a calculation, a command with a value, and a web search in the launcher](docs/images/demo.gif)

## What it can do

It stays in the menu bar (the system tray on Windows) and opens an input window with a hotkey (`alt+space` by default).
**[See every feature with screenshots →](docs/features.md)**

- **Commands are files.** One YAML file per command, so the folder can be shared across machines with Git. Changes
  (an editor, `git pull`) take effect immediately. A command opens a URL or an app, or runs a script or a terminal
  command, and can have its own global hotkey.
- **Values after the keyword.** `github flintkey` opens that repository; the launcher shows what is still to type and
  a help line you write.
- **Apps and system settings, built in.** Installed apps are listed with their icons. On macOS, System Settings panes,
  locking the screen, restarting and more; on Windows, the Settings pages.
- **Calculator.** `2^10`, `sqrt(2)*3`, `sin(pi/4)` are answered in the first row, and so are units
  (`10 in to cm`, `72 F to C`); Enter copies the result.
- **Send it somewhere.** When nothing matches, send the text to Google, ChatGPT, Claude or Spotlight, or to any web
  address or shell command you add. No prefixes: type first, choose afterwards.
- **Quick translate (Option+Enter).** Translates between two languages with the English pronunciation, using
  Claude Code, Codex, the model on the Mac (`fm`), the Anthropic API or your own script.
- **Quick chat (Command+Enter).** Opens a chat with Claude Code, Codex or the model on the Mac, starting with the typed
  text. The agent knows Flintkey's configuration, so it can help you add a command.
- **Mistakes are shown at once.** Problems in the settings are listed at the bottom of the launcher, and
  `flintkey-desktop check` lists them from the terminal.

Settings can also be edited in the settings window. Check for Updates… in the menu bar icon's menu installs a new
version from GitHub Releases (it never checks by itself). There is no plugin support yet.
The design is in [docs/design.md](docs/design.md).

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
| `docs` | Feature guide with screenshots (`features.md`), design (`design.md`) |
| `skills` | The skill for AI coding agents that edit the settings |
| `spikes` | Experiments behind design decisions (YAML editing, UI engine comparison). Not part of the product |

## License

MIT. See [LICENSE](LICENSE). The licenses of the bundled libraries are in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt),
also shown in the app under Settings > About > Third-Party Licenses.
