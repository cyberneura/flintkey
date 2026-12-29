//! Quick chat's AI (Claude Code, Codex or fm) as a child process, with its standard input and output relayed to the
//! chat window. The output is not interpreted here; the page's chat engine (`vendor/beckwell-ai-chat`) reads it.
//! Ported from Kayoiji's text pad (`textpad/src-tauri/src/agent.rs`, Cyberneura, MIT), which is based on Astragal's
//! `agent_process.rs`.
//!
//! Claude Code and Codex run for the whole conversation and exchange one JSON value per line. fm (Apple Foundation
//! Models, the model on the Mac) is started once per message and prints its answer as text; the conversation
//! continues through the transcript file fm writes. fm has no tools, so there is nothing to contain: it gets the
//! message on its standard input and nothing else from the page.
//!
//! What keeps the agent contained (see "Quick chat" in `docs/design.md`):
//! - Claude Code runs with its sandbox on (it refuses to start without it), with no retry outside it, in the `default`
//!   permission mode (`--permission-mode default` with `--permission-prompt-tool stdio`): it reads files and runs some
//!   read-only commands without asking; edits and other commands ask in the window; shell commands run sandboxed.
//!   Not on Windows, where the sandbox is not available. The user can turn the sandbox off in the settings window
//!   (`quick_chat.sandbox: false`); the permission mode and the prompts in the window stay.
//! - Codex runs in its `read-only` sandbox with approval `never`, and with the `CODEX_HOME` whose config was read.
//! - Unless `quick_chat.inherit` is on, neither loads the user's own CLI settings: those can run things outside the
//!   sandbox (MCP tools, hooks, Claude Code's `sandbox.excludedCommands`, Codex's `~/.codex/rules`).
//! - The CLI, model, `inherit` and `sandbox` come from the settings, never from the page, and every line the page writes is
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
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use flintkey_core::Os;
use flintkey_core::chat::Provider;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// The label of the chat window, which receives the events.
pub const CHAT: &str = "chat";

/// How long a process asked to stop gets before it is killed.
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);
/// How long standard error is waited for after a process ended, before its exit is reported.
const STDERR_TIMEOUT: Duration = Duration::from_secs(1);
/// How long the reader of standard output may wait for more output after a process ended, before its exit is reported.
const STDOUT_TIMEOUT: Duration = Duration::from_secs(1);
/// The most standard output is waited for after a process ended, even while output keeps coming.
const STDOUT_LIMIT: Duration = Duration::from_secs(5);
/// How often a running process is looked at to notice that it ended.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Apple's command, by its full path: other tools are called `fm` too, and one of them could come first on the PATH.
pub const FM: &str = "/usr/bin/fm";
/// What `fm` exits with when Apple's terms have not been agreed to on this Mac.
pub const FM_NOT_AGREED: i32 = 69;

const EVENT_LINE: &str = "agent_event";
const EVENT_CHUNK: &str = "agent_chunk";
const EVENT_STDERR: &str = "agent_stderr";
const EVENT_EXIT: &str = "agent_exit";

/// Settings passed to Claude Code. With `sandbox` (the default), Bash runs only inside the sandbox, and Claude Code
/// refuses to start when the sandbox is unavailable. Nothing may be retried outside it, and even sandboxed commands
/// other than reading ones ask for permission in the window.
///
/// Without it (`quick_chat.sandbox: false`, which the user turns off in the settings window), the sandbox is turned
/// off explicitly, so a sandbox the user's own settings turn on (with `inherit`) does not apply either: what the chat
/// shows is what runs. The permission mode stays `default` ([`claude_arguments`]), so commands other than reading ones
/// still ask in the window before they run.
fn claude_settings(sandbox: bool) -> String {
    let sandbox = if sandbox {
        serde_json::json!({
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": false,
        })
    } else {
        serde_json::json!({ "enabled": false })
    };
    serde_json::json!({ "sandbox": sandbox }).to_string()
}

struct Process {
    child: Child,
    /// `None` for fm: its message is written when it starts, and its input is closed.
    stdin: Option<Arc<Mutex<ChildStdin>>>,
    /// What the page may write to it (see [`checked_line`]).
    policy: Policy,
}

/// The rules for the lines the page writes to a process. The page is not trusted to keep the agent contained: what
/// would loosen it is refused or overwritten here.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Policy {
    Claude,
    /// `model`: the model from the settings, put into `thread/start` and `thread/resume` (empty leaves Codex's own).
    /// `instructions`: put there as `developerInstructions` (empty sends none).
    Codex {
        model: String,
        instructions: String,
    },
    /// fm: the page writes nothing to it.
    Fm,
}

/// How a process's standard output is read.
enum Output {
    /// One JSON value per line. Standard error goes to the window as it arrives.
    Lines,
    /// The answer as text. Standard error goes to the window only if the process fails.
    Text,
}

impl Output {
    fn of(policy: &Policy) -> Output {
        match policy {
            Policy::Fm => Output::Text,
            Policy::Claude | Policy::Codex { .. } => Output::Lines,
        }
    }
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
    /// Where fm's transcripts are kept while the app runs: one file per conversation, removed when the conversation
    /// is stopped (New chat), when the chat is reset and when the app quits.
    transcripts: PathBuf,
    /// The fm conversations begun since the last reset. A message for any other number is refused.
    conversations: HashSet<u32>,
}

/// The running agent processes, shared with the threads that read their output.
#[derive(Clone)]
pub struct Agents(Arc<Mutex<Processes>>);

impl Default for Agents {
    fn default() -> Self {
        Self::with_transcripts(std::env::temp_dir().join(format!("flintkey-chat-{}", std::process::id())))
    }
}

