//! Help shown below the launcher's input: a command's `help` text and the output of its `help_run`. Also the
//! runner behind it ([`run`]): a program started with a time limit, in a process group of its own.

use flintkey_core::launch::Process;
use serde::Serialize;
use std::io::{Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long `help_run` may take. It runs while the user types, so a slow one must not keep the help empty for long.
pub const LIMIT: Duration = Duration::from_secs(5);

/// More than this is cut, so a command that prints a whole manual does not fill the window.
const MAX_LINES: usize = 200;
const MAX_BYTES: usize = 32 * 1024;

/// How much of each stream is kept while reading, and one byte more, which tells output that was cut ([`was_cut`]).
pub const MAX_READ: usize = 1024 * 1024;

/// How long the output is still read after the program itself has ended. Only a background job it left running can
/// hold the output open that long.
const READ_AFTER_EXIT: Duration = LIMIT;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Help {
    pub text: Option<String>,
    pub output: Option<String>,
    /// Why `help_run` gave nothing to show.
    pub error: Option<String>,
}

impl Help {
    pub fn new(text: Option<String>, ran: Option<Result<String, String>>) -> Self {
        let (output, error) = match ran {
            None => (None, None),
            Some(Ok(output)) => (Some(output), None),
            Some(Err(error)) => (None, Some(error)),
        };
        Self { text, output, error }
    }
}

/// Runs `process` and returns what it printed: standard output, or standard error when that is empty (many tools
/// print their usage there). A command that fails but prints something still shows it, as `tool --help` often exits
/// with a non-zero status.
pub fn capture(process: &Process, limit: Duration) -> Result<String, String> {
    let ran = run(process, None, limit, "`help_run`")?;
    let (stdout, stderr) = (clean(&ran.stdout), clean(&ran.stderr));
    let output = if stdout.trim().is_empty() { stderr } else { stdout };
    if output.trim().is_empty() {
        return Err(match ran.status {
            Some(status) if !status.success() => format!("`help_run` failed ({status}) and printed nothing"),
            _ => "`help_run` printed nothing".to_string(),
        });
    }
    Ok(output)
}

/// What a program run by [`run`] left: its output (each stream up to [`MAX_READ`]) and how it ended.
pub struct Ran {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Whether standard output was read to its end. A background job that holds it open, or a read error, leaves only
    /// what had arrived.
    pub whole: bool,
    /// `None` when the system reaped the program itself, so its status is not known.
    pub status: Option<ExitStatus>,
}

/// Whether a stream of [`Ran`] had more than was kept.
pub fn was_cut(stream: &[u8]) -> bool {
    stream.len() > MAX_READ
}

/// Runs `process` to its end, for at most `limit`, and returns what it printed ([`start`], then [`Running::finish`]).
pub fn run(process: &Process, input: Option<Vec<u8>>, limit: Duration, what: &str) -> Result<Ran, String> {
    start(process, input, what)?.finish(limit, what)
}

/// A stream of the program being read on another thread: what has arrived, and a channel that says whether the end
/// was reached once the reading stops.
type Reading = (Arc<Mutex<Vec<u8>>>, mpsc::Receiver<bool>);

/// A program that has started. Its output is being read.
pub struct Running {
    child: std::process::Child,
    started: Instant,
    stdout: Reading,
    stderr: Reading,
}

/// Starts `process`. `input` is written to its standard input, which is then closed; without it the program has no
/// input. `what` names the program in errors. `process` is not needed afterwards: a caller whose environment holds
/// secrets can drop it.
pub fn start(process: &Process, input: Option<Vec<u8>>, what: &str) -> Result<Running, String> {
    let mut command = Command::new(&process.program);
    command
        .args(&process.args)
        .envs(process.env.iter().map(|(name, value)| (name, value)))
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &process.cwd {
        command.current_dir(cwd);
    }
    // Its own process group, so that stopping it also stops what the shell started (`slow | head`, `a; b`).
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes up while the user types.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{what} could not start: {error}"))?;
    let started = Instant::now();
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // Written on another thread: a program that answers before reading all its input would otherwise wait on
        // us while we wait on it. A write error only means it stopped reading.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    // Read both pipes while waiting: a child that fills a pipe nobody reads would never finish.
    let reader = |pipe: Option<Box<dyn Read + Send>>| -> Reading {
        let read = Arc::new(Mutex::new(Vec::new()));
        let (done, finished) = mpsc::channel();
        let filling = Arc::clone(&read);
        std::thread::spawn(move || {
            let Some(mut pipe) = pipe else { return };
            let mut chunk = [0u8; 8192];
            let whole = loop {
                match pipe.read(&mut chunk) {
                    Ok(0) => break true,
                    Ok(count) => {
                        let mut bytes = filling.lock().unwrap();
                        let room = (MAX_READ + 1).saturating_sub(bytes.len());
                        bytes.extend_from_slice(&chunk[..count.min(room)]);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break false,
                }
            };
            let _ = done.send(whole);
        });
        (read, finished)
    };
    let stdout = reader(child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>));
    let stderr = reader(child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>));
    Ok(Running {
        child,
        started,
        stdout,
        stderr,
    })
}

