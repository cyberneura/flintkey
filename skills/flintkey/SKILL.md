---
name: flintkey
description: Read and write the configuration of Flintkey, a keyboard launcher - the command files in ~/.config/flintkey/commands, settings.yaml and icons.yaml - and check the result with the app's `check` command. Use when the user wants to add, change, disable, remove or look up a Flintkey command, keyword, parameter, help, hotkey, icon or setting, or mentions Flintkey or ~/.config/flintkey. Not for developing Flintkey itself.
---

# Editing Flintkey's configuration

Flintkey ( https://github.com/cyberneura/flintkey ) is a keyboard launcher. All of its configuration is plain YAML
files, so there is nothing to operate in the app: read and write the files below with your normal file tools.

**The running app applies a change about a third of a second after you save it.** There is no reload step, and no
chance to review before it takes effect. Read "What can go wrong" before writing.

## Where things are

```
~/.config/flintkey/            the same on every OS (%USERPROFILE%\.config\flintkey on Windows)
├── settings.yaml              optional; defaults apply without it
├── icons.yaml                 optional; named icons and tag icons
├── icons/                     optional; images that icon values name by relative path
└── commands/
    ├── open-github.yaml       one command per file; the file name without .yaml is the command's id
    └── deploy-blog.yaml
```

- If the environment variable `FLINTKEY_CONFIG_DIR` is set, that folder is used instead. `flintkey-desktop check`
  (below) prints the folder it read, which settles the question.
- The folder is often a Git checkout, or a symlink to one. Do not commit or push unless asked.
- Usage counts and cached icons live in `~/.local/state/flintkey/` (`%LOCALAPPDATA%\flintkey\` on Windows). That is
  the app's own state: leave it alone.

Only `*.yaml` files directly in `commands/` are commands. A `.yml` file, a file whose name starts with `.`, and
anything in a subfolder is ignored without a message, so a command saved under such a name never appears.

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
icon: blog.png
tags:
  - blog
when:
  os:
    - macos
    - linux
```

Keys of every command:

| Key | Required | Meaning |
|---|---|---|
| `title` | yes | The name shown in the list |
| `type` | yes | `url`, `app`, `script` or `terminal` |
| `enabled` | | `false` turns the command off without deleting the file: not listed, hotkey not registered. Default `true` |
| `keyword` | | A short word that ranks the command first when typed exactly. One string, or a list for aliases |
| `params` | | Values typed after the keyword. See "Parameters" |
| `help` | | Text shown below the launcher's input while the keyword is typed |
| `help_run` | | A shell command whose output is shown as help. See "Parameters" |
| `hotkey` | | A global shortcut that runs the command without opening the launcher |
| `pin` | | `true` lists the command first while the input is empty |
| `icon` | | See "Icons" |
| `tags` | | Labels for grouping in the settings window, and for tag icons. One string or a list. Not searched |
| `when.os` | | The OSes the command exists on: `macos`, `windows`, `linux`. One string or a list. All when omitted |

Keys per `type`. A key of another type is an error (`cwd` with `type: url`, for example):

| `type` | Keys | What running it does |
|---|---|---|
| `url` | `url` (required) | Opens the URL. It needs a scheme; custom ones such as `obsidian://` work |
| `app` | `app` (required), `args` | Opens an app by name or path. `args` is a list of strings |
| `script` | `run` (required), `cwd`, `env`, `output` | Runs `run` in the user's login shell (PowerShell on Windows). Without `output`, what it prints is discarded and a failure is not noticed. See "Script output" |
| `terminal` | `run` (required), `cwd` | Opens a terminal window and runs `run` in it. macOS and Windows only |

A leading `~/` in `cwd` and `app` is the home directory.

What makes a file invalid (the whole command is then missing from the launcher, and the app shows the reason):

- an unknown key, or a value of the wrong shape
- a missing `title` or `type`, or a missing required key of the type
- an empty `title`, `keyword`, `help`, `help_run`, `hotkey`, `icon`, `tags`, `url`, `app`, `run` or `cwd`
- a broken parameter rule (see "Parameters")
- the same word twice in `keyword` or in `tags`
- a `url` without a scheme, an unknown `type`, `output` or OS name
- an `env` name that is empty or contains `=`
- an empty file

One invalid file does not affect the other commands.

### Script output

`output` on a `script` command, from Flintkey 0.30.0 (an older app reports it as an unknown key):

- `output: show`: when the script ends, the launcher appears with what it printed; Enter copies it.
- `output: copy`: when it ends, its standard output is copied, without the newlines at its end. Print only the value.

With either, a script that exits with a status other than 0 shows its standard error, and one that runs longer than 10
minutes is stopped. What it leaves in the background is stopped when it ends, so leave `output` out of a command that
starts something that stays (a server, `open`-like tools that keep running). On Windows the result of `show` waits
until the user opens the launcher.

### Parameters

From Flintkey 0.14.0 (an older app reports `params`, `help` and `help_run` as unknown keys):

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

- Each item of `params` has `name` and, optionally, `required: true` (a command whose required value is missing does
  not run) and `raw: true` (see below; from Flintkey 0.15.0). Names use ASCII letters, digits, `-` and `_`.
- The keyword is matched ignoring case, as the whole input or followed by whitespace (`gh` and `gh x` match, `ghx`
  does not). Avoid a keyword that is another command's keyword plus a space and more: `git log` is listed first only
  when typed exactly; with values after it (`git log main`), the `git` command can come first and take `log main`.
  Values are taken only after the keyword as it is written (`gh-pr 12`, not `ghpr 12`).
- The text after the keyword is split at whitespace, one word per parameter in order; the last one takes the rest of
  the line, spaces included. Only the last value can contain a space.
- While the keyword is typed, the launcher shows the values still to type (`<name>` required, `[name]` optional).
  Enter with a required value missing does not run the command; it leaves the input ready for the value (the
  keyword and a space when the keyword was not typed in full).
- Write `{name}` where the value goes, in `url`, an `args` item, `run` or `cwd`. The app writes the value the way the
  place needs: percent-encoded in `url` (`/` kept after the host and encoded inside it), quoted in `run` for the
  quotes it stands in and for the shell that runs it (sh/bash/zsh or fish on macOS and Linux, PowerShell on Windows),
  so `echo {name}` and `echo "say {name}"` both work, and as typed in `args` and `cwd`.
- A missing optional value becomes nothing, not an empty argument: an `args` item made only of placeholders that got
  nothing is left out, and a `cwd` that ends up empty means no folder. Quotes written around it in `run` stay, so
  `"{name}"` gives an empty argument.
- `raw: true` puts the value in as typed: not quoted in `run`, not percent-encoded in `url`. To pass the rest of the
  line as separate arguments, make it the last parameter: `run: tool {args}` with `tool a b` runs `tool a b`.
  The shell also reads `;`, `*`, quotes and `$(…)` in such a value, and `check` does not warn about it.
- Only `{name}` of a declared parameter is replaced. `${name}` is shell syntax, `{}` and `{other}` stay as written,
  and in `run` a `{name}` escaped outside single quotes (`\{name}`, `` `{name} `` in PowerShell) stays as written too.
- In `run`, do not put `{name}` inside `$(…)` within double quotes, backquotes, `$'…'`, `$((…))`, a here-document
  (a here-string in PowerShell) or a comment, and keep quotes out of comments before it: the value is not quoted
  there and can run as a command. `check` warns about it (`warning: ` lines).
- Invalid: `params` without `keyword`; a parameter that no `{name}` uses; a name twice; a required parameter after an
  optional one; a `hotkey` on a command with a required parameter.
- `help_run` runs in the user's login shell while they type the keyword (at most once per opening of the launcher,
  stopped after 5 seconds), in the command's `cwd`, with its `env` minus 1Password references. Use a command that
  only prints, such as `tool --help`.

### Hotkeys

Modifiers and one key joined with `+`, in any case: `ctrl+alt+cmd+d`, `shift+cmd+f5`.

- Modifiers: `ctrl`, `alt`, `shift`, `cmd` (the Windows key on Windows).
- Keys: letters, digits, `space`, `enter`, `tab`, `escape`, `f1` to `f24` (macOS can register only up to `f20`),
  `up` `down` `left` `right`, and symbols by name (`comma`, `slash`, `quote`, ...).
- A command's hotkey needs a modifier, unless the key is an F key.
- The launcher's own hotkey is `hotkey` in `settings.yaml` (`alt+space` when not set). A command that asks for the
  same combination does not get it.
- When two commands ask for the same combination, the one whose id sorts first gets it. Spelling does not matter:
  `Ctrl+Alt+C` and `ctrl+alt+KeyC` are the same.

Before giving a command a hotkey, look at the ones in use: `grep -rn '^hotkey:' ~/.config/flintkey/commands
~/.config/flintkey/settings.yaml`.

### Secrets

An `env` value of a `script` command may be a 1Password reference, `op://<vault>/<item>/<field>`. Flintkey resolves
it with the 1Password CLI at the moment the command runs.

Write only the reference. Never write a secret's value into a command file, and do not resolve references yourself.

## settings.yaml

```yaml
hotkey: alt+space
window:
  display: cursor
  opacity: 95
terminal:
  app: terminal
```

| Key | Default | Values |
|---|---|---|
| `hotkey` | `alt+space` | The shortcut that opens the launcher |
| `window.display` | `cursor` | `cursor` (the screen with the mouse pointer) or `primary` |
| `window.opacity` | `95` | Opacity of the launcher background in percent, `30` to `100` |
| `terminal.app` | the OS's own | What `type: terminal` opens: `terminal` or `astragal` (macOS), `windows-terminal` (Windows) |
| `quick_translate.modifier` | `alt` | The keys held with Enter in the launcher to translate: one or more of `alt`, `ctrl`, `shift`, `meta` joined with `+` (`shift+meta`; `option`, `cmd` also read), each optionally the left or right key of its pair (`right-alt`, `ctrl+left-shift`). Exactly these keys must be down |
| `quick_translate.languages` | `[ja, en]` | Exactly two different languages, codes (`ja`, `en`, `fr`, …) or names |
| `quick_translate.provider` | `anthropic` when `api_key` is written, else `claude` | What translates: `anthropic` (the Anthropic API; needs `api_key`), `claude` (Claude Code) or `codex` (Codex) with the account the CLI is signed in to, `fm` (Apple Foundation Models, macOS 27 and later, after `sudo fm license`), or `script` (needs `run`) |
| `quick_translate.model` | `claude-haiku-5-5` (anthropic, claude) / `gpt-6.2-sol` (codex) / `system` (fm) | The provider's model name; not empty. Not used by `script` |
| `quick_translate.api_key` | none | `op://vault/item/field` (1Password reference, at least those three parts) or `env:NAME`. Only `anthropic` needs it. A literal key is an error with any provider |
| `quick_translate.run` | none | For `script`: a shell command that reads the text on standard input and prints the translation (plain text, or JSON with `translation` and optionally `source_language`, `target_language`, `pronunciation`). The two languages are in `FLINTKEY_FIRST_LANGUAGE` / `FLINTKEY_SECOND_LANGUAGE`. It has 60 seconds |
| `quick_chat.modifier` | `meta` | The keys held with Enter in the launcher to open a chat with the typed text, written like `quick_translate.modifier`. When both sections are written the two must not overlap: no way of holding the keys may fit both (`alt` and `right-alt` overlap; `left-alt` and `right-alt`, or `alt` and `alt+shift`, do not) |
| `quick_chat.provider` | `claude` | `claude` (Claude Code), `codex` (Codex) or `fm` (Apple Foundation Models, the model on the Mac). `claude` and `codex` need their CLI installed and signed in; `fm` is part of macOS 27 and later and needs Apple's terms agreed to once (`sudo fm license`). On Windows only `codex` starts (Claude Code's sandbox is not available there) |
| `quick_chat.model` | `claude-sonnet-5-5` / `gpt-6.2-sol` / `system` (by provider) | The CLI's model name; not empty |
| `quick_chat.directory` | `chat` in Flintkey's state folder | Where the agent runs: an absolute path or `~/…`; must already exist. Not used by `fm` |
| `quick_chat.inherit` | `false` | `true` lets the CLI load the user's own settings, skills, MCP servers and hooks. Not used by `fm` |
| `quick_chat.sandbox` | `true` | `false` runs Claude Code's shell commands outside its sandbox, with the user's own permissions. Commands other than reading ones still ask in the chat window first, except, with `inherit: true`, those the user's own permission rules allow. Only used by `claude`; Codex always stays in its read-only sandbox |
| `send_to` | Search Google, Send to ChatGPT, Send to Claude, Send to Spotlight | A list of where the typed text can be sent. The launcher offers them when nothing matches what is typed, and in a row's menu (⌘K, Ctrl+K elsewhere). `send_to: []` offers nothing; writing the key replaces the defaults, so repeat the ones to keep |
| `send_to[].title` | none: required | The row's title |
| `send_to[].url` | | A web address with `{query}` where the text goes (percent-encoded) |
| `send_to[].run` | | A shell command with `{query}` (quoted as one argument) |
| `send_to[].spotlight` | | `true`: Spotlight's results in Finder (macOS only; left out elsewhere). Each destination has exactly one of `url`, `run`, `spotlight: true` |
| `send_to[].modifier` | none | Keys that send to it with Enter at any time, written like `quick_translate.modifier`; must not overlap the quick features' keys or an earlier destination's |

Every key is optional; `quick_translate` (quick translation, off when absent) needs no key: `quick_translate: {}`
translates with Claude Code. `quick_chat` is off when absent; `quick_chat: {}` turns it on with the defaults. The settings window edits both
sections too; turning one off there removes the section and its values from the file. Leave `inherit` off unless the
user asks for it: with `inherit: true` the agent can use the user's MCP servers and hooks, which run outside its
sandbox. Leave `sandbox` on unless the user asks to turn it off. With `inherit` off, Claude Code runs in its `default` permission mode: it reads files and runs some read-only
commands without asking, asks in the chat window before editing files or running other commands, and its shell
commands run in the OS sandbox unless `sandbox: false`; Codex can only answer (no commands, no file reads). Never write an API key into the file: ask the user for their 1Password reference. An unknown key is an
error. While `settings.yaml` is invalid the running app keeps the last
settings it could read.

## Icons

Each row shows the first of these that loads: the command's `icon`, then the site's favicon (`type: url`) or the
app's icon (`type: app`), then the icon of the command's first tag that has one, then a built-in icon for the type.
So most commands need no `icon` at all.

An icon value, in a command's `icon` or for a tag in `icons.yaml`, is one of:

| Written as | Meaning |
|---|---|
| `https://...` or `http://...` | An image on the web |
| `/full/path.png`, `~/path.png` | A file anywhere |
| a name defined in `icons.yaml` | That icon. A name is looked up before a path |
| anything else (`work.png`, `sites/docs.svg`) | A file in `~/.config/flintkey/icons/`. `..` is refused |

`icons.yaml`:

```yaml
icons:
  - name: work
    path: work/briefcase.svg
  - name: wiki
    url: https://wiki.example.com/logo.png
tags:
  work: work
  web: globe.png
```

Each entry of `icons` needs a `name` and exactly one of `path` (a path as above, not another name) and `url`. `tags`
maps a tag to an icon value. Images may be PNG, JPEG, GIF, WebP, ICO, BMP or SVG, up to 2 MB.

## How to write the files

The folder is meant to be shared with Git, and the app itself changes only the lines whose meaning changed. Do the
same, so that your edit is the only thing in the diff.

**Changing a file:** edit the lines that need to change. Keep the comments, the blank lines, the quoting and the
order of the keys. Do not reformat or rewrite the file.

**Creating a file:** use the format the app writes: UTF-8, 2 spaces of indentation, LF line ends, a newline at the
end, list items indented under their key, and the keys in this order, leaving out those that are not needed:

`title`, `enabled`, `keyword`, `params`, `hotkey`, `type`, then the keys of the type (`url` | `app`, `args` | `run`,
`cwd`, `env`, `output`), `help`, `help_run`, `pin`, `icon`, `tags`, `when`

- Write each item of `params` as `- name: x`, with `required: true` and then `raw: true` under it only when set. Write a
  multi-line `help` as a block (`help: |`).
- Write `enabled` only as `enabled: false`, and `pin` only as `pin: true`.
- Write a single keyword as a string (`keyword: deploy`) and several as a list.
- Name the file after what the command does, in lower case with hyphens (`open-github.yaml`). An id may not start
  with `.` or contain `/`, `\` or `:`.
- No key stores a position in the list. The launcher ranks by keyword, match, `pin` (while the input is empty) and
  use.
- A keyword is also found without its spaces and symbols (`gitlog`, `git log` and `git_log` find `git-log`; from
  Flintkey 0.25.2), below a keyword typed exactly and below a command taking the rest as values (`g mail` is `g`
  with `mail` before `gmail`). So two keywords that differ only in spaces or symbols (`c` and `c++`) are listed
  together for either input. An alias for another spelling is only needed to type values after it.

**Removing a command:** delete its file, or set `enabled: false` to keep it for later.

Values are read as YAML 1.2, so `title: no` and `keyword: on` are strings and need no quotes.

## Check what you wrote

The app shows problems in a band at the bottom of the launcher, which you cannot see. Ask the app's binary instead:

```shell
/Applications/Flintkey.app/Contents/MacOS/flintkey-desktop check
```

```
/Users/me/.config/flintkey: 41 command files
commands/deploy-blog.yaml: hotkey `ctrl+alt+cmd+d` is already used by `build-blog`
settings.yaml: line 3, column 12: unknown display `left` (expected one of: cursor, primary)
commands/open-wiki.yaml: line 2, column 7: type `url` needs `url`
3 problems
```

- The first line is the folder that was read and the number of command files found in it. If your new file is not
  counted, it has a name that is ignored. A folder that does not exist is reported as such.
- Then one line per problem, exactly as the app words it, then `warning: ` lines, and the count, or `no problems`
  (with `, N warnings` when there are any). Fix warnings too unless the user wants it that way.
- Exit status `0`: no problems (warnings do not count). `1`: problems. `2`: nothing was checked (an unknown command,
  for example).
- It checks `settings.yaml`, `icons.yaml` and `commands/*.yaml`. It writes nothing, runs no command, does not ask
  1Password for anything, and does not start the app or show its window, whether or not Flintkey is running.
- Run the binary inside the app bundle directly. `open -a Flintkey --args check` returns no output.
- **`check` exists from Flintkey 0.13.0.** An older binary takes any argument as a normal start: it shows the
  launcher over whatever the user is doing and, if Flintkey was not running, never returns. So read the version
  without running the binary first, and skip the check if it is older:
  `defaults read /Applications/Flintkey.app/Contents/Info CFBundleShortVersionString`
- From 0.13.0, `flintkey-desktop --help` lists what the binary accepts. `check` must be the only argument; with
  anything else, or with a word the binary does not know, it refuses with exit status `2` instead of starting the
  app.
- On Windows the binary is `flintkey-desktop.exe` in the folder Flintkey was installed to. `check` there has not
  been tried on a real machine; the output may only arrive when it is captured or redirected.

What `check` cannot tell you:

- Whether the OS accepts a hotkey: another application may already use it, or the key cannot be registered on
  this OS. Only the running app finds that out, when it registers it.
- Whether an icon's image exists and loads.
- Whether a hotkey is one macOS uses itself (`cmd+space` for Spotlight, `ctrl+space` for input sources). Avoid them.
- Whether the command does what was meant: that the app, the folder in `cwd` or the 1Password item exists.
- Hotkeys of commands that are disabled or are for another OS. The app does not look at those either, so a clash
  only shows once the command is enabled, or on the other machine.

Fix what it reports and run it again until it prints `no problems`. If the binary is not there, the files are still
the whole configuration: reread what you wrote against the rules above, and tell the user it was not checked.

## What can go wrong

- **A change is live at once.** A hotkey you add starts working, in every application, a moment after you save.
  Choose a combination with at least two modifiers, and never one the user did not ask for.
- **Changing `hotkey` in `settings.yaml` changes how the launcher is opened.** Do that only when asked, and say what
  the new one is.
- **`script` and `terminal` commands run later, when the user picks them**, with the user's own rights. Show the user
  exactly what you put in `run`, `cwd` and `env`. Do not add a command that was not asked for.
- **`help_run` runs as soon as the keyword is typed**, before anything is chosen. Never put anything there that
  changes something.
- **Do not run commands to try them.** Nothing here needs it, and the core's developer tool (`flintkey run <id>`)
  really runs the command and can ask to unlock 1Password. `check` is the way to verify.
- **Do not put the same hotkey on two commands** expecting the second to replace the first: the first id keeps it,
  and the other is reported as a problem.
- **An input that is a calculation (`1+2`, `sqrt(2)`, `5!`) or a unit conversion (`10 in to cm`) is answered by the built-in calculator** in the first
  row, above the commands it matches. Only a command whose keyword is exactly the input stays above it. Do not name a
  command file `calc:result`: that turns the calculator off.
- On macOS, installed apps, System Settings and its panes, the screen saver, locking, restarting and logging out are
  already in the launcher without any file. On Windows, so are installed apps (desktop and Store), Settings and its
  pages. Add a command for an app only to give it a keyword, a hotkey or arguments.
- On Windows, `app` is an app's name as the Start menu shows it (which can be in the user's language), a program
  (`notepad`, `C:\Tools\app.exe`) or `shell:AppsFolder\<id>`, with the id from `Get-StartApps` in PowerShell. With
  `args` it has to be a program. A page of Settings is a `url` such as `ms-settings:bluetooth`.
- Flintkey's own settings are in the launcher without any file, on every OS: Flintkey Settings (`flintkey`,
  `config`), Flintkey Commands (`commands`), Add New Command… (`new command`, `add command`, optionally followed by
  the title or a web address for the new command), Quick Translation Settings, Quick Chat Settings, Send To Settings
  (`destinations`), About Flintkey and Open Flintkey Config Folder (`config folder`). Do not name a command file
  `flintkey:<something>` or `send:<something>`, and expect a command whose keyword is one of those to share the
  first rows with them.
- To send typed text somewhere (a search, a chat, a script), add a destination to `send_to` rather than a command
  with a keyword, unless the user asks for a keyword: the user types first and chooses the destination afterwards.
  The built-in destinations, to repeat when writing the key:

  ```yaml
  send_to:
    - title: Search Google
      url: https://www.google.com/search?q={query}
    - title: Send to ChatGPT
      url: https://chatgpt.com/?q={query}
    - title: Send to Claude
      url: https://claude.ai/new?q={query}
    - title: Send to Spotlight
      spotlight: true
  ```

After writing, tell the user which files you created or changed, what each command runs, and what `check` printed.

## For work on Flintkey itself

The source is the reference when this text and the app disagree: `crates/flintkey-core/src/command.rs` (command
files), `params.rs` (how values are put into the action), `settings.rs`, `icon.rs`, `store.rs` (which files are
read) and `document.rs` (the format of new files); and
in `apps/desktop/src-tauri/src/`, `hotkeys.rs` (hotkey rules), `watch.rs` (what a change is) and `cli.rs` (`check`).
The specification is `docs/design.md`.