/// What a child process wrote, and its end. Handed to the page as an event of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    /// A line of standard output (JSON).
    Line {
        id: u32,
        line: String,
    },
    /// More of the text on standard output.
    Chunk {
        id: u32,
        text: String,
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
struct Chunk {
    id: u32,
    text: String,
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
            Event::Chunk { id, text } => app.emit_to(CHAT, EVENT_CHUNK, Chunk { id, text }),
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
        let _ = fs::remove_dir_all(self.transcripts());
    }

    fn with_transcripts(transcripts: PathBuf) -> Self {
        Self(Arc::new(Mutex::new(Processes {
            transcripts,
            ..Processes::default()
        })))
    }

    fn transcripts(&self) -> PathBuf {
        self.0.lock().expect("agent lock").transcripts.clone()
    }

    /// The command that answers one message of fm conversation `conversation` as process `turn`, continuing from the
    /// conversation's transcript when it has one, and the file fm saves this turn's transcript to. That file becomes
    /// the conversation's only through [`Agents::finish_turn`], so an answer that was stopped or failed is never
    /// continued from, even if fm got to save it. fm leads a process group of its own on Unix, like the agents, so
    /// stopping it works the same way.
    fn fm_command(
        &self,
        program: &str,
        model: &str,
        conversation: u32,
        turn: u32,
    ) -> Result<(Command, PathBuf), String> {
        let folder = {
            let processes = self.0.lock().expect("agent lock");
            if !processes.conversations.contains(&conversation) {
                return Err("This conversation is over; use New chat".to_string());
            }
            processes.transcripts.clone()
        };
        fs::create_dir_all(&folder).map_err(|error| format!("Could not create {}: {error}", folder.display()))?;
        let transcript = transcript_of(&folder, conversation);
        let saved = folder.join(format!("{conversation}.turn-{turn}.json"));
        let mut command = Command::new(program);
        command
            .args(fm_arguments(
                model,
                &saved,
                transcript.exists().then_some(transcript.as_path()),
            ))
            .current_dir(&folder);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        Ok((command, saved))
    }

    /// The fm process of `turn` ended by itself with `code`: what it saved to `saved` becomes the transcript of
    /// `conversation` when it succeeded, the turn was not stopped and the conversation is still going; otherwise it is
    /// thrown away. A stop can arrive after the process ended, while its last output is relayed, so it is looked at here,
    /// under the same lock as the stop.
    fn finish_turn(&self, conversation: u32, turn: u32, saved: &Path, code: Option<i32>) {
        let processes = self.0.lock().expect("agent lock");
        let kept = code == Some(0)
            && !processes.stopped.contains(&turn)
            && processes.conversations.contains(&conversation)
            && fs::rename(saved, transcript_of(&processes.transcripts, conversation)).is_ok();
        if !kept {
            let _ = fs::remove_file(saved);
        }
    }

    /// Stops every running process and forgets fm's conversations. Called when a new quick chat begins and when the
    /// chat window is closed.
    pub fn reset(&self) -> Reset {
        let mut processes = self.0.lock().expect("agent lock");
        stop_all(&mut processes);
        processes.conversations.clear();
        let _ = fs::remove_dir_all(&processes.transcripts);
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
                .map(|process| (process.stdin.clone(), process.policy.clone()))
                .ok_or(format!("agent process {id} not found"))?
        };
        let stdin = stdin.ok_or("This AI takes its message when it starts, not afterwards")?;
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
        // An fm conversation that is over is forgotten: its transcript, and whatever its turns saved.
        if processes.conversations.remove(&id) {
            let prefix = format!("{id}.");
            for entry in fs::read_dir(&processes.transcripts).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = fs::remove_file(entry.path());
                }
            }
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
        Policy::Fm => return refused("fm takes its message when it starts, and nothing after"),
        Policy::Codex { model, instructions } => {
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
                        params.remove("developerInstructions");
                        if !instructions.is_empty() {
                            params.insert("developerInstructions".into(), instructions.clone().into());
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

/// Joins a UTF-8 character split between two reads before handing the text on.
#[derive(Default)]
struct Utf8Chunks {
    pending: Vec<u8>,
}

impl Utf8Chunks {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let complete = match std::str::from_utf8(&self.pending) {
            Ok(_) => self.pending.len(),
            // The end is cut in the middle of a character: wait for the rest.
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            // An invalid byte in the middle: waiting will not mend it, so it is replaced.
            Err(_) => self.pending.len(),
        };
        let text = String::from_utf8_lossy(&self.pending[..complete]).into_owned();
        self.pending.drain(..complete);
        text
    }
}

/// Reads text as it arrives, in pieces that never split a character.
fn for_each_chunk(mut reader: impl Read, mut on_chunk: impl FnMut(String)) {
    let mut chunks = Utf8Chunks::default();
    let mut buffer = [0u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let text = chunks.push(&buffer[..read]);
                if !text.is_empty() {
                    on_chunk(text);
                }
            }
        }
    }
}

/// Reads line by line. A line with invalid UTF-8 is repaired on its own instead of stopping the relay.
/// Reads from `inner`, noting in `waiting` when a read began to wait for data, so that waiting for output can be told
/// apart from relaying what was read.
struct Watched<R> {
    inner: R,
    waiting: Arc<Mutex<Option<Instant>>>,
}

