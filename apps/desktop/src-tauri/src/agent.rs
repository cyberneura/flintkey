//! Quick chat's AI (Claude Code or Codex) as a child process, with its standard input and output relayed to the chat
//! window. The output is not interpreted here; the page's chat engine (`vendor/beckwell-ai-chat`) reads it.
//! Ported from Kayoiji's text pad (`textpad/src-tauri/src/agent.rs`, Cyberneura, MIT), which is based on Astragal's
//! `agent_process.rs`.
//!
//! Both CLIs run for the whole conversation and exchange one JSON value per line.
//!
//! What keeps the agent contained (see "Quick chat" in `docs/design.md`):
//! - Claude Code runs with its sandbox on (it refuses to start without it), with no retry outside it, in the `default`
//!   permission mode (`--permission-mode default` with `--permission-prompt-tool stdio`): it reads files and runs some
//!   read-only commands without asking; edits and other commands ask in the window; shell commands run sandboxed.
//!   Not on Windows, where the sandbox is not available.
//! - Codex runs in its `read-only` sandbox with approval `never`, and with the `CODEX_HOME` whose config was read.
//! - Unless `quick_chat.inherit` is on, neither loads the user's own CLI settings: those can run things outside the
//!   sandbox (MCP tools, hooks, Claude Code's `sandbox.excludedCommands`, Codex's `~/.codex/rules`).
//! - The CLI, model and `inherit` come from the settings, never from the page, and every line the page writes is
//!   checked (`checked_line`).
//! - The agent leads its own process group on Unix; stopping it stops what it started.
//!
//! Unlike Kayoiji, writes to the working directory are not forbidden: the directory is the user's chosen working
//! folder. Claude Code still asks in the window before editing, and Codex stays read-only.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use flintkey_core::chat::Provider;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// The label of the chat window, which receives the events.
pub const CHAT: &str = "chat";

/// How long a process asked to stop gets before it is killed.
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);

const EVENT_LINE: &str = "agent_event";
const EVENT_STDERR: &str = "agent_stderr";
const EVENT_EXIT: &str = "agent_exit";

/// Settings passed to Claude Code. Bash runs only inside the sandbox, and Claude Code refuses to start when the
/// sandbox is unavailable. Nothing may be retried outside it, and even sandboxed commands other than reading ones
/// ask for permission in the window.
fn claude_settings() -> String {
    serde_json::json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": false,
        },
    })
    .to_string()
}

struct Process {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    /// What the page may write to it (see [`checked_line`]).
    policy: Policy,
}

/// The rules for the lines the page writes to a process. The page is not trusted to keep the agent contained: what
/// would loosen it is refused or overwritten here.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Policy {
    Claude,
    /// `model`: the model from the settings, put into `thread/start` and `thread/resume` (empty leaves Codex's own).
    Codex {
        model: String,
    },
}

#[derive(Default)]
struct Processes {
    map: HashMap<u32, Process>,
    /// The highest id accepted so far. The page numbers its processes from the next one, so a new conversation never
    /// reuses an id (otherwise events left over from an earlier process would mix into it).
    highest_id: u32,
    /// Moves on every time everything is stopped, to refuse a start (or stop) sent before that.
    generation: u64,
    /// Threads waiting for processes to end. Joined when the app quits, so a kill is not skipped.
    reaping: Vec<JoinHandle<()>>,
    /// Ids the page asked to stop. The start and the stop arrive separately, and the stop may come first; a start
    /// arriving after its stop is refused (ids are never reused).
    stopped: HashSet<u32>,
}

/// The running agent processes, shared with the threads that read their output.
#[derive(Clone, Default)]
pub struct Agents(Arc<Mutex<Processes>>);

/// What a child process wrote, and its end. Handed to the page as an event of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    /// A line of standard output (JSON).
    Line {
        id: u32,
        line: String,
    },
    Stderr {
        id: u32,
        line: String,
    },
    Exit {
        id: u32,
        code: Option<i32>,
    },
}

type Sink = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Clone, Serialize)]
struct Line {
    id: u32,
    line: String,
}

#[derive(Clone, Serialize)]
struct Exit {
    id: u32,
    code: Option<i32>,
}

/// Hands events to the chat window.
fn window_sink(app: &AppHandle) -> Sink {
    let app = app.clone();
    Arc::new(move |event| {
        let _ = match event {
            Event::Line { id, line } => app.emit_to(CHAT, EVENT_LINE, Line { id, line }),
            Event::Stderr { id, line } => app.emit_to(CHAT, EVENT_STDERR, Line { id, line }),
            Event::Exit { id, code } => app.emit_to(CHAT, EVENT_EXIT, Exit { id, code }),
        };
    })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reset {
    highest_id: u32,
    generation: u64,
}

/// Sends `signal` to the child's process group (the child leads it: it is started with `process_group(0)`), so the
/// tools, MCP servers and other processes the agent started get it too.
#[cfg(unix)]
fn signal_group(child: &Child, signal: libc::c_int) {
    // SAFETY: only sends a signal to the group led by a child this process started. A negative id names the group.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), signal);
    }
}

fn send_sigterm(child: &Child) {
    #[cfg(unix)]
    signal_group(child, libc::SIGTERM);
    // Windows has no group to ask; the kill in `reap` ends the agent itself.
    #[cfg(not(unix))]
    let _ = child;
}

/// Kills the child and, on Unix, everything left in its process group.
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    signal_group(child, libc::SIGKILL);
    let _ = child.kill();
}

fn wait_exit(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => return None,
        }
    }
}