impl Running {
    /// Waits for the program's end, for at most `limit` since it started, and returns what it printed. A program still
    /// running at the limit is stopped, with everything it started.
    pub fn finish(self, limit: Duration, what: &str) -> Result<Ran, String> {
        let Running {
            mut child,
            started,
            stdout,
            stderr,
        } = self;
        // Signals go to process ids. When the system reaps children by itself, the command's id may be free (and reused)
        // by the time a signal is sent, so then none is sent.
        let mut can_signal = !reaped_by_the_system();
        loop {
            match has_exited(&mut child) {
                Ok(Exit::Exited) => break,
                Ok(Exit::Gone) => {
                    can_signal = false;
                    break;
                }
                Ok(Exit::Running) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
                Ok(Exit::Running) => {
                    if can_signal {
                        stop_tree(&mut child);
                        let _ = child.wait();
                    }
                    return Err(format!("{what} did not finish within {} seconds", limit.as_secs()));
                }
                Err(error) => {
                    if can_signal {
                        stop_tree(&mut child);
                        let _ = child.wait();
                    }
                    return Err(format!("{what} could not be waited for: {error}"));
                }
            }
        }
        // A background job the command left running keeps the pipes open, so the reads may never end: wait only for
        // what is left of the limit, and not for long, then take what has arrived.
        let deadline = (started + limit).min(Instant::now() + READ_AFTER_EXIT);
        let collect = |(read, finished): Reading| {
            let left = deadline
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(100));
            let whole = finished.recv_timeout(left).unwrap_or(false);
            (std::mem::take(&mut *read.lock().unwrap()), whole)
        };
        let (stdout, whole) = collect(stdout);
        let (stderr, _) = collect(stderr);
        // The program only prints, so whatever it left running in its group is stopped; that also closes the pipes and
        // ends the reading threads. The command is reaped only after this, which keeps the group's id from being reused.
        // Its status is unknown when the system has already reaped it.
        let status = if can_signal {
            stop_group(child.id());
            child.wait().ok()
        } else {
            None
        };
        Ok(Ran {
            stdout,
            stderr,
            whole,
            status,
        })
    }
}

/// Stops the command and, on Unix, everything it started. Windows finds a process's children by the parent id it
/// recorded, which may belong to an earlier process with the same id, so only the command itself is stopped there.
fn stop_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    stop_group(child.id());
    let _ = child.kill();
}

enum Exit {
    Running,
    /// Exited and not reaped yet.
    Exited,
    /// Reaped by the system (`SIGCHLD` ignored): its id may already be another process's. Only `waitid` tells.
    #[cfg_attr(windows, allow(dead_code))]
    Gone,
}

/// Whether the system reaps this process's children itself, so a child's id is freed as soon as it exits.
#[cfg(unix)]
fn reaped_by_the_system() -> bool {
    // SAFETY: an all-zero sigaction is a valid value; with no new action, sigaction only writes the current one to it.
    let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: `current` is a live sigaction owned here, and the new action is null.
    let result = unsafe { libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut current) };
    result != 0 || current.sa_sigaction == libc::SIG_IGN || current.sa_flags & libc::SA_NOCLDWAIT != 0
}

#[cfg(windows)]
fn reaped_by_the_system() -> bool {
    false
}

