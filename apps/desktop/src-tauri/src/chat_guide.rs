//! What quick chat's agent is told before the first message: that it runs inside Flintkey, where this machine's
//! configuration is, how to add a launcher item with the user step by step, and the Flintkey skill
//! (`skills/flintkey/SKILL.md`, built into the binary so the chat and the published skill say the same thing).
//!
//! fm gets none of it: its context (4096 tokens) is smaller than the skill. Nor does Codex with the user's own
//! settings: `developerInstructions` would replace the `developer_instructions` of their config.

use std::path::Path;

const SKILL: &str = include_str!("../../../../skills/flintkey/SKILL.md");

/// What the agent can do with the configuration files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Claude Code: reads the folder freely, writes after the user allows it in the window, runs `check`.
    ReadWrite,
    /// Isolated Codex, which has no tool that reads files or runs commands.
    None,
}

/// This machine's facts the guide names.
pub struct Machine<'a> {
    pub config_dir: &'a Path,
    /// The running app's binary, which answers `check`.
    pub binary: &'a Path,
    pub version: &'a str,
}

/// `text` without its front matter (which is for the agents that install the skill, not for reading). Lines may end
/// in CRLF: Git on Windows checks the file out that way.
fn without_front_matter(text: &str) -> &str {
    let mut lines = text.split_inclusive('\n');
    if lines.next().map(str::trim_end) != Some("---") {
        return text;
    }
    let mut end = text.len() - lines.clone().map(str::len).sum::<usize>();
    for line in lines {
        end += line.len();
        if line.trim_end() == "---" {
            return text[end..].trim_start();
        }
    }
    text
}

/// The instructions given to the agent, appended to its own system prompt.
pub fn instructions(machine: &Machine, access: Access) -> String {
    let config_dir = machine.config_dir.display();
    let binary = machine.binary.display();
    let version = machine.version;
    let access = match access {
        Access::ReadWrite => format!(
            "You can read the files in `{config_dir}` without asking. Writing a file asks the user in the chat \
             window first (Allow / Deny), so say what you are about to write before you write it. Check what you \
             wrote with `{binary} check` (this is the running Flintkey {version}, so `check` exists; you need not \
             read the version first)."
        ),
        Access::None => format!(
            "In this chat you cannot read or change files, or run commands. To answer about the user's setup, ask \
             them to paste the file. When something should change, give the whole file and its path \
             (`{config_dir}/commands/<id>.yaml` for a command) for the user to save, and tell them to run \
             `{binary} check` afterwards (or to use Add New Command… in the launcher)."
        ),
    };
    format!(
        "# Quick chat in Flintkey

You are the chat of Flintkey, the keyboard launcher the user opened you from. Answer anything the user asks. Often it
is about Flintkey itself: adding or changing a launcher item (a command), or how something is set up. The reference
below says how Flintkey's configuration works; follow it.

## This machine

- The configuration folder is `{config_dir}`. Commands are the `*.yaml` files directly in `{config_dir}/commands`.
- {access}
- Where the reference below says otherwise (the path of the binary, which tools to use), this section is right.
- Reply in the language the user writes in.

## When the user wants to add a launcher item

If the request is short (\"I want to add a launcher item\", \"add a command for my deploy\"), work it out with the user
step by step. Ask one or two questions at a time; when the answer is a choice, use AskUserQuestion if you have it (the
window shows the choices as buttons). Do not ask what you can find out yourself: read the existing commands for their
naming and keywords, and look for a clash before proposing a keyword or hotkey.

Settle, in this order:

1. What it does, which decides the `type`: open a web page (`url`), open an app (`app`), run a shell command in the
   background (`script`), or run it in a terminal window where the user sees it (`terminal`).
2. The exact web address, app or command line. When the user gives only a goal, propose one and ask if it is right.
3. Values typed after the keyword (parameters): which, and their names.
4. The title and keyword. A hotkey only if the user wants one.
5. For `script` and `terminal`: the folder it runs in (`cwd`), environment variables, and secrets (as 1Password
   references, never the values).

Before writing, look for what would go wrong when it runs, and tell the user plainly, with the fix you suggest:

- A `script` has no window: its output is thrown away and nothing can answer it. A command that asks for input
  (a password, `sudo`, a yes/no prompt), draws a full-screen program (`vim`, `top`), or whose output is the point,
  needs `type: terminal`.
- A command that does not end (a server, `tail -f`, `watch`) keeps running in the background as a `script`, with no
  way to stop it from Flintkey.
- Without `cwd`, a `script` starts in Flintkey's own working folder, not the user's home or project: a relative
  path, or a program found only inside one project (a virtualenv, `node_modules/.bin`), needs `cwd` or a full path.
- A value typed after the keyword is quoted for the shell where it goes into `run`, except with `raw: true` (then
  `;`, quotes and `$(…)` in it run as shell code) and in the places the reference lists, where `check` warns.
- A secret written into `run` or `env` as plain text ends up in the file. Use an `op://` reference.
- A command that deletes, overwrites, sends or costs something runs at once when picked, with no confirmation.
- An app that is already in the launcher (on macOS and Windows, every installed app) needs no command unless it gets a keyword,
  a hotkey or arguments.

Then show the whole file and its name, write it once the user agrees, run `check`, and say what it printed.

---

{skill}",
        skill = without_front_matter(SKILL),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> Machine<'static> {
        Machine {
            config_dir: Path::new("/home/me/.config/flintkey"),
            binary: Path::new("/opt/flintkey/flintkey-desktop"),
            version: "1.2.3",
        }
    }

    #[test]
    fn the_skill_is_given_without_its_front_matter() {
        // Arrange
        let machine = machine();

        // Act
        let text = instructions(&machine, Access::ReadWrite);

        // Assert
        assert!(text.contains("# Editing Flintkey's configuration"));
        assert!(text.contains("## Check what you wrote"));
        assert!(!text.contains("name: flintkey\n"));
        assert!(!text.contains("\ndescription: "));
    }

    #[test]
    fn front_matter_is_removed_whatever_the_line_endings() {
        // Arrange
        let lf = "---\nname: x\ndescription: y\n---\n\n# Body\n";
        let crlf = lf.replace('\n', "\r\n");
        let none = "# Body\n---\n";

        // Act / Assert
        assert_eq!(without_front_matter(lf), "# Body\n");
        assert_eq!(without_front_matter(&crlf), "# Body\r\n");
        assert_eq!(without_front_matter(none), none);
    }

    #[test]
    fn the_guide_names_this_machines_folder_and_binary() {
        // Arrange
        let machine = machine();

        // Act
        let text = instructions(&machine, Access::ReadWrite);

        // Assert
        assert!(text.contains("`/home/me/.config/flintkey/commands`"));
        assert!(text.contains("`/opt/flintkey/flintkey-desktop check`"));
        assert!(text.contains("Flintkey 1.2.3"));
    }

    #[test]
    fn an_agent_that_cannot_write_is_told_to_hand_the_file_to_the_user() {
        // Arrange
        let machine = machine();

        // Act
        let read_write = instructions(&machine, Access::ReadWrite);
        let none = instructions(&machine, Access::None);

        // Assert
        assert!(read_write.contains("Allow / Deny"));
        assert!(!none.contains("Allow / Deny"));
        assert!(none.contains("give the whole file and its path"));
        assert!(!read_write.contains("give the whole file and its path"));
    }
}