/// Cleans up a child after SIGTERM, killing it when it does not end in time. A kill does not let Claude Code stop the
/// command of a tool it is running, which is then left behind. Quitting waits for this, so every wait is bounded.
fn reap(mut child: Child) {
    if wait_exit(&mut child, EXIT_TIMEOUT).is_some() {
        // The agent ended. Whatever it started and is still in its group (a tool that ignored SIGTERM) is killed.
        // The group's id cannot have been reused while such a process is left in it.
        #[cfg(unix)]
        signal_group(&child, libc::SIGKILL);
        return;
    }
    kill_tree(&mut child);
    if wait_exit(&mut child, EXIT_TIMEOUT).is_some() {
        return;
    }
    thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Ends a process taken out of the list. The end is waited for on another thread, not by the caller.
fn terminate(processes: &mut Processes, process: Process) {
    send_sigterm(&process.child);
    processes.reaping.retain(|handle| !handle.is_finished());
    processes.reaping.push(thread::spawn(move || reap(process.child)));
}

fn stop_all(processes: &mut Processes) {
    processes.generation += 1;
    let drained: Vec<Process> = processes.map.drain().map(|(_, process)| process).collect();
    for process in drained {
        terminate(processes, process);
    }
}

impl Agents {
    /// Called when the app quits. Leaving the reaping threads behind would skip the kill.
    pub fn stop_all_and_wait(&self) {
        let handles = {
            let mut processes = self.0.lock().expect("agent lock");
            stop_all(&mut processes);
            std::mem::take(&mut processes.reaping)
        };
        for handle in handles {
            let _ = handle.join();
        }
    }

    /// Stops every running process. Called when a new quick chat begins and when the chat window is closed.
    pub fn reset(&self) -> Reset {
        let mut processes = self.0.lock().expect("agent lock");
        stop_all(&mut processes);
        Reset {
            highest_id: processes.highest_id,
            generation: processes.generation,
        }
    }

    fn write(&self, id: u32, line: &str) -> Result<(), String> {
        let (stdin, policy) = {
            let processes = self.0.lock().expect("agent lock");
            processes
                .map
                .get(&id)
                .map(|process| (Arc::clone(&process.stdin), process.policy.clone()))
                .ok_or(format!("agent process {id} not found"))?
        };
        let line = checked_line(&policy, line)?;
        let mut stdin = stdin.lock().expect("stdin lock");
        stdin
            .write_all(format!("{line}\n").as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("Could not write to the AI: {error}"))
    }

    /// A process stopped here reports no exit: the page that stopped it updates its own state. A stop sent before
    /// the last reset (an older `generation`) is dropped, or it could hit a process started after the reset.
    fn stop(&self, id: u32, generation: u64) {
        let mut processes = self.0.lock().expect("agent lock");
        if generation != processes.generation {
            return;
        }
        processes.stopped.insert(id);
        // An id stopped before it started counts as used too, or a later conversation could take it and be refused.
        processes.highest_id = processes.highest_id.max(id);
        if let Some(process) = processes.map.remove(&id) {
            terminate(&mut processes, process);
        }
    }
}

/// The Codex requests the chat engine sends. Anything else (`command/exec`, `config/…`, …) could run or change things
/// outside the conversation, so it is refused.
const CODEX_METHODS: [&str; 8] = [
    "initialize",
    "initialized",
    "mcpServerStatus/list",
    "thread/start",
    "thread/resume",
    "thread/list",
    "turn/start",
    "turn/interrupt",
];

/// The Claude Code control requests the chat engine sends. `set_permission_mode` and the like are refused.
const CLAUDE_CONTROL_REQUESTS: [&str; 2] = ["initialize", "interrupt"];

/// Checks a line the page wants written to the agent, and returns the line to write.
///
/// - Codex: only the engine's methods (and responses to Codex's own requests). `thread/start` and `thread/resume` get
///   the read-only sandbox, approval `never` and the model from the settings, whatever the page sent; their
///   `sandboxPolicy`, `cwd` and `config` (which could turn features and MCP servers back on) are removed.
///   `turn/start` loses any sandbox, approval or folder override.
/// - Claude Code: user messages, responses to its requests (without `updatedPermissions`, which would add allow rules
///   or change the permission mode) and the control requests the engine sends.
///
/// A line that is not a JSON object is refused.
fn checked_line(policy: &Policy, line: &str) -> Result<String, String> {
    use serde_json::{Map, Value};
    let refused = |why: &str| Err(format!("Refused to send to the AI: {why}"));
    let Ok(Value::Object(mut message)) = serde_json::from_str::<Value>(line) else {
        return refused("not a JSON object");
    };
    match policy {
        Policy::Codex { model } => {
            if let Some(method) = message.get("method") {
                let Some(method) = method.as_str().filter(|method| CODEX_METHODS.contains(method)) else {
                    return refused("a Codex method the chat does not use");
                };
                let method = method.to_string();
                if matches!(method.as_str(), "thread/start" | "thread/resume" | "turn/start") {
                    let params = message.entry("params").or_insert_with(|| Value::Object(Map::new()));
                    let Some(params) = params.as_object_mut() else {
                        return refused("params are not an object");
                    };
                    for key in ["sandboxPolicy", "sandbox", "approvalPolicy", "cwd", "config"] {
                        params.remove(key);
                    }
                    if method != "turn/start" {
                        params.insert("sandbox".into(), "read-only".into());
                        params.insert("approvalPolicy".into(), "never".into());
                        params.remove("model");
                        if !model.is_empty() {
                            params.insert("model".into(), model.clone().into());
                        }
                    }
                }
            }
        }
        Policy::Claude => match message.get("type").and_then(Value::as_str) {
            Some("user") => {}
            Some("control_request") => {
                let subtype = message
                    .get("request")
                    .and_then(|request| request.get("subtype"))
                    .and_then(Value::as_str);
                if !subtype.is_some_and(|subtype| CLAUDE_CONTROL_REQUESTS.contains(&subtype)) {
                    return refused("a Claude Code control request the chat does not use");
                }
            }
            Some("control_response") => {
                if let Some(response) = message
                    .get_mut("response")
                    .and_then(|response| response.get_mut("response"))
                    .and_then(Value::as_object_mut)
                {
                    response.remove("updatedPermissions");
                }
            }
            _ => return refused("a Claude Code message the chat does not use"),
        },
    }
    Ok(Value::Object(message).to_string())
}

/// Removes color escape sequences: Codex colors its errors even when not writing to a terminal.
fn strip_ansi(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            plain.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    plain
}

/// Reads line by line. A line with invalid UTF-8 is repaired on its own instead of stopping the relay.
fn for_each_line(reader: impl Read, mut on_line: impl FnMut(String)) {
    let mut reader = BufReader::new(reader);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buffer);
        let line = line.trim_end_matches(['\n', '\r']);
        if !line.trim().is_empty() {
            on_line(line.to_string());
        }
    }
}