impl<R: Read> Read for Watched<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        *self.waiting.lock().expect("waiting lock") = Some(Instant::now());
        let read = self.inner.read(buffer);
        *self.waiting.lock().expect("waiting lock") = None;
        read
    }
}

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
///
/// `config_dir` (Flintkey's configuration folder) is added to the folders Claude Code works in, and `instructions`
/// (see [`crate::chat_guide`]) to its system prompt, so it can answer about the user's setup and add commands. Writing
/// there still asks in the window.
fn claude_arguments(model: &str, inherit: bool, sandbox: bool, config_dir: &Path, instructions: &str) -> Vec<String> {
    let settings = claude_settings(sandbox);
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
    arguments.extend([
        "--add-dir".to_string(),
        config_dir.to_string_lossy().into_owned(),
        "--append-system-prompt".to_string(),
        instructions.to_string(),
    ]);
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

/// Whether the CLI can run (contained) on this OS. Claude Code's sandbox (which it is told to require) is not available
/// on Windows, and fm is a command of macOS.
fn check_supported(provider: Provider, os: Os) -> Result<(), String> {
    if os == Os::Windows && provider == Provider::Claude {
        return Err("Claude Code's sandbox is not available on Windows; use `provider: codex`".to_string());
    }
    if !provider.runs_on(os) {
        return Err(
            "fm (Apple Foundation Models) is a command of macOS 27 and later; choose another `provider`".to_string(),
        );
    }
    Ok(())
}

fn transcript_of(folder: &Path, conversation: u32) -> PathBuf {
    folder.join(format!("{conversation}.json"))
}

/// The arguments of one `fm respond`. The message goes through standard input: given a prompt argument as well, fm
/// drops its input without a word. `save`: where fm writes the transcript when it has answered. `resume`: the
/// transcript to continue from, when the conversation has one.
fn fm_arguments(model: &str, save: &Path, resume: Option<&Path>) -> Vec<String> {
    let mut arguments = vec!["respond".to_string()];
    if !model.is_empty() {
        arguments.extend(["--model".to_string(), model.to_string()]);
    }
    arguments.extend(["--save-transcript".to_string(), save.to_string_lossy().into_owned()]);
    if let Some(resume) = resume {
        arguments.extend(["--resume".to_string(), resume.to_string_lossy().into_owned()]);
    }
    arguments
}

/// `sink`, with the end of an fm turn settling what the turn saved ([`Agents::finish_turn`]) before the window hears
/// of it, so the next message already continues from it.
fn fm_sink(agents: &Agents, conversation: u32, saved: PathBuf, sink: Sink) -> Sink {
    let agents = agents.clone();
    Arc::new(move |event| {
        if let Event::Exit { id, code } = &event {
            agents.finish_turn(conversation, *id, &saved, *code);
        }
        sink(event);
    })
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

/// A one-shot `codex exec` (quick translation), contained like the chat's isolated Codex: `exec_arguments` (starting
/// `codex exec`) with the features that run things turned off, `notify` cleared and every MCP server Codex could
/// load from `cwd` turned off by name, started with the `CODEX_HOME` whose config was read. Refused, like the chat,
/// when a config cannot be read or a server cannot be named.
pub fn isolated_codex_process(cwd: &Path, exec_arguments: &[String]) -> Result<flintkey_core::launch::Process, String> {
    let home = codex_home();
    // The chat's errors point at its own setting; quick translation has none like it.
    let servers = codex_mcp_servers(&home.join("config.toml"), cwd).map_err(|error| {
        error
            .replace(
                "set `quick_chat.inherit: true` to use your Codex settings",
                "choose another `quick_translate.provider`",
            )
            .replace(
                "fix it, or set `quick_chat.inherit: true`",
                "fix it, or choose another `quick_translate.provider`",
            )
    })?;
    let isolation = codex_arguments(false, &servers);
    let arguments: Vec<String> = exec_arguments[..2]
        .iter()
        // After `codex app-server`: the options that isolate it, which `codex exec` takes too.
        .chain(&isolation[2..])
        .chain(&exec_arguments[2..])
        .cloned()
        .collect();
    let vars = vec![("CODEX_HOME".to_string(), home.to_string_lossy().into_owned())];
    Ok(cli_process(cwd, &arguments, &vars))
}

/// A CLI (`arguments[0]`) as a process to run to its end rather than talk to (quick translation): started the way
/// the agents are, so it is found on the PATH the user's login shell has, with `vars` in its environment.
pub fn cli_process(cwd: &Path, arguments: &[String], vars: &[(String, String)]) -> flintkey_core::launch::Process {
    let command = agent_command(cwd, arguments, vars);
    flintkey_core::launch::Process {
        program: command.get_program().to_string_lossy().into_owned(),
        args: command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect(),
        cwd: Some(cwd.to_path_buf()),
        // On Unix they are set by `env` after the login shell's startup files; elsewhere the process gets them.
        env: if cfg!(unix) { Vec::new() } else { vars.to_vec() },
    }
}

impl Agents {
    /// Takes `id` for a conversation that has no process of its own (fm's), with the same checks a start gets.
    fn claim(&self, id: u32, generation: u64) -> Result<(), String> {
        let mut processes = self.0.lock().expect("agent lock");
        Self::accept(&mut processes, id, generation)?;
        processes.conversations.insert(id);
        Ok(())
    }

    /// Whether a process (or conversation) numbered `id` may start now. Marks the id as used.
    fn accept(processes: &mut Processes, id: u32, generation: u64) -> Result<(), String> {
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
        Ok(())
    }

    /// Starts a child process, puts it in the list and begins relaying its output. With `input`, that text is written
    /// to its standard input, which is then closed.
    fn launch(
        &self,
        id: u32,
        generation: u64,
        mut command: Command,
        policy: Policy,
        input: Option<String>,
        sink: Sink,
    ) -> Result<(), String> {
        let output = Output::of(&policy);
        // Hold the lock from checking the generation until the process is in the list: a stop-all running in between
        // would not find it.
        let (stdin, stdout, stderr) = {
            let mut processes = self.0.lock().expect("agent lock");
            Self::accept(&mut processes, id, generation)?;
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
            let stdin = Arc::new(Mutex::new(stdin));
            processes.map.insert(
                id,
                Process {
                    child,
                    stdin: input.is_none().then(|| Arc::clone(&stdin)),
                    policy,
                },
            );
            (stdin, stdout, stderr)
        };

        if let Some(input) = input {
            // Dropping `stdin` when written closes it; until then the process waits for the end of its input.
            thread::spawn(move || {
                let mut stdin = stdin.lock().expect("stdin lock");
                let _ = stdin.write_all(input.as_bytes());
            });
        }

        let live = matches!(output, Output::Lines);
        let report = Arc::clone(&sink);
        let (keep, kept) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for_each_line(stderr, |line| {
                if live {
                    report(Event::Stderr {
                        id,
                        line: strip_ansi(&line),
                    });
                } else {
                    let _ = keep.send(line);
                }
            });
        });

        // Standard output is read on a thread of its own, which drops `done` at the end of the output. The process is
        // watched from the thread below, so its end is noticed even while something it started keeps standard output
        // open. `waiting` tells that thread whether the reader is waiting for more output or still relaying some.
        let (done, output_done) = std::sync::mpsc::channel::<()>();
        let waiting = Arc::new(Mutex::new(None));
        let stdout = Watched {
            inner: stdout,
            waiting: Arc::clone(&waiting),
        };
        let relay = Arc::clone(&sink);
        thread::spawn(move || {
            let _done = done;
            match output {
                Output::Lines => for_each_line(stdout, |line| relay(Event::Line { id, line })),
                Output::Text => for_each_chunk(stdout, |text| relay(Event::Chunk { id, text })),
            }
        });

        let processes = Arc::clone(&self.0);
        thread::spawn(move || {
            // When standard output ended while the process still runs. Keep it in the list (so it can be stopped) until
            // it has ended, and end it from here after the grace period.
            let mut output_ended: Option<Instant> = None;
            let code = loop {
                let mut processes = processes.lock().expect("agent lock");
                // Not in the list: whoever stopped it cleans up, and no exit is reported.
                let Some(process) = processes.map.get_mut(&id) else {
                    return;
                };
                match process.child.try_wait() {
                    Ok(Some(status)) => {
                        let process = processes.map.remove(&id).expect("found above");
                        // The agent ended by itself. A tool or MCP server it started may still run, holding standard
                        // output or not; once out of the list, nothing else would find its group. The group id is the
                        // agent's id (`process_group(0)`), and it cannot have been reused while a member is left; with
                        // none left the signal normally fails harmlessly (the id was freed just now, so it is unlikely to
                        // have been taken again). Killing them also closes the pipes they held, so the readers come to
                        // the end of what the agent wrote.
                        #[cfg(unix)]
                        signal_group(&process.child, libc::SIGKILL);
                        #[cfg(not(unix))]
                        drop(process);
                        break status.code();
                    }
                    Ok(None) if output_ended.is_none_or(|ended| ended.elapsed() < EXIT_TIMEOUT) => {}
                    _ => {
                        if let Some(process) = processes.map.remove(&id) {
                            terminate(&mut processes, process);
                        }
                        break None;
                    }
                }
                drop(processes);
                if output_ended.is_some() {
                    thread::sleep(POLL_INTERVAL);
                } else if let Err(RecvTimeoutError::Disconnected) = output_done.recv_timeout(POLL_INTERVAL) {
                    // Wakes at the end of the output, or after the interval to look at the process again.
                    output_ended = Some(Instant::now());
                }
            };
            let exited = Instant::now();
            // What the process wrote to standard output before it ended may still be on its way, and the page shows
            // nothing that arrives after the exit: let the reader finish first. While it relays what it has read, it is
            // waited for: what is left in the pipe is the agent's own output. Once it has waited for more output for
            // `STDOUT_TIMEOUT` since the end, something the process started holds standard output open (on Windows
            // nothing ends it; elsewhere one that left the group), and it is not waited for. `STDOUT_LIMIT` bounds the
            // whole wait, far above the time a pipe's buffer takes to relay, in case that process keeps writing.
            if output_ended.is_none() {
                loop {
                    if let Err(RecvTimeoutError::Disconnected) = output_done.recv_timeout(POLL_INTERVAL) {
                        break;
                    }
                    let quiet = waiting
                        .lock()
                        .expect("waiting lock")
                        .is_some_and(|since: Instant| since.max(exited).elapsed() >= STDOUT_TIMEOUT);
                    if quiet || exited.elapsed() >= STDOUT_LIMIT {
                        break;
                    }
                }
            }
            // Standard error is read on another thread, so its last lines may still be on their way, and the page shows
            // nothing that arrives after the exit: wait for that thread first. Bounded, as something the process started
            // may hold standard error open after it ended; the time is counted from the end, so it runs together with
            // the wait for standard output. A text process that succeeded shows none of it, so nothing is waited for.
            if live || code != Some(0) {
                let deadline = exited + STDERR_TIMEOUT;
                // Only a text process's lines come through here. A JSON process's went out as they arrived, and for it
                // this ends when its reader has. Lines already received are taken even when the time is up.
                while let Ok(line) = kept.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    sink(Event::Stderr {
                        id,
                        line: strip_ansi(&line),
                    });
                }
                if !live && code == Some(FM_NOT_AGREED) {
                    sink(Event::Stderr {
                        id,
                        line:
                            "fm needs Apple's terms agreed to on this Mac first: run `sudo fm license` in a terminal."
                                .to_string(),
                    });
                }
            }
            // Stopped while its last output was relayed: as for one stopped before, the page has moved on and an fm
            // turn must not be kept.
            {
                let processes = processes.lock().expect("agent lock");
                if processes.stopped.contains(&id) || processes.generation != generation {
                    return;
                }
            }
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
    /// False only for Claude Code started without its sandbox (`quick_chat.sandbox: false`). Codex is always in its
    /// read-only sandbox, and fm runs nothing.
    sandbox: bool,
}

/// `quick_chat` as the settings say now.
fn chat_settings(app: &AppHandle) -> Result<flintkey_core::chat::QuickChat, String> {
    app.state::<crate::AppState>()
        .session
        .lock()
        .unwrap()
        .settings()
        .quick_chat
        .clone()
        .ok_or_else(|| "Quick chat is not set up in settings.yaml".to_string())
}

/// Starts Claude Code or Codex as `quick_chat` in the settings says now: the CLI, the model, the folder and whether the
/// user's own CLI settings are loaded all come from there, never from the page. For fm no process starts here: each
/// message starts one ([`agent_respond`]), and `id` numbers the conversation.
#[tauri::command]
pub async fn agent_start(app: AppHandle, id: u32, generation: u64) -> Result<Started, String> {
    let state = app.state::<crate::AppState>();
    let chat = chat_settings(&app)?;
    check_supported(chat.provider, Os::current())?;
    let model = chat.model.trim().to_string();
    if chat.provider == Provider::Fm {
        app.state::<Agents>().claim(id, generation)?;
        return Ok(Started {
            provider: chat.provider,
            model,
            // fm has no settings of the user's to load.
            inherit: false,
            sandbox: true,
        });
    }
    let cwd = working_directory(chat.directory.as_deref(), &state.home, &state.state_dir)?;
    // Absolute: a relative `FLINTKEY_CONFIG_DIR` is the app's, and the agent runs in another folder.
    let config_dir = state.session.lock().unwrap().config_dir().to_path_buf();
    let config_dir = std::path::absolute(&config_dir).unwrap_or(config_dir);
    // Only named in the guide, so a binary that cannot be found does not keep the chat from starting.
    let binary = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("flintkey-desktop"));
    // So that `check` reads the folder the guide names, whatever the shell's startup files set.
    let config_var = (
        flintkey_core::paths::CONFIG_DIR_ENV.to_string(),
        config_dir.to_string_lossy().into_owned(),
    );
    let machine = crate::chat_guide::Machine {
        config_dir: &config_dir,
        binary: &binary,
        version: env!("CARGO_PKG_VERSION"),
    };
    let (arguments, vars, policy) = match chat.provider {
        Provider::Fm => unreachable!("answered above"),
        Provider::Claude => {
            let instructions = crate::chat_guide::instructions(&machine, crate::chat_guide::Access::ReadWrite);
            (
                claude_arguments(&model, chat.inherit, chat.sandbox, &config_dir, &instructions),
                vec![config_var],
                Policy::Claude,
            )
        }
        Provider::Codex => {
            let policy = Policy::Codex {
                model: model.clone(),
                // With the user's settings, `developerInstructions` would replace those of their config.
                instructions: if chat.inherit {
                    String::new()
                } else {
                    crate::chat_guide::instructions(&machine, crate::chat_guide::Access::None)
                },
            };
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
        .launch(id, generation, command, policy, None, window_sink(&app))?;
    Ok(Started {
        provider: chat.provider,
        model,
        inherit: chat.inherit,
        sandbox: chat.provider != Provider::Claude || chat.sandbox,
    })
}

/// Sends one message to fm: starts `fm respond` as process `id`, with `prompt` on its standard input. The answer
/// arrives as `agent_chunk` events and ends with `agent_exit`. Messages with the same `conversation` continue one
/// conversation, which must have been begun with [`agent_start`] and not stopped since. Refused unless the settings
/// say `provider: fm` now; the model comes from there too.
#[tauri::command]
pub async fn agent_respond(
    app: AppHandle,
    id: u32,
    generation: u64,
    conversation: u32,
    prompt: String,
) -> Result<(), String> {
    let chat = chat_settings(&app)?;
    if chat.provider != Provider::Fm {
        return Err("The chat's AI was changed in the settings; use New chat".to_string());
    }
    check_supported(chat.provider, Os::current())?;
    if !Path::new(FM).exists() {
        return Err(format!(
            "{FM} was not found. fm (Apple Foundation Models) is part of macOS 27 and later."
        ));
    }
    let agents = app.state::<Agents>();
    let (command, saved) = agents.fm_command(FM, chat.model.trim(), conversation, id)?;
    let sink = fm_sink(&agents, conversation, saved, window_sink(&app));
    agents.launch(id, generation, command, Policy::Fm, Some(prompt), sink)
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
        let arguments = claude_arguments("claude-sonnet-5-5", false, true, Path::new("/config"), "guide");
        let default_model = claude_arguments("", false, true, Path::new("/config"), "guide");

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
    fn claude_without_the_sandbox_turns_it_off_and_still_asks_for_permissions() {
        // Arrange / Act: also with the user's own settings, which may turn the sandbox on.
        for inherit in [false, true] {
            let arguments = claude_arguments("", inherit, false, Path::new("/config"), "guide");

            // Assert
            let settings = arguments
                .windows(2)
                .find(|pair| pair[0] == "--settings")
                .map(|pair| serde_json::from_str::<serde_json::Value>(&pair[1]).expect("settings are JSON"))
                .expect("settings are passed");
            assert_eq!(settings, serde_json::json!({ "sandbox": { "enabled": false } }));
            assert!(
                arguments
                    .windows(2)
                    .any(|pair| pair == ["--permission-mode", "default"])
            );
            assert!(
                arguments
                    .windows(2)
                    .any(|pair| pair == ["--permission-prompt-tool", "stdio"])
            );
            assert!(!arguments.iter().any(|argument| argument.contains("dangerously")));
        }
    }

    #[test]
    fn claude_reads_the_users_settings_and_mcp_servers_only_when_asked_to() {
        let has = |arguments: &[String], flag: &str| arguments.iter().any(|argument| argument == flag);

        let isolated = claude_arguments("", false, true, Path::new("/config"), "guide");
        let inherited = claude_arguments("", true, true, Path::new("/config"), "guide");

        assert!(isolated.windows(2).any(|pair| pair == ["--setting-sources", ""]));
        assert!(has(&isolated, "--strict-mcp-config"));
        assert!(!has(&inherited, "--setting-sources") && !has(&inherited, "--strict-mcp-config"));
        // The sandbox is on either way.
        assert!(has(&isolated, "--settings") && has(&inherited, "--settings"));
    }

    #[test]
    fn claude_gets_the_flintkey_guide_and_the_configuration_folder() {
        // Arrange / Act
        let arguments = claude_arguments("", false, true, Path::new("/home/me/.config/flintkey"), "the guide");

        // Assert
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--append-system-prompt", "the guide"])
        );
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--add-dir", "/home/me/.config/flintkey"])
        );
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
            instructions: "guide".into(),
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
                "sandbox": "read-only", "approvalPolicy": "never", "model": "gpt-6.2-sol",
                "developerInstructions": "guide"
            })
        );
        assert_eq!(
            resume["params"],
            serde_json::json!({
                "threadId": "t", "sandbox": "read-only", "approvalPolicy": "never", "model": "gpt-6.2-sol",
                "developerInstructions": "guide"
            })
        );
        let no_model = checked(
            &Policy::Codex {
                model: String::new(),
                instructions: String::new(),
            },
            serde_json::json!({
                "id": 1, "method": "thread/start", "params": { "model": "x", "developerInstructions": "x" }
            }),
        )
        .unwrap();
        assert!(no_model["params"].get("model").is_none());
        assert!(no_model["params"].get("developerInstructions").is_none());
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
    fn fm_takes_nothing_from_the_page_after_it_started() {
        let user = serde_json::json!({ "type": "user", "message": { "role": "user", "content": "hi" } });
        assert!(checked(&Policy::Fm, user).is_err());
    }

    #[test]
    fn text_split_inside_a_character_is_joined_before_it_is_handed_on() {
        // Arrange: "あ" is three bytes.
        let bytes = "aあb".as_bytes();
        let mut chunks = Utf8Chunks::default();

        // Act
        let first = chunks.push(&bytes[..2]);
        let second = chunks.push(&bytes[2..]);
        let invalid = Utf8Chunks::default().push(b"a\xffb");

        // Assert
        assert_eq!((first.as_str(), second.as_str()), ("a", "あb"));
        assert_eq!(invalid, "a\u{fffd}b");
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
            check_supported(Provider::Claude, Os::Windows)
                .unwrap_err()
                .contains("use `provider: codex`")
        );
        assert_eq!(check_supported(Provider::Codex, Os::Windows), Ok(()));
        assert_eq!(check_supported(Provider::Claude, Os::Macos), Ok(()));
        assert_eq!(check_supported(Provider::Fm, Os::Macos), Ok(()));
        for os in [Os::Windows, Os::Linux] {
            assert!(
                check_supported(Provider::Fm, os).unwrap_err().contains("macOS 27"),
                "{os:?}"
            );
        }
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

            agents
                .launch(1, 0, command, Policy::Claude, None, sink)
                .expect("launched");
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
                .launch(1, 0, shell("sleep 30 & echo $!; wait"), Policy::Claude, None, sink)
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
            agents
                .launch(1, 0, command, Policy::Claude, None, sink)
                .expect("launched");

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

            agents
                .launch(1, 0, command, Policy::Claude, None, sink)
                .expect("launched");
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
            let late = agents.launch(1, 0, shell("echo started"), Policy::Claude, None, Arc::clone(&sink));
            let other = agents.launch(2, 0, shell("echo started"), Policy::Claude, None, sink);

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

            agents
                .launch(1, 0, command, Policy::Claude, None, sink)
                .expect("launched");
            let seen = wait_for(&events, |event| matches!(event, Event::Stderr { .. }));

            assert!(
                seen.contains(&Event::Stderr {
                    id: 1,
                    line: "ERROR tool disabled".to_string()
                }),
                "{seen:?}"
            );
        }

        /// Collects events like [`collector`], but an error line is held back for as long as `held` says.
        fn slow_errors(held: impl Fn() + Send + Sync + 'static) -> (Sink, Arc<Mutex<Vec<Event>>>) {
            let events = Arc::new(Mutex::new(Vec::new()));
            let collected = Arc::clone(&events);
            let sink: Sink = Arc::new(move |event| {
                if matches!(event, Event::Stderr { .. }) {
                    held();
                }
                collected.lock().expect("events lock").push(event);
            });
            (sink, events)
        }

        #[test]
        fn the_errors_of_the_process_are_reported_before_its_exit() {
            // A machine busy enough to hold the error line past `STDERR_TIMEOUT` gets the exit first with the code as it
            // should be, so a run that took that long says nothing and is tried again.
            for id in 1..=5 {
                // Arrange: the error line is still on its way when the process has ended.
                let agents = Agents::default();
                let (sink, events) = slow_errors(|| thread::sleep(Duration::from_millis(300)));
                let command = shell("echo 'not signed in' >&2; exit 1");

                // Act
                let started = Instant::now();
                agents
                    .launch(id, 0, command, Policy::Claude, None, sink)
                    .expect("launched");
                let seen = wait_for(&events, exited);

                // Assert
                if started.elapsed() < STDERR_TIMEOUT {
                    assert_eq!(
                        seen,
                        [
                            Event::Stderr {
                                id,
                                line: "not signed in".to_string()
                            },
                            Event::Exit { id, code: Some(1) }
                        ]
                    );
                    return;
                }
            }
            panic!("every run took longer than the time given to standard error");
        }

        #[test]
        fn the_exit_does_not_wait_for_errors_that_never_arrive() {
            // Arrange: the error line is held until the test lets it go, as when something keeps standard error open.
            let agents = Agents::default();
            let (release, released) = std::sync::mpsc::channel::<()>();
            let released = Mutex::new(released);
            let (sink, events) = slow_errors(move || {
                let _ = released.lock().expect("release lock").recv();
            });

            // Act
            let started = Instant::now();
            agents
                .launch(1, 0, shell("echo late >&2; exit 1"), Policy::Claude, None, sink)
                .expect("launched");
            let seen = wait_for(&events, exited);
            let waited = started.elapsed();
            drop(release);

            // Assert: the exit came alone, after the time given to standard error and not much more.
            assert_eq!(seen, [Event::Exit { id: 1, code: Some(1) }]);
            assert!(waited >= STDERR_TIMEOUT, "{waited:?}");
            assert!(waited < STDERR_TIMEOUT + Duration::from_secs(5), "{waited:?}");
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
            agents
                .launch(1, 0, command, Policy::Claude, None, sink)
                .expect("launched");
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

        /// Whether the process numbered `pid` still exists, waiting up to 5 seconds for it to end.
        fn outlives(pid: libc::pid_t) -> bool {
            let deadline = Instant::now() + Duration::from_secs(5);
            // SAFETY: only checks whether a process exists.
            while unsafe { libc::kill(pid, 0) } == 0 {
                if Instant::now() >= deadline {
                    return true;
                }
                thread::sleep(Duration::from_millis(50));
            }
            false
        }

        #[test]
        fn the_exit_is_reported_while_a_grandchild_keeps_stdout_open() {
            // Arrange: the agent ends, leaving a grandchild holding standard output. The grandchild's id comes on
            // standard error.
            let agents = Agents::default();
            let (sink, events) = collector();
            let command = shell("sleep 30 2>/dev/null & echo $! >&2; exit 7");

            // Act
            let started = Instant::now();
            agents
                .launch(1, 0, command, Policy::Claude, None, sink)
                .expect("launched");
            let seen = wait_for(&events, exited);

            // Assert: the exit arrives without waiting for the grandchild, after the error line…
            assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
            let [Event::Stderr { line, .. }, Event::Exit { code: Some(7), .. }] = seen.as_slice() else {
                panic!("unexpected events: {seen:?}");
            };
            let grandchild: libc::pid_t = line.trim().parse().expect("a process id");
            // …and the grandchild does not outlive the agent.
            assert!(!outlives(grandchild), "the grandchild outlived the agent");
        }

        #[test]
        fn the_output_of_the_agent_comes_before_its_exit_while_a_grandchild_keeps_stdout_open() {
            // Arrange: each line takes longer to reach the window than the reader may wait for more output, so the
            // exit has to wait for the lines being relayed, not for a time.
            let agents = Agents::default();
            let events = Arc::new(Mutex::new(Vec::new()));
            let collected = Arc::clone(&events);
            let sink: Sink = Arc::new(move |event| {
                if matches!(event, Event::Line { .. }) {
                    thread::sleep(STDOUT_TIMEOUT + Duration::from_millis(200));
                }
                collected.lock().expect("events lock").push(event);
            });
            let command = shell("printf 'first\\nsecond\\n'; sleep 30 2>/dev/null & exit 0");

            // Act
            agents
                .launch(1, 0, command, Policy::Claude, None, sink)
                .expect("launched");
            let seen = wait_for(&events, exited);

            // Assert
            assert_eq!(
                seen,
                [
                    Event::Line {
                        id: 1,
                        line: "first".to_string()
                    },
                    Event::Line {
                        id: 1,
                        line: "second".to_string()
                    },
                    Event::Exit { id: 1, code: Some(0) }
                ]
            );
        }

        #[test]
        fn the_exit_does_not_wait_for_a_process_that_left_the_group_and_keeps_stdout_open() {
            // Arrange: the grandchild starts a session of its own, so the kill of the agent's group does not reach it,
            // and it keeps standard output open. It writes its id to a file once out of the group, and the agent waits
            // for that before it ends.
            let dir = tempfile::tempdir().expect("temporary folder");
            let marker = dir.path().join("grandchild");
            let agents = Agents::default();
            let (sink, events) = collector();
            let command = shell(&format!(
                "perl -MPOSIX -e 'POSIX::setsid(); open(my $f, \">\", $ARGV[0]) or die; print $f $$; close $f; sleep 30' \
                 '{}' 2>/dev/null & while [ ! -s '{0}' ]; do sleep 0.05; done; echo before; exit 2",
                marker.display()
            ));

            // Act
            let started = Instant::now();
            agents
                .launch(1, 0, command, Policy::Claude, None, sink)
                .expect("launched");
            let seen = wait_for(&events, exited);
            let waited = started.elapsed();
            let grandchild: Option<libc::pid_t> = fs::read_to_string(&marker)
                .ok()
                .and_then(|text| text.trim().parse().ok());
            if let Some(grandchild) = grandchild {
                // SAFETY: only signals the process the test started.
                unsafe {
                    libc::kill(grandchild, libc::SIGKILL);
                }
            }

            // Assert: the line comes first, and the exit after the time given to standard output and not much more.
            assert!(grandchild.is_some(), "{seen:?}");
            assert!(
                seen.contains(&Event::Line {
                    id: 1,
                    line: "before".to_string()
                }),
                "{seen:?}"
            );
            assert_eq!(seen.last(), Some(&Event::Exit { id: 1, code: Some(2) }));
            assert!(waited >= STDOUT_TIMEOUT, "{waited:?}");
            assert!(waited < STDOUT_LIMIT + Duration::from_secs(5), "{waited:?}");
        }

        #[test]
        fn a_process_stopped_while_its_output_is_relayed_reports_no_exit() {
            // Arrange: the line is held on its way to the window until the test lets it go.
            let agents = Agents::default();
            let (release, released) = std::sync::mpsc::channel::<()>();
            let released = Mutex::new(released);
            let (entered, entering) = std::sync::mpsc::channel::<()>();
            let entered = Mutex::new(entered);
            let events = Arc::new(Mutex::new(Vec::new()));
            let collected = Arc::clone(&events);
            let sink: Sink = Arc::new(move |event| {
                if matches!(event, Event::Line { .. }) {
                    let _ = entered.lock().expect("entered lock").send(());
                    let _ = released.lock().expect("release lock").recv();
                }
                collected.lock().expect("events lock").push(event);
            });
            agents
                .launch(1, 0, shell("echo answer; exit 0"), Policy::Claude, None, sink)
                .expect("launched");
            entering
                .recv_timeout(Duration::from_secs(20))
                .expect("the line is on its way");
            // Wait until the process has ended and been taken out of the list.
            let deadline = Instant::now() + Duration::from_secs(20);
            while agents.0.lock().expect("agent lock").map.contains_key(&1) {
                assert!(Instant::now() < deadline, "the end of the process was not noticed");
                thread::sleep(Duration::from_millis(20));
            }

            // Act: stopped before the line reaches the window.
            agents.stop(1, 0);
            drop(release);

            // Assert: the line arrives, the exit does not.
            let seen = wait_for(&events, |event| matches!(event, Event::Line { .. }));
            thread::sleep(STDOUT_TIMEOUT);
            let seen_later = events.lock().expect("events lock").clone();
            assert_eq!(seen, seen_later);
            assert!(!seen_later.iter().any(exited), "{seen_later:?}");
        }

        #[test]
        fn a_start_requested_before_a_reset_is_refused() {
            // Arrange
            let agents = Agents::default();
            let (sink, events) = collector();
            agents
                .launch(1, 0, shell("sleep 30"), Policy::Claude, None, Arc::clone(&sink))
                .expect("launched");

            // Act: a new quick chat. A start sent for the previous one arrives late.
            let reset = agents.reset();
            let late = agents.launch(2, 0, shell("sleep 30"), Policy::Claude, None, sink);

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
                .launch(1, generation, shell("cat"), Policy::Claude, None, sink)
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
        fn a_one_shot_codex_is_contained_like_the_chats() {
            // Arrange
            let dir = tempfile::tempdir().expect("temp dir");
            let exec: Vec<String> = ["codex", "exec", "--sandbox", "read-only", "-"]
                .map(String::from)
                .to_vec();

            // Act
            let process = isolated_codex_process(dir.path(), &exec).expect("process");

            // Assert: `codex exec`, then every switch the isolated chat gets, then the caller's own arguments.
            let at = |argument: &str| {
                process
                    .args
                    .iter()
                    .position(|found| found == argument)
                    .unwrap_or_else(|| panic!("{argument} is missing: {:?}", process.args))
            };
            let exec_at = at("exec");
            assert_eq!(process.args[exec_at - 1], "codex");
            for feature in CODEX_ISOLATED_FEATURES {
                let feature_at = at(feature);
                assert_eq!(process.args[feature_at - 1], "--disable", "{feature}");
                assert!(exec_at < feature_at && feature_at < at("--sandbox"), "{feature}");
            }
            assert!(at("notify=[]") < at("--sandbox"));
            assert_eq!(process.args.last().map(String::as_str), Some("-"));
            // Set after the login shell's startup files, so they cannot point Codex at another config.
            assert!(
                process.args.iter().any(|argument| argument.starts_with("CODEX_HOME=")),
                "{:?}",
                process.args
            );
            assert_eq!(process.cwd.as_deref(), Some(dir.path()));
        }

        #[test]
        fn a_text_process_gets_its_message_on_standard_input_and_its_answer_is_relayed_as_text() {
            // Arrange: `cat` stands in for fm. It ends only once its input is closed.
            let agents = Agents::default();
            let (sink, events) = collector();
            let mut command = Command::new("/bin/cat");
            std::os::unix::process::CommandExt::process_group(&mut command, 0);

            // Act
            agents
                .launch(1, 0, command, Policy::Fm, Some("こんにちは\nsecond line".into()), sink)
                .expect("launched");
            let seen = wait_for(&events, exited);

            // Assert
            let text: String = seen
                .iter()
                .filter_map(|event| match event {
                    Event::Chunk { id: 1, text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(text, "こんにちは\nsecond line");
            assert_eq!(seen.last(), Some(&Event::Exit { id: 1, code: Some(0) }));
            assert!(
                !seen
                    .iter()
                    .any(|event| matches!(event, Event::Line { .. } | Event::Stderr { .. }))
            );
        }

        #[test]
        fn a_text_process_reports_its_errors_only_when_it_fails() {
            // Arrange
            let agents = Agents::default();
            let (fine_sink, fine_events) = collector();
            let (failed_sink, failed_events) = collector();
            let (unagreed_sink, unagreed_events) = collector();
            let launch = |id, script: &str, sink| {
                agents
                    .launch(id, 0, shell(script), Policy::Fm, Some(String::new()), sink)
                    .expect("launched");
            };

            // Act
            launch(1, "echo warning >&2; echo answer", fine_sink);
            launch(2, "printf '\\033[31mno model\\033[0m\\n' >&2; exit 1", failed_sink);
            launch(3, "exit 69", unagreed_sink);
            let fine = wait_for(&fine_events, exited);
            let failed = wait_for(&failed_events, exited);
            let unagreed = wait_for(&unagreed_events, exited);

            // Assert
            assert_eq!(
                fine,
                [
                    Event::Chunk {
                        id: 1,
                        text: "answer\n".into()
                    },
                    Event::Exit { id: 1, code: Some(0) }
                ]
            );
            assert_eq!(
                failed,
                [
                    Event::Stderr {
                        id: 2,
                        line: "no model".into()
                    },
                    Event::Exit { id: 2, code: Some(1) }
                ]
            );
            assert!(
                matches!(&unagreed[0], Event::Stderr { id: 3, line } if line.contains("sudo fm license")),
                "{unagreed:?}"
            );
        }

        #[test]
        fn nothing_can_be_written_to_a_text_process_and_stopping_it_ends_it() {
            // Arrange: a process that ignores its input and would run for a long time.
            let agents = Agents::default();
            let (sink, events) = collector();
            agents
                .launch(1, 0, shell("echo $$; sleep 30"), Policy::Fm, Some("hi".into()), sink)
                .expect("launched");
            let seen = wait_for(&events, |event| matches!(event, Event::Chunk { .. }));
            let Some(Event::Chunk { text, .. }) = seen.first() else {
                panic!("unexpected events: {seen:?}");
            };
            let pid: libc::pid_t = text.trim().parse().expect("a process id");

            // Act
            let written = agents.write(1, r#"{"type":"user"}"#);
            agents.stop(1, 0);
            agents.stop_all_and_wait();

            // Assert
            assert!(written.is_err());
            // SAFETY: signal 0 only asks whether the process exists.
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "the process is still running");
        }

        fn arguments(command: &Command) -> Vec<String> {
            command
                .get_args()
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect()
        }

        #[test]
        fn fm_continues_a_conversation_only_from_turns_that_succeeded() {
            // Arrange
            let dir = tempfile::tempdir().expect("temp dir");
            let folder = dir.path().join("transcripts");
            let agents = Agents::with_transcripts(folder.clone());
            agents.claim(7, 0).expect("claimed");
            let path = |name: &str| folder.join(name).to_string_lossy().into_owned();

            // Act: a first turn that succeeds, a second that fails after fm saved it, then a third.
            let (first, first_saved) = agents.fm_command("fm", "system", 7, 8).expect("command");
            fs::write(&first_saved, "first").expect("saved");
            agents.finish_turn(7, 8, &first_saved, Some(0));
            let (second, second_saved) = agents.fm_command("fm", "system", 7, 9).expect("command");
            fs::write(&second_saved, "second").expect("saved");
            agents.finish_turn(7, 9, &second_saved, Some(1));
            let (third, _) = agents.fm_command("fm", "", 7, 10).expect("command");

            // Assert
            assert_eq!(
                arguments(&first),
                [
                    "respond",
                    "--model",
                    "system",
                    "--save-transcript",
                    &path("7.turn-8.json")
                ]
            );
            assert_eq!(
                arguments(&second),
                [
                    "respond",
                    "--model",
                    "system",
                    "--save-transcript",
                    &path("7.turn-9.json"),
                    "--resume",
                    &path("7.json")
                ]
            );
            assert_eq!(
                arguments(&third),
                [
                    "respond",
                    "--save-transcript",
                    &path("7.turn-10.json"),
                    "--resume",
                    &path("7.json")
                ]
            );
            assert_eq!(fs::read_to_string(folder.join("7.json")).expect("transcript"), "first");
            assert!(!second_saved.exists(), "what a failed turn saved is thrown away");
        }

        #[test]
        fn an_fm_turn_stopped_after_its_process_ended_is_not_kept() {
            // Arrange: a turn whose process has ended and saved its answer, stopped before its exit was reported.
            let dir = tempfile::tempdir().expect("temp dir");
            let folder = dir.path().join("transcripts");
            let agents = Agents::with_transcripts(folder.clone());
            agents.claim(7, 0).expect("claimed");
            let (_, saved) = agents.fm_command("fm", "system", 7, 8).expect("command");
            fs::write(&saved, "stopped").expect("saved");

            // Act
            agents.stop(8, 0);
            agents.finish_turn(7, 8, &saved, Some(0));

            // Assert: the conversation goes on without the stopped answer.
            assert!(
                !folder.join("7.json").exists(),
                "the stopped turn became the transcript"
            );
            assert!(!saved.exists(), "what the stopped turn saved is thrown away");
            assert!(agents.fm_command("fm", "system", 7, 9).is_ok());
        }

        #[test]
        fn a_stopped_fm_conversation_is_forgotten_and_takes_no_more_messages() {
            // Arrange: two conversations with a transcript each, and a turn of the first still running.
            let dir = tempfile::tempdir().expect("temp dir");
            let folder = dir.path().join("transcripts");
            let agents = Agents::with_transcripts(folder.clone());
            agents.claim(7, 0).expect("claimed");
            agents.claim(70, 0).expect("claimed");
            for conversation in [7, 70] {
                let (_, saved) = agents
                    .fm_command("fm", "system", conversation, 100 + conversation)
                    .expect("command");
                fs::write(&saved, "saved").expect("saved");
                agents.finish_turn(conversation, 100 + conversation, &saved, Some(0));
            }
            let (_, running) = agents.fm_command("fm", "system", 7, 8).expect("command");
            fs::write(&running, "late").expect("saved");

            // Act: New chat stops conversation 7; its running turn then ends successfully.
            agents.stop(7, 0);
            agents.finish_turn(7, 8, &running, Some(0));
            let after_stop = agents.fm_command("fm", "system", 7, 9);
            let never_begun = agents.fm_command("fm", "system", 8, 9);

            // Assert
            let left: Vec<String> = fs::read_dir(&folder)
                .expect("folder")
                .map(|entry| entry.expect("entry").file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(left, ["70.json"]);
            assert!(after_stop.is_err());
            assert!(never_begun.is_err());

            // A reset forgets the rest.
            agents.reset();
            assert!(!folder.exists());
            assert!(agents.fm_command("fm", "system", 70, 9).is_err());
        }

        #[test]
        fn a_conversation_without_a_process_is_numbered_like_one() {
            // Arrange
            let agents = Agents::default();

            // Act
            let claimed = agents.claim(3, 0);
            let stale = agents.claim(4, 5);
            agents.stop(6, 0);
            let stopped_first = agents.claim(6, 0);

            // Assert
            assert_eq!(claimed, Ok(()));
            assert!(stale.is_err());
            assert!(stopped_first.is_err());
            assert_eq!(agents.reset().highest_id, 6);
        }

        /// Runs Apple's model: the second message must continue from the first.
        #[test]
        #[ignore = "runs Apple's on-device model through the fm command"]
        fn the_real_fm_continues_the_conversation_from_its_transcript() {
            let dir = tempfile::tempdir().expect("temp dir");
            let agents = Agents::with_transcripts(dir.path().join("transcripts"));
            agents.claim(7, 0).expect("claimed");
            let ask = |id: u32, prompt: &str| -> String {
                let (sink, events) = collector();
                let (command, saved) = agents.fm_command(FM, "system", 7, id).expect("command");
                agents
                    .launch(
                        id,
                        0,
                        command,
                        Policy::Fm,
                        Some(prompt.into()),
                        fm_sink(&agents, 7, saved, sink),
                    )
                    .expect("launched");
                let seen = wait_for(&events, exited);
                assert_eq!(seen.last(), Some(&Event::Exit { id, code: Some(0) }), "{seen:?}");
                seen.iter()
                    .filter_map(|event| match event {
                        Event::Chunk { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect()
            };

            let first = ask(8, "Remember this word: flintstone. Answer with OK only.");
            let second = ask(9, "Which word did I ask you to remember? Answer with the word only.");

            assert!(!first.is_empty());
            assert!(second.to_lowercase().contains("flintstone"), "{second}");
            agents.stop_all_and_wait();
            assert!(
                !dir.path().join("transcripts").exists(),
                "the transcripts are removed on quit"
            );
        }

        #[test]
        fn quitting_does_not_wait_for_a_process_that_ignores_the_request_to_stop() {
            let agents = Agents::default();
            let (sink, _) = collector();
            agents
                .launch(1, 0, shell("trap '' TERM; sleep 30"), Policy::Claude, None, sink)
                .expect("launched");
            // Let the trap take effect.
            thread::sleep(Duration::from_millis(300));

            let started = Instant::now();
            agents.stop_all_and_wait();

            assert!(started.elapsed() < EXIT_TIMEOUT * 2 + Duration::from_secs(1));
        }
    }
}