/// Whether the command has exited, without reaping it: an exited but unreaped process keeps its id, and so the id
/// of the process group it leads, from going to another process.
#[cfg(unix)]
fn has_exited(child: &mut std::process::Child) -> std::io::Result<Exit> {
    let id = libc::id_t::from(child.id());
    // SAFETY: an all-zero siginfo_t is a valid value; waitid writes only into it.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a live siginfo_t owned here. WNOWAIT leaves the child to be reaped by `Child::wait`.
    let result = unsafe {
        libc::waitid(
            libc::P_PID,
            id,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if result != 0 {
        let error = std::io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::EINTR) => Ok(Exit::Running),
            Some(libc::ECHILD) => Ok(Exit::Gone),
            _ => Err(error),
        };
    }
    // With WNOHANG and nothing to report, the process id stays zero.
    #[cfg(target_os = "linux")]
    // SAFETY: waitid with WEXITED fills the fields of a child's state change.
    let pid = unsafe { info.si_pid() };
    #[cfg(not(target_os = "linux"))]
    let pid = info.si_pid;
    Ok(if pid == 0 { Exit::Running } else { Exit::Exited })
}

#[cfg(windows)]
fn has_exited(child: &mut std::process::Child) -> std::io::Result<Exit> {
    child
        .try_wait()
        .map(|status| if status.is_some() { Exit::Exited } else { Exit::Running })
}

/// Stops the process group the command was started in. Call it before the command is reaped: its id is the command's
/// process id, which the system gives to no other process while the command is unreaped or the group has members,
/// so this cannot reach an unrelated process. A process that left the group (`setsid`) is not reached.
#[cfg(unix)]
fn stop_group(id: u32) {
    if let Ok(group) = libc::pid_t::try_from(id) {
        // SAFETY: killpg only sends a signal; it touches no memory of this process.
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }
}

/// Windows has no process group to stop: what the command started keeps running there, and so do the threads
/// reading its output while it holds them.
#[cfg(windows)]
fn stop_group(_id: u32) {}

/// The text a terminal would be left with: colors and cursor moves removed, overstrike (`b\bb` in man pages) undone.
pub fn plain(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // CSI: parameters, then one final letter.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: up to BEL or ESC \.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\u{8}' => {
                out.pop();
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' => {
                // A progress line redrawn in place: keep what was drawn last.
                let start = out.rfind('\n').map_or(0, |index| index + 1);
                out.truncate(start);
            }
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// [`plain`] text, cut to show.
pub fn clean(raw: &[u8]) -> String {
    shorten(&plain(raw))
}