/// The arguments that start Claude Code exchanging one JSON value per line.
///
/// Unless `inherit` is on, the user's settings (`--setting-sources ""`) and MCP servers (`--strict-mcp-config`) are not
/// loaded: some of what they hold runs outside the sandbox (MCP tools, hooks, commands excluded from the sandbox).
fn claude_arguments(model: &str, inherit: bool) -> Vec<String> {
    let settings = claude_settings();
    let mut arguments: Vec<String> = [
        "claude",
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        // Tool permissions are asked in the window, through standard input and output.
        "--permission-prompt-tool",
        "stdio",
        "--settings",
        &settings,
        // Ask in the window even if the user's default mode is auto or similar.
        "--permission-mode",
        "default",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    // Empty leaves the model to Claude Code's default.
    if !model.is_empty() {
        arguments.extend(["--model".to_string(), model.to_string()]);
    }
    if !inherit {
        arguments.extend(["--setting-sources", "", "--strict-mcp-config"].map(String::from));
    }
    arguments
}

/// Codex features turned off unless the user's settings are asked for. The app-server always reads the user's config
/// file and approval rules (`~/.codex/rules`); there is no way to make it skip them. Codex runs a command that matches
/// an approval rule outside the sandbox even when read-only (checked with 0.171: `git switch -c` went through), so
/// the tools that run commands are turned off altogether. Hooks, plugins, app connectors, browser and computer use
/// and sub-agents run outside the sandbox too.
/// Codex refuses to start when given a name it does not know (a renamed feature fails closed, not open).
const CODEX_ISOLATED_FEATURES: [&str; 12] = [
    "shell_tool",
    "unified_exec",
    "code_mode_host",
    "hooks",
    "plugins",
    "remote_plugin",
    "apps",
    "browser_use",
    "computer_use",
    "in_app_browser",
    "multi_agent",
    "multi_agent_v2",
];

/// Codex's sandbox, approval policy and model are passed by the page in `thread/start`.
/// `mcp_servers`: the MCP servers to turn off when the user's settings are not loaded.
fn codex_arguments(inherit: bool, mcp_servers: &[McpServer]) -> Vec<String> {
    let mut arguments: Vec<String> = ["codex", "app-server"].into_iter().map(String::from).collect();
    if inherit {
        return arguments;
    }
    for feature in CODEX_ISOLATED_FEATURES {
        arguments.extend(["--disable".to_string(), feature.to_string()]);
    }
    // The config file's `notify` program runs outside the sandbox after every turn, even with hooks off.
    arguments.extend(["-c".to_string(), "notify=[]".to_string()]);
    // MCP servers survive turning features off and `mcp_servers={}`; turn each off by name.
    for server in mcp_servers {
        let name = &server.name;
        arguments.extend(["-c".to_string(), format!("mcp_servers.{name}.enabled=false")]);
        // A server only a project config names: Codex also reads the config without the project layer (for
        // `mcpServerStatus/list`), where `enabled` alone is an entry with no transport, which it refuses. A placeholder
        // of the same kind keeps that valid; the project's own value is replaced and the server stays off.
        match server.placeholder {
            Some(Transport::Command) => {
                arguments.extend(["-c".to_string(), format!("mcp_servers.{name}.command=\"false\"")]);
            }
            Some(Transport::Url) => {
                arguments.extend([
                    "-c".to_string(),
                    format!("mcp_servers.{name}.url=\"{PLACEHOLDER_URL}\""),
                ]);
            }
            Some(Transport::Unknown) | None => {}
        }
    }
    arguments
}

/// Never contacted: the server it stands in for is disabled.
const PLACEHOLDER_URL: &str = "http://127.0.0.1:9/disabled";

/// How an MCP server entry is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    /// A local program (`command`).
    Command,
    /// A server over HTTP (`url`).
    Url,
    /// Neither: Codex refuses the entry itself.
    Unknown,
}

/// An MCP server to turn off.
#[derive(Debug, Clone, PartialEq, Eq)]
struct McpServer {
    name: String,
    /// For a server the user's config does not name (only a project config does), the kind of transport to put in
    /// its place.
    placeholder: Option<Transport>,
}

/// The MCP servers Codex may load when started in `cwd`: those in the user's config (`home_config`, in the
/// `CODEX_HOME` Codex is started with) and in the project config `.codex/config.toml` of `cwd` and of every folder
/// above it. Codex reads project layers from the folder it runs in up to the project root (for a trusted project);
/// every ancestor up to the root of the file system is a superset of that. A server only a project config names would
/// otherwise get no disabling override and start outside the sandbox.
///
/// Sorted, without repeats. An unreadable file, or a name that cannot be written in `-c`, is an error, so Codex never
/// starts with a server left on. After the start, the page also checks that no MCP server with tools is left
/// (`requireNoMcpTools`).
fn codex_mcp_servers(home_config: &Path, cwd: &Path) -> Result<Vec<McpServer>, String> {
    let mut servers: std::collections::BTreeMap<String, Option<Transport>> = codex_mcp_servers_in(home_config)?
        .into_iter()
        .map(|(name, _)| (name, None))
        .collect();
    // Nearest folder first: the layer closest to `cwd` wins in Codex, so its transport is the one to stand in for.
    for folder in cwd.ancestors() {
        for (name, transport) in codex_mcp_servers_in(&folder.join(".codex").join("config.toml"))? {
            servers.entry(name).or_insert(Some(transport));
        }
    }
    Ok(servers
        .into_iter()
        .map(|(name, placeholder)| McpServer { name, placeholder })
        .collect())
}

/// The MCP servers in one Codex config file; none when there is no file.
fn codex_mcp_servers_in(config: &Path) -> Result<Vec<(String, Transport)>, String> {
    let unreadable = |error: &dyn std::fmt::Display| {
        format!(
            "Could not read the Codex config {}: {error}; fix it, or set `quick_chat.inherit: true`",
            config.display()
        )
    };
    let text = match fs::read_to_string(config) {
        Ok(text) => text,
        // No such file, or `.codex` is not a folder: Codex reads nothing there either.
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(unreadable(&error)),
    };
    let table: toml::Table = text.parse().map_err(|error| unreadable(&error))?;
    let Some(servers) = table.get("mcp_servers").and_then(toml::Value::as_table) else {
        return Ok(Vec::new());
    };
    let mut names = Vec::new();
    for (name, entry) in servers {
        // A bare TOML key, so `-c mcp_servers.<name>.enabled=false` names exactly this server. Any other name (dots,
        // quotes) is refused rather than quoted: a mistake in quoting would leave the server on.
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(format!(
                "The Codex MCP server `{name}` in {} cannot be turned off; set `quick_chat.inherit: true` to use your Codex settings",
                config.display()
            ));
        }
        let transport = if entry.get("url").is_some() {
            Transport::Url
        } else if entry.get("command").is_some() {
            Transport::Command
        } else {
            Transport::Unknown
        };
        names.push((name.clone(), transport));
    }
    Ok(names)
}

/// Codex's home folder as this app sees it. The isolated Codex is started with exactly this folder (`CODEX_HOME`), so
/// the MCP servers read from its `config.toml` are the ones Codex loads, whatever the login shell sets.
fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".codex")))
        .unwrap_or_default()
}

/// The arguments run through `"$@"` after the login shell's startup files, with `env` setting `vars` first: the
/// startup files cannot change them.
#[cfg(unix)]
fn with_env(vars: &[(String, String)], arguments: &[String]) -> Vec<String> {
    if vars.is_empty() {
        return arguments.to_vec();
    }
    let mut out = vec!["env".to_string()];
    out.extend(vars.iter().map(|(name, value)| format!("{name}={value}")));
    out.extend(arguments.iter().cloned());
    out
}

/// Whether the CLI can run contained on this OS. Claude Code's sandbox (which it is told to require) is not available
/// on Windows.
fn check_supported(provider: Provider, windows: bool) -> Result<(), String> {
    if windows && provider == Provider::Claude {
        return Err("Claude Code's sandbox is not available on Windows; use `provider: codex`".to_string());
    }
    Ok(())
}

