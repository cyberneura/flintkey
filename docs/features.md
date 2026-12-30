# What Flintkey can do

Flintkey is a keyboard launcher for macOS and Windows. Press the hotkey (`alt+space` by default), type a few
letters, and press Enter. This page shows what you can do with it.

![Typing a calculation, a command with a value, and a web search in the launcher](images/demo.gif)

- [Your commands are files you can share with Git](#your-commands-are-files-you-can-share-with-git)
- [Type a value after the keyword](#type-a-value-after-the-keyword)
- [Give a command its own hotkey](#give-a-command-its-own-hotkey)
- [Open apps and system settings without setting anything up](#open-apps-and-system-settings-without-setting-anything-up)
- [Calculate in the launcher](#calculate-in-the-launcher)
- [Send what you typed to Google, ChatGPT or Claude](#send-what-you-typed-to-google-chatgpt-or-claude)
- [Translate with Option+Enter](#translate-with-optionenter)
- [Ask Claude Code or Codex with Command+Enter](#ask-claude-code-or-codex-with-commandenter)
- [See mistakes in the settings at once](#see-mistakes-in-the-settings-at-once)
- [Let an AI agent edit your commands](#let-an-ai-agent-edit-your-commands)

## Your commands are files you can share with Git

![The launcher listing commands of different types: URLs, an app, scripts and a terminal command](images/launcher.png)

Each command is one small YAML file in `~/.config/flintkey/commands/`. Put the folder in a Git repository and you have
the same launcher on every machine. When a file changes (you edit it, or `git pull` brings a change), the launcher
uses the new version about a third of a second later. There is no import or reload step.

A command can open a URL, open an app, run a script in the background, or run something in a new terminal window.
Scripts can use secrets from 1Password (`op://...`): Flintkey reads them only when the command runs, so the files
never hold a password.

```yaml
title: Deploy blog
keyword: [deploy, blog]
hotkey: ctrl+alt+cmd+d
type: script
run: fab deploy
cwd: ~/workspace/blog
env:
  GITHUB_TOKEN: op://Private/GitHub/token
```

A script can hand back what it prints. `output: copy` puts it on the clipboard and `output: show` shows it in the
launcher when the script ends. With either, a script that fails shows its error instead of failing in silence.

```yaml
title: My IP address
keyword: ip
type: script
run: curl -s https://example.com/ip
output: copy
```

## Type a value after the keyword

![Typing "github flint" shows the help text of the GitHub command](images/parameters.png)

A command can take values typed after its keyword. With the command below, `github` opens the organization and
`github flintkey` opens that repository. While you type the keyword, the launcher shows which values are still
missing and a help line that you write. The help can also be the output of a command, such as a list of your
repositories.

```yaml
title: GitHub
keyword: github
params:
  - name: repo
type: url
url: https://github.com/cyberneura/{repo}
help: Opens a repository of cyberneura. Without a name, the organization.
```

Values are made safe for the place they go: encoded in a URL, quoted in a shell command.

## Give a command its own hotkey

Add `hotkey: ctrl+alt+cmd+d` to a command and the key runs it from any app, without opening the launcher. The
launcher shows the hotkey next to the command, so you can find it again when you forget it.

## Open apps and system settings without setting anything up

![Typing "bluetooth" finds the Bluetooth settings and Bluetooth File Exchange](images/app-search.png)

Installed apps are in the list with their icons, without writing a file for each. On macOS, System Settings and its
panes (Bluetooth, Network, VPN, Keyboard, Privacy & Security), locking the screen, the screen saver, restarting and
logging out are built in. On Windows, the Settings pages (Bluetooth, Network, Display, Sound and more) are.

Flintkey learns what you choose, so the commands you use often move up.

## Do more with a row: Command+K

Press Command+K (Ctrl+K on Windows) to see what else you can do with the selected row. For an app: show it in Finder,
copy its path, or start a command for it, to give it a keyword or a hotkey. For a command: edit it, or copy its URL. For
anything you typed: send it to Google, ChatGPT or another place, even when something matches. A right click opens the
same menu.

## Calculate in the launcher

![Typing "sqrt(2)*3 + 2^10" shows 1028.24264069](images/calculator.png)

Type a calculation (`2^10`, `sqrt(2)*3`, `sin(pi/4)`) and the answer is in the first row. Enter copies it.

Units convert the same way: `10 in to cm`, `72 F to C`, `5 km in mi`, `1 GiB to MB`. Lengths, weights, temperatures,
volumes, areas, speeds, data sizes and times work, without a network connection.

## Send what you typed to Google, ChatGPT or Claude

![When nothing matches "how to center a div", the list offers Search Google, Send to ChatGPT, Send to Claude and Send to Spotlight](images/send-to.png)

When nothing matches, the list offers to send the text somewhere: Google, ChatGPT, Claude or Spotlight. You type
first and choose where it goes afterwards, so there are no prefixes to remember. When something does match, Command+K
offers the same places. You can change the list to any web
address or shell command, and give a destination its own keys (for example, Shift+Enter always searches Google).

## Translate with Option+Enter

![Option+Enter translates "明日の会議は15時に変更になりました" to "Tomorrow's meeting has been moved to 3 p.m." with the pronunciation](images/quick-translate.png)

Type a sentence and press Option+Enter. Flintkey translates it between your two languages (Japanese and English by
default) and shows the English pronunciation, with a button to hear it. Enter copies the translation.

The translation is done by a tool you choose: Claude Code or Codex (the CLI you already use, no API key needed), the
model built into the Mac (`fm`, macOS 27 and later), the Anthropic API, or a script of your own. It is off until you
turn it on.

## Ask Claude Code or Codex with Command+Enter

Type a question and press Command+Enter. A chat window opens with Claude Code or Codex (or the model built into the
Mac), starting with what you typed. The agent already knows how Flintkey is configured, so you can ask "add a
command that opens our status page with the keyword `status`" and it walks you through it. It is off until you turn
it on.

## See mistakes in the settings at once

![A red band at the bottom of the launcher lists a hotkey used twice and a URL command without a URL](images/settings-problems.png)

When a file has a mistake (a hotkey used twice, a missing value, an unknown key), the launcher lists it in a band at
the bottom. Only that command is skipped; the others keep working.

The same list is available from the terminal, without starting the app:

```shell
/Applications/Flintkey.app/Contents/MacOS/flintkey-desktop check
```

```
/Users/me/.config/flintkey: 9 command files
commands/deploy-blog.yaml: hotkey `ctrl+alt+cmd+d` is already used by `build-blog`
commands/open-wiki.yaml: line 2, column 7: type `url` needs `url`
2 problems
```

## Update from the menu

Choose Check for Updates… in the menu bar icon's menu (the tray menu on Windows). When a new version is on GitHub
Releases, Flintkey asks before it downloads anything, then installs it and starts again. It never checks by itself.

## Let an AI agent edit your commands

The repository includes a skill that teaches AI coding agents (Claude Code, Codex, Cursor and others) how to write
Flintkey's files and check them. Ask your agent "add a Flintkey command that opens Jira" and it writes the file in
the format the app uses, so the Git diff stays small. See [Agent skill](../README.md#agent-skill).