/// `text` cut to [`MAX_LINES`] lines and [`MAX_BYTES`] bytes.
pub fn shorten(text: &str) -> String {
    let mut lines: Vec<&str> = text.trim_end().lines().collect();
    let mut cut = lines.len() > MAX_LINES;
    lines.truncate(MAX_LINES);
    let mut text = lines.join("\n");
    if text.len() > MAX_BYTES {
        let mut end = MAX_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        cut = true;
    }
    if cut {
        text.push_str("\n…");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_cursor_moves_links_and_overstrike_are_removed() {
        // Arrange
        let raw = "\u{1b}[1;31mUsage\u{1b}[0m: tool\r\n\u{1b}]8;;https://x\u{7}link\u{1b}]8;;\u{1b}\\ N\u{8}NA\u{8}AM\u{8}ME\u{8}E\n";

        // Act
        let text = clean(raw.as_bytes());

        // Assert
        assert_eq!(text, "Usage: tool\nlink NAME");
    }

    #[test]
    fn a_line_redrawn_in_place_keeps_its_last_drawing() {
        // Act
        let text = clean(b"10%\r50%\r100%\ndone\n");

        // Assert
        assert_eq!(text, "100%\ndone");
    }

    #[test]
    fn long_output_is_cut_with_a_mark() {
        // Arrange
        let raw: String = (0..500).map(|line| format!("line {line}\n")).collect();

        // Act
        let text = clean(raw.as_bytes());

        // Assert
        assert_eq!(text.lines().count(), MAX_LINES + 1);
        assert!(text.ends_with("line 199\n…"));
    }

    #[test]
    fn a_long_line_is_cut_on_a_character_boundary() {
        // Arrange
        let raw = "猫".repeat(MAX_BYTES);

        // Act
        let text = clean(raw.as_bytes());

        // Assert
        assert!(text.len() <= MAX_BYTES + "\n…".len());
        assert!(text.ends_with("猫\n…"));
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Process {
        Process {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            cwd: None,
            env: vec![("GREETING".into(), "hello".into())],
        }
    }

    #[cfg(unix)]
    #[test]
    fn standard_output_is_shown_and_standard_error_when_it_is_empty() {
        // Act
        let out = capture(&sh("echo \"$GREETING out\"; echo err >&2"), LIMIT);
        let err = capture(&sh("echo usage >&2; exit 2"), LIMIT);

        // Assert
        assert_eq!(out, Ok("hello out".to_string()));
        assert_eq!(err, Ok("usage".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn nothing_printed_and_too_slow_are_errors() {
        // Act
        let silent = capture(&sh("exit 3"), LIMIT);
        let started = Instant::now();
        let slow = capture(&sh("sleep 5"), Duration::from_millis(200));

        // Assert
        assert_eq!(
            silent,
            Err("`help_run` failed (exit status: 3) and printed nothing".to_string())
        );
        assert_eq!(slow, Err("`help_run` did not finish within 0 seconds".to_string()));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    /// Waits for process `id` to be gone, for up to 2 seconds.
    #[cfg(unix)]
    fn gone(id: libc::pid_t) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            // SAFETY: signal 0 only checks that the process exists.
            if unsafe { libc::kill(id, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[cfg(unix)]
    fn job_id(file: &std::path::Path) -> libc::pid_t {
        std::fs::read_to_string(file).unwrap().trim().parse().unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn what_the_command_started_is_stopped_when_it_runs_too_long() {
        // Arrange: the shell waits on a job of its own, as `slow | head` does.
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("job");
        let script = format!("(sleep 30; :) & echo $! > '{}'; wait", file.display());

        // Act
        let result = capture(&sh(&script), Duration::from_millis(300));

        // Assert
        assert!(result.is_err());
        assert!(gone(job_id(&file)), "the job is still running");
    }

    #[cfg(unix)]
    #[test]
    fn a_job_left_running_after_the_command_exits_is_stopped_even_with_its_output_elsewhere() {
        // Arrange
        let dir = tempfile::TempDir::new().unwrap();
        let file = dir.path().join("job");
        // Its output goes elsewhere, so the pipes close at once and nothing waits for it.
        let script = format!(
            "(sleep 30; :) >/dev/null 2>&1 & echo $! > '{}'; echo ready",
            file.display()
        );

        // Act
        let result = capture(&sh(&script), Duration::from_secs(3));

        // Assert
        assert_eq!(result, Ok("ready".to_string()));
        assert!(gone(job_id(&file)), "the job is still running");
    }

    #[cfg(unix)]
    #[test]
    fn a_background_job_holding_the_output_open_is_not_waited_for_until_a_long_limit() {
        // Act
        let started = Instant::now();
        let ran = run(&sh("echo ready; sleep 60 &"), None, Duration::from_secs(600), "it").unwrap();

        // Assert
        assert_eq!(ran.stdout, b"ready\n");
        assert!(started.elapsed() < READ_AFTER_EXIT + Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn output_past_what_is_kept_is_told_apart_from_output_that_fits() {
        // Arrange
        let print = |bytes: usize| sh(&format!("head -c {bytes} /dev/zero"));

        // Act
        let fits = run(&print(MAX_READ), None, LIMIT, "it").unwrap();
        let more = run(&print(3 * MAX_READ), None, LIMIT, "it").unwrap();

        // Assert
        assert_eq!((fits.stdout.len(), was_cut(&fits.stdout)), (MAX_READ, false));
        assert!(was_cut(&more.stdout));
    }

    #[cfg(unix)]
    #[test]
    fn a_background_job_holding_the_output_open_does_not_hold_the_help() {
        // Act
        let started = Instant::now();
        let out = capture(&sh("echo ready; sleep 5 &"), Duration::from_millis(500));

        // Assert
        assert_eq!(out, Ok("ready".to_string()));
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