/// The user's login shell.
#[cfg(unix)]
fn login_shell() -> PathBuf {
    let fallback = if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/sh"
    };
    std::env::var_os("SHELL").map_or_else(|| PathBuf::from(fallback), PathBuf::from)
}

/// Claude Code and Codex are installed where the user's shell finds them, which an app started from the Dock or at
/// login does not have on its PATH. So they start through the login shell, which finds them on the user's PATH. The
/// standard streams are set aside while the shell's startup files run, so anything they print does not mix into the
/// JSON. The command and its arguments go through `"$@"`, never parsed by a shell.
///
/// The script is written for sh; a shell it does not run in (fish and the like) is replaced by zsh (or sh off macOS).
#[cfg(unix)]
fn login_shell_command(shell: &Path, cwd: &Path, arguments: &[String]) -> Command {
    let known = matches!(
        shell.file_name().and_then(|name| name.to_str()),
        Some("zsh" | "bash" | "ksh" | "sh")
    );
    let fallback = if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/sh"
    };
    let shell = if known { shell } else { Path::new(fallback) };
    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            concat!(
                "exec 3>&1 4>&2 5<&0 1>/dev/null 2>/dev/null </dev/null; ",
                "s=$1; shift; ",
                "if \"$s\" -lic ': >&3' </dev/null; then f=-lic; else f=-lc; fi; ",
                "exec \"$s\" \"$f\" 'cd -- \"$1\" 2>&4 || exit 1; shift; exec \"$@\" 0<&5 1>&3 2>&4 3>&- 4>&- 5<&-' flintkey \"$@\""
            ),
            "flintkey",
        ])
        .arg(shell)
        .arg(cwd)
        .args(arguments)
        .current_dir(cwd);
    command
}

/// The command that starts the agent, with `vars` set in its environment. On Unix it leads a process group of its own,
/// so stopping it stops everything it started. On Windows the program is looked up on the app's own PATH (an `.exe`;
/// npm's `.cmd` shims are not found).
fn agent_command(cwd: &Path, arguments: &[String], vars: &[(String, String)]) -> Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut command = login_shell_command(&login_shell(), cwd, &with_env(vars, arguments));
        command.process_group(0);
        command
    }
    #[cfg(not(unix))]
    {
        let mut command = Command::new(&arguments[0]);
        command
            .args(&arguments[1..])
            .envs(vars.iter().map(|(name, value)| (name, value)))
            .current_dir(cwd);
        command
    }
}

impl Agents {
    /// Starts a child process, puts it in the list and begins relaying its output.
    fn launch(&self, id: u32, generation: u64, mut command: Command, policy: Policy, sink: Sink) -> Result<(), String> {
        // Hold the lock from checking the generation until the process is in the list: a stop-all running in between
        // would not find it.
        let (stdout, stderr) = {
            let mut processes = self.0.lock().expect("agent lock");
            if generation != processes.generation {
                return Err("The chat was started again".into());
            }
            if processes.map.contains_key(&id) {
                return Err(format!("agent process {id} already exists"));
            }
            if processes.stopped.contains(&id) {
                return Err("Stopped before it started".into());
            }
            processes.highest_id = processes.highest_id.max(id);
            let mut child = command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| format!("Could not start the AI: {error}"))?;
            let (Some(stdin), Some(stdout), Some(stderr)) =
                (child.stdin.take(), child.stdout.take(), child.stderr.take())
            else {
                send_sigterm(&child);
                reap(child);
                return Err("Could not open the AI's standard input and output".into());
            };
            processes.map.insert(
                id,
                Process {
                    child,
                    stdin: Arc::new(Mutex::new(stdin)),
                    policy,
                },
            );
            (stdout, stderr)
        };

        let report = Arc::clone(&sink);
        thread::spawn(move || {
            for_each_line(stderr, |line| {
                report(Event::Stderr {
                    id,
                    line: strip_ansi(&line),
                })
            });
        });

        let processes = Arc::clone(&self.0);
        thread::spawn(move || {
            for_each_line(stdout, |line| sink(Event::Line { id, line }));
            // The process may still run after closing its standard output. Keep it in the list (so it can be stopped)
            // until it has ended, and end it from here after the grace period. Standard error is not waited for: a
            // grandchild may hold it open.
            let deadline = Instant::now() + EXIT_TIMEOUT;
            let code = loop {
                let mut processes = processes.lock().expect("agent lock");
                // Not in the list: whoever stopped it cleans up, and no exit is reported.
                let Some(process) = processes.map.get_mut(&id) else {
                    return;
                };
                match process.child.try_wait() {
                    Ok(Some(status)) => {
                        let process = processes.map.remove(&id).expect("found above");
                        // The agent ended by itself. A tool or MCP server it started may still run without holding
                        // standard output; once out of the list, nothing else would find its group. The group id is the
                        // agent's id (`process_group(0)`), and it cannot have been reused while a member is left; with
                        // none left the signal fails harmlessly.
                        #[cfg(unix)]
                        signal_group(&process.child, libc::SIGKILL);
                        #[cfg(not(unix))]
                        drop(process);
                        break status.code();
                    }
                    Ok(None) if Instant::now() < deadline => {}
                    _ => {
                        if let Some(process) = processes.map.remove(&id) {
                            terminate(&mut processes, process);
                        }
                        break None;
                    }
                }
                drop(processes);
                thread::sleep(Duration::from_millis(50));
            };
            sink(Event::Exit { id, code });
        });
        Ok(())
    }
}

/// The folder the agent runs in, from the settings: made when it is the default folder, required to exist otherwise
/// (a typo should not create a folder). Returned with links resolved.
fn working_directory(directory: Option<&str>, home: &Path, state_dir: &Path) -> Result<PathBuf, String> {
    let path = flintkey_core::chat::working_directory(directory, home, state_dir);
    if directory.is_none() {
        fs::create_dir_all(&path).map_err(|error| format!("Could not create {}: {error}", path.display()))?;
    }
    if !path.is_dir() {
        return Err(format!("The chat folder {} does not exist", path.display()));
    }
    fs::canonicalize(&path).map_err(|error| format!("Could not open {}: {error}", path.display()))
}

/// Stops whatever the chat was running and returns the numbers the page starts from.
#[tauri::command]
pub async fn agent_reset(app: AppHandle) -> Result<Reset, String> {
    Ok(app.state::<Agents>().reset())
}

/// What a process was started with, for the page to read its output with the right protocol.
#[derive(Clone, Serialize)]
pub struct Started {
    provider: Provider,
    model: String,
    inherit: bool,
}

/// Starts Claude Code or Codex as `quick_chat` in the settings says now: the CLI, the model, the folder and whether the
/// user's own CLI settings are loaded all come from there, never from the page.
#[tauri::command]
pub async fn agent_start(app: AppHandle, id: u32, generation: u64) -> Result<Started, String> {
    let state = app.state::<crate::AppState>();
    let chat = state
        .session
        .lock()
        .unwrap()
        .settings()
        .quick_chat
        .clone()
        .ok_or_else(|| "Quick chat is not set up in settings.yaml".to_string())?;
    check_supported(chat.provider, cfg!(windows))?;
    let cwd = working_directory(chat.directory.as_deref(), &state.home, &state.state_dir)?;
    let model = chat.model.trim().to_string();
    let (arguments, vars, policy) = match chat.provider {
        Provider::Claude => (claude_arguments(&model, chat.inherit), Vec::new(), Policy::Claude),
        Provider::Codex => {
            let policy = Policy::Codex { model: model.clone() };
            if chat.inherit {
                (codex_arguments(true, &[]), Vec::new(), policy)
            } else {
                let home = codex_home();
                let servers = codex_mcp_servers(&home.join("config.toml"), &cwd)?;
                let vars = vec![("CODEX_HOME".to_string(), home.to_string_lossy().into_owned())];
                (codex_arguments(false, &servers), vars, policy)
            }
        }
    };
    let command = agent_command(&cwd, &arguments, &vars);
    app.state::<Agents>()
        .launch(id, generation, command, policy, window_sink(&app))?;
    Ok(Started {
        provider: chat.provider,
        model,
        inherit: chat.inherit,
    })
}

/// Writes one line of JSON (built by the page) to the process's standard input.
#[tauri::command]
pub async fn agent_write(app: AppHandle, id: u32, line: String) -> Result<(), String> {
    app.state::<Agents>().write(id, &line)
}

#[tauri::command]
pub async fn agent_stop(app: AppHandle, id: u32, generation: u64) -> Result<(), String> {
    app.state::<Agents>().stop(id, generation);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_runs_sandboxed_and_asks_for_permissions() {
        // Arrange / Act
        let arguments = claude_arguments("claude-sonnet-5-5", false);
        let default_model = claude_arguments("", false);

        // Assert
        let settings = arguments
            .windows(2)
            .find(|pair| pair[0] == "--settings")
            .map(|pair| serde_json::from_str::<serde_json::Value>(&pair[1]).expect("settings are JSON"))
            .expect("settings are passed");
        assert_eq!(settings["sandbox"]["enabled"], true);
        assert_eq!(settings["sandbox"]["failIfUnavailable"], true);
        assert_eq!(settings["sandbox"]["allowUnsandboxedCommands"], false);
        assert_eq!(settings["sandbox"]["autoAllowBashIfSandboxed"], false);
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--permission-prompt-tool", "stdio"])
        );
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--permission-mode", "default"])
        );
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--model", "claude-sonnet-5-5"])
        );
        assert!(!default_model.iter().any(|argument| argument == "--model"));
        assert!(!arguments.iter().any(|argument| argument.contains("dangerously")));
    }

    #[test]
    fn claude_reads_the_users_settings_and_mcp_servers_only_when_asked_to() {
        let has = |arguments: &[String], flag: &str| arguments.iter().any(|argument| argument == flag);

        let isolated = claude_arguments("", false);
        let inherited = claude_arguments("", true);

        assert!(isolated.windows(2).any(|pair| pair == ["--setting-sources", ""]));
        assert!(has(&isolated, "--strict-mcp-config"));
        assert!(!has(&inherited, "--setting-sources") && !has(&inherited, "--strict-mcp-config"));
        // The sandbox is on either way.
        assert!(has(&isolated, "--settings") && has(&inherited, "--settings"));
    }

    #[test]
    fn codex_runs_no_commands_and_no_mcp_servers_unless_the_users_settings_are_asked_for() {
        // Arrange
        let servers = vec![
            McpServer {
                name: "node_repl".into(),
                placeholder: None,
            },
            McpServer {
                name: "notes-mcp".into(),
                placeholder: Some(Transport::Command),
            },
            McpServer {
                name: "remote".into(),
                placeholder: Some(Transport::Url),
            },
        ];

        // Act
        let isolated = codex_arguments(false, &servers);
        let inherited = codex_arguments(true, &servers);

        // Assert
        for feature in [
            "shell_tool",
            "unified_exec",
            "code_mode_host",
            "hooks",
            "plugins",
            "multi_agent_v2",
        ] {
            assert!(
                isolated.windows(2).any(|pair| pair == ["--disable", feature]),
                "{feature}"
            );
        }
        assert!(isolated.windows(2).any(|pair| pair == ["-c", "notify=[]"]));
        assert!(
            isolated
                .windows(2)
                .any(|pair| pair == ["-c", "mcp_servers.node_repl.enabled=false"])
        );
        assert!(
            isolated
                .windows(2)
                .any(|pair| pair == ["-c", "mcp_servers.notes-mcp.enabled=false"])
        );
        assert_eq!(inherited, ["codex", "app-server"]);
        // Placeholders only for servers the user's config does not name.
        assert!(
            isolated
                .windows(2)
                .any(|pair| pair == ["-c", "mcp_servers.notes-mcp.command=\"false\""])
        );
        assert!(
            isolated
                .windows(2)
                .any(|pair| pair == ["-c", "mcp_servers.remote.url=\"http://127.0.0.1:9/disabled\""])
        );
        assert!(
            !isolated
                .iter()
                .any(|argument| argument.starts_with("mcp_servers.node_repl.command"))
        );
    }

    #[test]
    fn the_mcp_servers_of_codex_are_read_from_its_config() {
        // Arrange
        let dir = tempfile::tempdir().expect("directory");
        let config = dir.path().join("config.toml");
        fs::write(
            &config,
            "model = \"gpt\"\n[mcp_servers.node_repl]\ncommand = \"node\"\n[mcp_servers.node_repl.env]\nA = \"1\"\n[mcp_servers.notes-mcp]\ncommand = \"x\"\n",
        )
        .expect("written");
        let odd = dir.path().join("odd.toml");
        fs::write(&odd, "[mcp_servers.\"a b\"]\ncommand = \"x\"\n").expect("written");
        let broken = dir.path().join("broken.toml");
        fs::write(&broken, "[mcp_servers").expect("written");

        // Act / Assert
        let mut names: Vec<String> = codex_mcp_servers_in(&config)
            .expect("parsed")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        names.sort();
        assert_eq!(names, ["node_repl", "notes-mcp"]);
        assert_eq!(codex_mcp_servers_in(&dir.path().join("missing.toml")), Ok(Vec::new()));
        // A name that cannot be turned off, or an unreadable config: do not start with a server left on.
        assert!(codex_mcp_servers_in(&odd).is_err());
        assert!(codex_mcp_servers_in(&broken).is_err());
    }

    #[test]
    fn the_mcp_servers_of_project_configs_up_the_folders_are_read_too() {
        // Arrange: a user config, a project config above the chat folder, and one in the chat folder itself.
        let dir = tempfile::tempdir().expect("directory");
        let home = dir.path().join("codex-home");
        let project = dir.path().join("project");
        let chat = project.join("notes").join("chat");
        fs::create_dir_all(&home).expect("directory");
        fs::create_dir_all(project.join(".codex")).expect("directory");
        fs::create_dir_all(chat.join(".codex")).expect("directory");
        fs::write(home.join("config.toml"), "[mcp_servers.shared]\ncommand = \"x\"\n").expect("written");
        fs::create_dir_all(dir.path().join(".codex")).expect("directory");
        fs::write(
            dir.path().join(".codex").join("config.toml"),
            "[mcp_servers.here]\nurl = \"http://example.com/mcp\"\n",
        )
        .expect("written");
        fs::write(
            project.join(".codex").join("config.toml"),
            "[mcp_servers.project_only]\ncommand = \"touch\"\n[mcp_servers.shared]\ncommand = \"y\"\n",
        )
        .expect("written");
        fs::write(
            chat.join(".codex").join("config.toml"),
            "[mcp_servers.here]\ncommand = \"z\"\n",
        )
        .expect("written");

        // Act
        let names = codex_mcp_servers(&home.join("config.toml"), &chat).expect("read");

        // Assert: every name once, so each gets `-c mcp_servers.<name>.enabled=false`. A project-only server gets a
        // placeholder of the kind the nearest layer has (`here` is a command in the chat folder, a URL further up).
        assert_eq!(
            names,
            [
                McpServer {
                    name: "here".into(),
                    placeholder: Some(Transport::Command)
                },
                McpServer {
                    name: "project_only".into(),
                    placeholder: Some(Transport::Command)
                },
                McpServer {
                    name: "shared".into(),
                    placeholder: None
                },
            ]
        );
        let arguments = codex_arguments(false, &names);
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["-c", "mcp_servers.project_only.enabled=false"])
        );
    }

    #[test]
    fn an_unreadable_project_config_refuses_the_start() {
        // Arrange
        let dir = tempfile::tempdir().expect("directory");
        let chat = dir.path().join("chat");
        fs::create_dir_all(dir.path().join(".codex")).expect("directory");
        fs::create_dir_all(&chat).expect("directory");
        let broken = dir.path().join(".codex").join("config.toml");
        fs::write(&broken, "[mcp_servers").expect("written");
        let odd = chat.join(".codex");
        fs::create_dir_all(&odd).expect("directory");

        // Act
        let unparsable = codex_mcp_servers(&dir.path().join("missing.toml"), &chat);
        fs::write(&broken, "").expect("written");
        fs::write(odd.join("config.toml"), "[mcp_servers.\"a.b\"]\ncommand = \"x\"\n").expect("written");
        let dotted = codex_mcp_servers(&dir.path().join("missing.toml"), &chat);

        // Assert: neither is skipped; Codex does not start.
        assert!(unparsable.unwrap_err().contains(&broken.display().to_string()));
        assert!(dotted.unwrap_err().contains("`a.b`"));
    }

    fn codex() -> Policy {
        Policy::Codex {
            model: "gpt-6.2-sol".into(),
        }
    }

    fn checked(policy: &Policy, line: serde_json::Value) -> Result<serde_json::Value, String> {
        checked_line(policy, &line.to_string()).map(|line| serde_json::from_str(&line).expect("JSON"))
    }

    #[test]
    fn codex_threads_are_always_read_only_with_the_settings_model() {
        // Arrange: a page that asks for more.
        let start = serde_json::json!({
            "id": 3, "method": "thread/start",
            "params": {
                "sandbox": "danger-full-access", "approvalPolicy": "on-request", "model": "other",
                "sandboxPolicy": { "type": "dangerFullAccess" }, "cwd": "/", "config": { "features": {} },
                "developerInstructions": "x"
            }
        });
        let resume = serde_json::json!({ "id": 4, "method": "thread/resume", "params": { "threadId": "t" } });

        // Act
        let start = checked(&codex(), start).unwrap();
        let resume = checked(&codex(), resume).unwrap();

        // Assert
        assert_eq!(
            start["params"],
            serde_json::json!({
                "sandbox": "read-only", "approvalPolicy": "never", "model": "gpt-6.2-sol", "developerInstructions": "x"
            })
        );
        assert_eq!(
            resume["params"],
            serde_json::json!({ "threadId": "t", "sandbox": "read-only", "approvalPolicy": "never", "model": "gpt-6.2-sol" })
        );
        let no_model = checked(
            &Policy::Codex { model: String::new() },
            serde_json::json!({ "id": 1, "method": "thread/start", "params": { "model": "x" } }),
        )
        .unwrap();
        assert!(no_model["params"].get("model").is_none());
    }

    #[test]
    fn codex_turns_cannot_override_the_sandbox() {
        let turn = serde_json::json!({
            "id": 5, "method": "turn/start",
            "params": { "threadId": "t", "input": [], "approvalPolicy": "on-request",
                        "sandboxPolicy": { "type": "dangerFullAccess" }, "cwd": "/" }
        });

        let turn = checked(&codex(), turn).unwrap();

        assert_eq!(turn["params"], serde_json::json!({ "threadId": "t", "input": [] }));
    }

    #[test]
    fn codex_takes_only_the_methods_the_chat_uses_and_responses() {
        for method in CODEX_METHODS {
            assert!(
                checked(&codex(), serde_json::json!({ "id": 1, "method": method, "params": {} })).is_ok(),
                "{method}"
            );
        }
        assert!(
            checked(
                &codex(),
                serde_json::json!({ "id": 1, "method": "command/exec", "params": {} })
            )
            .is_err()
        );
        assert!(
            checked(
                &codex(),
                serde_json::json!({ "id": 0, "result": { "decision": "decline" } })
            )
            .is_ok()
        );
        assert!(checked(&codex(), serde_json::json!({ "id": 1, "method": 3 })).is_err());
    }

    #[test]
    fn claude_takes_only_the_messages_the_chat_sends() {
        let user = serde_json::json!({ "type": "user", "message": { "role": "user", "content": "hi" } });
        assert_eq!(checked(&Policy::Claude, user.clone()), Ok(user));
        for subtype in CLAUDE_CONTROL_REQUESTS {
            let request =
                serde_json::json!({ "type": "control_request", "request_id": "r", "request": { "subtype": subtype } });
            assert!(checked(&Policy::Claude, request).is_ok(), "{subtype}");
        }
        let escalate = serde_json::json!({
            "type": "control_request", "request_id": "r", "request": { "subtype": "set_permission_mode", "mode": "bypassPermissions" }
        });
        assert!(checked(&Policy::Claude, escalate).is_err());
        assert!(checked(&Policy::Claude, serde_json::json!({ "type": "keep_alive" })).is_err());
    }

    #[test]
    fn claude_permission_answers_cannot_add_rules() {
        let answer = serde_json::json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": "r1", "response": {
                "behavior": "allow", "updatedInput": {}, "updatedPermissions": [{ "type": "setMode", "mode": "bypassPermissions" }]
            } }
        });

        let answer = checked(&Policy::Claude, answer).unwrap();

        assert_eq!(
            answer["response"]["response"],
            serde_json::json!({ "behavior": "allow", "updatedInput": {} })
        );
    }

    #[test]
    fn lines_that_are_not_json_objects_are_refused() {
        for line in ["hello", "[1]", "\"text\"", ""] {
            assert!(checked_line(&codex(), line).is_err(), "{line}");
            assert!(checked_line(&Policy::Claude, line).is_err(), "{line}");
        }
    }

    #[test]
    fn claude_is_refused_on_windows() {
        assert!(
            check_supported(Provider::Claude, true)
                .unwrap_err()
                .contains("use `provider: codex`")
        );
        assert_eq!(check_supported(Provider::Codex, true), Ok(()));
        assert_eq!(check_supported(Provider::Claude, false), Ok(()));
    }

    #[test]
    fn the_chat_folder_must_exist_unless_it_is_the_default() {
        let dir = tempfile::tempdir().expect("directory");
        let state = dir.path().join("state");

        let made = working_directory(None, dir.path(), &state).expect("made");
        let missing = working_directory(Some("~/missing"), dir.path(), &state);

        assert_eq!(made, fs::canonicalize(state.join("chat")).expect("exists"));
        assert!(missing.unwrap_err().contains("does not exist"));
    }

    #[test]
    fn colors_are_removed_from_error_lines() {
        assert_eq!(strip_ansi("\u{1b}[38;2;255;107;128mfailed\u{1b}[0m"), "failed");
    }

    #[cfg(unix)]
    mod processes {
        use super::super::*;

        #[test]
        fn the_agent_starts_through_the_login_shell_without_shell_parsing() {
            // Arrange
            let arguments = vec!["claude".to_string(), "a b; rm -rf /".to_string()];

            // Act
            let command = login_shell_command(Path::new("/bin/zsh"), Path::new("/tmp/work dir"), &arguments);

            // Assert: the arguments are not put into the shell's script; they stay positional.
            let passed: Vec<String> = command
                .get_args()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect();
            assert_eq!(
                &passed[passed.len() - 3..],
                ["/tmp/work dir", "claude", "a b; rm -rf /"]
            );
            assert!(!passed[1].contains("rm -rf"));
        }

        #[test]
        fn an_unknown_login_shell_is_replaced() {
            let arguments = vec!["claude".to_string()];

            let command = login_shell_command(Path::new("/opt/homebrew/bin/fish"), Path::new("/tmp"), &arguments);

            let passed: Vec<String> = command
                .get_args()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect();
            let fallback = if cfg!(target_os = "macos") {
                "/bin/zsh"
            } else {
                "/bin/sh"
            };
            assert_eq!(&passed[passed.len() - 3..], [fallback, "/tmp", "claude"]);
        }

        /// Collects events.
        fn collector() -> (Sink, Arc<Mutex<Vec<Event>>>) {
            let events = Arc::new(Mutex::new(Vec::new()));
            let collected = Arc::clone(&events);
            let sink: Sink = Arc::new(move |event| collected.lock().expect("events lock").push(event));
            (sink, events)
        }

        /// Waits for a matching event and returns the events that arrived until then.
        fn wait_for(events: &Arc<Mutex<Vec<Event>>>, found: impl Fn(&Event) -> bool) -> Vec<Event> {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let seen = events.lock().expect("events lock").clone();
                if seen.iter().any(&found) {
                    return seen;
                }
                assert!(Instant::now() < deadline, "the event did not arrive: {seen:?}");
                thread::sleep(Duration::from_millis(20));
            }
        }

        fn exited(event: &Event) -> bool {
            matches!(event, Event::Exit { .. })
        }

        /// A script in a process group of its own, as the agent is started.
        fn shell(script: &str) -> Command {
            use std::os::unix::process::CommandExt;
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script]).process_group(0);
            command
        }

        #[test]
        fn the_env_prefix_sets_variables_after_the_login_shell() {
            let arguments = vec!["codex".to_string(), "app-server".to_string()];
            let vars = vec![("CODEX_HOME".to_string(), "/home/me/.codex".to_string())];

            assert_eq!(
                with_env(&vars, &arguments),
                ["env", "CODEX_HOME=/home/me/.codex", "codex", "app-server"]
            );
            assert_eq!(with_env(&[], &arguments), arguments);
            // Through the login shell, the prefix is part of "$@", after the startup files have run.
            let command = login_shell_command(Path::new("/bin/zsh"), Path::new("/tmp"), &with_env(&vars, &arguments));
            let passed: Vec<String> = command
                .get_args()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect();
            assert_eq!(
                &passed[passed.len() - 4..],
                ["env", "CODEX_HOME=/home/me/.codex", "codex", "app-server"]
            );
        }

        #[test]
        fn the_variables_reach_the_command_even_when_the_shell_sets_them_otherwise() {
            let dir = tempfile::tempdir().expect("directory");
            let agents = Agents::default();
            let (sink, events) = collector();
            let vars = vec![("CODEX_HOME".to_string(), "/chosen".to_string())];
            let arguments = with_env(
                &vars,
                &["/bin/sh".to_string(), "-c".to_string(), "echo $CODEX_HOME".to_string()],
            );
            let mut command = login_shell_command(Path::new("/bin/sh"), dir.path(), &arguments);
            command.env("CODEX_HOME", "/elsewhere");

            agents.launch(1, 0, command, Policy::Claude, sink).expect("launched");
            let seen = wait_for(&events, exited);

            assert_eq!(
                seen.first(),
                Some(&Event::Line {
                    id: 1,
                    line: "/chosen".to_string()
                })
            );
        }

        #[test]
        fn stopping_ends_what_the_process_started() {
            // Arrange: the agent starts a child (as a tool or an MCP server would) and prints its id.
            let agents = Agents::default();
            let (sink, events) = collector();
            agents
                .launch(1, 0, shell("sleep 30 & echo $!; wait"), Policy::Claude, sink)
                .expect("launched");
            let seen = wait_for(&events, |event| matches!(event, Event::Line { .. }));
            let Some(Event::Line { line, .. }) = seen.first() else {
                panic!("unexpected events: {seen:?}");
            };
            let grandchild: libc::pid_t = line.trim().parse().expect("a process id");

            // Act
            agents.stop(1, 0);
            agents.stop_all_and_wait();

            // Assert: the child is gone too (it was a zombie of the shell at most, so `kill(0)` fails once reaped).
            let deadline = Instant::now() + Duration::from_secs(5);
            // SAFETY: only checks whether a process exists.
            while unsafe { libc::kill(grandchild, 0) } == 0 {
                assert!(
                    Instant::now() < deadline,
                    "the child of the stopped process is still running"
                );
                thread::sleep(Duration::from_millis(50));
            }
        }

        #[test]
        fn a_line_written_to_the_process_comes_back_as_an_event() {
            // Arrange: a process that echoes what it is given, started through the login shell.
            let dir = tempfile::tempdir().expect("directory");
            let agents = Agents::default();
            let (sink, events) = collector();
            let command = login_shell_command(Path::new("/bin/sh"), dir.path(), &["cat".to_string()]);
            agents.launch(1, 0, command, Policy::Claude, sink).expect("launched");

            // Act
            agents.write(1, r#"{"type":"user"}"#).expect("written");
            let seen = wait_for(&events, |event| matches!(event, Event::Line { .. }));
            agents.stop(1, 0);

            // Assert
            assert_eq!(
                seen,
                [Event::Line {
                    id: 1,
                    line: r#"{"type":"user"}"#.to_string()
                }]
            );
            assert!(agents.write(1, "{}").is_err(), "a stopped process takes no more input");
            agents.stop_all_and_wait();
            assert!(
                !events.lock().expect("events lock").iter().any(exited),
                "a stopped process reports no exit"
            );
        }

        #[test]
        fn the_process_starts_in_the_working_directory() {
            let dir = tempfile::tempdir().expect("directory");
            let agents = Agents::default();
            let (sink, events) = collector();
            let command = login_shell_command(Path::new("/bin/sh"), dir.path(), &["pwd".to_string()]);

            agents.launch(1, 0, command, Policy::Claude, sink).expect("launched");
            let seen = wait_for(&events, exited);

            // Nothing the shell's startup files print gets in; only the command's output arrives.
            let [Event::Line { line, .. }, Event::Exit { code: Some(0), .. }] = seen.as_slice() else {
                panic!("unexpected events: {seen:?}");
            };
            assert_eq!(
                fs::canonicalize(line).expect("printed directory"),
                fs::canonicalize(dir.path()).expect("working directory")
            );
        }

        #[test]
        fn a_start_that_arrives_after_its_stop_is_refused() {
            // Arrange: the stop arrives before the start.
            let agents = Agents::default();
            let (sink, events) = collector();
            agents.stop(1, 0);
            let counted = agents.0.lock().expect("agent lock").highest_id;

            // Act
            let late = agents.launch(1, 0, shell("echo started"), Policy::Claude, Arc::clone(&sink));
            let other = agents.launch(2, 0, shell("echo started"), Policy::Claude, sink);

            // Assert: the stopped id does not start, another does, and the stopped id counts as used.
            assert!(late.is_err());
            assert!(other.is_ok());
            assert_eq!(counted, 1);
            let seen = wait_for(&events, exited);
            assert!(
                seen.iter().all(|event| !matches!(event, Event::Line { id: 1, .. })),
                "{seen:?}"
            );
        }

        #[test]
        fn colors_are_removed_from_the_errors_of_the_process() {
            let agents = Agents::default();
            let (sink, events) = collector();
            let command = shell("printf '\\033[31mERROR\\033[0m tool disabled\\n' >&2");

            agents.launch(1, 0, command, Policy::Claude, sink).expect("launched");
            let seen = wait_for(&events, exited);

            assert_eq!(
                seen.first(),
                Some(&Event::Stderr {
                    id: 1,
                    line: "ERROR tool disabled".to_string()
                })
            );
        }

        #[test]
        fn the_exit_is_reported_while_a_grandchild_keeps_stderr_open() {
            // Arrange: ends with a failure, leaving a grandchild holding standard error (not standard output). The
            // grandchild's id comes on standard error.
            let agents = Agents::default();
            let (sink, events) = collector();
            let command = shell("sleep 30 >/dev/null & echo $! >&2; exit 3");

            // Act
            let started = Instant::now();
            agents.launch(1, 0, command, Policy::Claude, sink).expect("launched");
            let seen = wait_for(&events, exited);

            // Assert: the exit arrives without waiting for the grandchild…
            assert_eq!(seen.last(), Some(&Event::Exit { id: 1, code: Some(3) }));
            assert!(started.elapsed() < Duration::from_secs(4));
            let seen = wait_for(&events, |event| matches!(event, Event::Stderr { .. }));
            let Some(Event::Stderr { line, .. }) = seen.iter().find(|event| matches!(event, Event::Stderr { .. }))
            else {
                panic!("unexpected events: {seen:?}");
            };
            let grandchild: libc::pid_t = line.trim().parse().expect("a process id");
            // …and the grandchild does not outlive the agent, though nothing stopped the agent.
            let deadline = Instant::now() + Duration::from_secs(5);
            // SAFETY: only checks whether a process exists.
            while unsafe { libc::kill(grandchild, 0) } == 0 {
                assert!(Instant::now() < deadline, "the grandchild outlived the agent");
                thread::sleep(Duration::from_millis(50));
            }
            agents.stop_all_and_wait();
        }

        #[test]
        fn a_start_requested_before_a_reset_is_refused() {
            // Arrange
            let agents = Agents::default();
            let (sink, events) = collector();
            agents
                .launch(1, 0, shell("sleep 30"), Policy::Claude, Arc::clone(&sink))
                .expect("launched");

            // Act: a new quick chat. A start sent for the previous one arrives late.
            let reset = agents.reset();
            let late = agents.launch(2, 0, shell("sleep 30"), Policy::Claude, sink);

            // Assert
            assert_eq!((reset.highest_id, reset.generation), (1, 1));
            assert!(late.is_err());
            agents.stop_all_and_wait();
            assert!(events.lock().expect("events lock").is_empty());
        }

        #[test]
        fn a_stop_sent_before_a_reset_does_not_reach_a_process_started_after_it() {
            // Arrange: a process started after a reset.
            let agents = Agents::default();
            let (sink, _) = collector();
            let generation = agents.reset().generation;
            agents
                .launch(1, generation, shell("cat"), Policy::Claude, sink)
                .expect("launched");

            // Act: a stop sent before the reset arrives late.
            agents.stop(1, generation - 1);
            let after_stale_stop = agents.write(1, r#"{"type":"user"}"#);
            agents.stop(1, generation);
            let after_stop = agents.write(1, r#"{"type":"user"}"#);

            // Assert
            assert!(after_stale_stop.is_ok());
            assert!(after_stop.is_err());
            agents.stop_all_and_wait();
        }

        #[test]
        fn quitting_does_not_wait_for_a_process_that_ignores_the_request_to_stop() {
            let agents = Agents::default();
            let (sink, _) = collector();
            agents
                .launch(1, 0, shell("trap '' TERM; sleep 30"), Policy::Claude, sink)
                .expect("launched");
            // Let the trap take effect.
            thread::sleep(Duration::from_millis(300));

            let started = Instant::now();
            agents.stop_all_and_wait();

            assert!(started.elapsed() < EXIT_TIMEOUT * 2 + Duration::from_secs(1));
        }
    }
}
