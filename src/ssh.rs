//! Run remote commands with Windows OpenSSH and the user's existing SSH keys and configuration.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use win32job::{ExtendedLimitInfo, Job};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Exit code for an SSH connection failure.
const DISCONNECTED: i32 = 255;
/// Every command so far, for tests that count them.
#[cfg(test)]
pub static STARTED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Simulate a connection failure for commands that contain any of these strings.
#[cfg(test)]
pub static CUT_OFF: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The command that runs `script` with `sh` on `host`, whatever the login shell is. The script
/// reads `args` as `$1`, `$2` and so on.
pub fn command(host: &str, script: &str, args: &[&str]) -> Command {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    let mut command = Command::new(format!(r"{windows}\System32\OpenSSH\ssh.exe"));
    let mut line = format!("exec sh -c {} sh", quote(script));
    for arg in args {
        line.push(' ');
        line.push_str(&quote(arg));
    }
    #[cfg(test)]
    {
        STARTED.lock().unwrap().push(line.clone());
        let cut_off = CUT_OFF.lock().unwrap();
        if cut_off.iter().any(|text| line.contains(text.as_str())) {
            command.args(["-o", "HostName=nunjari-no-such-host.invalid"]);
        }
    }
    command
        .args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"])
        .args(["-o", "ServerAliveInterval=30"])
        .args(["-o", "ServerAliveCountMax=3", host])
        .arg(line)
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// Quote the argument as a single shell word so the shell treats the file name as data.
pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// The output of a script that has ended, and its exit code.
pub fn run(host: &str, script: &str, args: &[&str]) -> Result<Finished, String> {
    run_until(host, script, args, &Stop::default())
}

/// Like [`run`]. If another thread cancels the request, the caller must ignore the result.
pub fn run_until(host: &str, script: &str, args: &[&str], stop: &Stop) -> Result<Finished, String> {
    let mut cmd = command(host, script, args);
    cmd.stdin(Stdio::null());
    finish(start(cmd, stop)?.wait_with_output())
}

/// Let a script send a bounded, NUL-terminated header and read a reply on the same
/// connection. Closing stdin ends the reply. Only the remaining output is returned.
pub fn run_with_reply(
    host: &str,
    script: &str,
    args: &[&str],
    limit: usize,
    stop: &Stop,
    reply: impl FnOnce(&[u8], &mut dyn Write) -> io::Result<()> + Send,
) -> Result<Finished, String> {
    let mut cmd = command(host, script, args);
    cmd.stdin(Stdio::piped());
    let mut child = start(cmd, stop)?;
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    // Drain stderr concurrently, even if ssh prints a warning before the header.
    finish(std::thread::scope(|scope| {
        let read = scope.spawn(move || {
            let mut header = Vec::new();
            output
                .by_ref()
                .take(limit as u64 + 1)
                .read_until(0, &mut header)?;
            if header.pop() == Some(0) {
                reply(&header, &mut input)?;
            }
            drop(input);
            let mut rest = Vec::new();
            output.read_to_end(&mut rest)?;
            Ok::<_, io::Error>(rest)
        });
        let mut result = child.wait_with_output()?;
        result.stdout = read.join().unwrap()?;
        Ok(result)
    }))
}

/// Cancel work on another thread. Close the connection and any running command. Prevent pending
/// commands from starting.
#[derive(Clone, Default)]
pub struct Stop(Arc<Mutex<Stopping>>);

#[derive(Default)]
struct Stopping {
    stopped: bool,
    /// Windows ends the processes of a job when its last handle closes.
    job: Option<Job>,
}

impl Stop {
    pub fn stop(&self) {
        let mut state = self.lock();
        state.stopped = true;
        state.job = None;
    }

    pub fn is_stopped(&self) -> bool {
        self.lock().stopped
    }

    fn lock(&self) -> MutexGuard<'_, Stopping> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn start(mut cmd: Command, stop: &Stop) -> Result<Child, String> {
    // Hold the lock so that a stop either comes before the command or finds its job.
    let mut state = stop.lock();
    if state.stopped {
        return Err(connection_error(""));
    }
    let child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| crate::language::ssh_not_started(&e.to_string()))?;
    state.job = job().filter(|job| job.assign_process(child.as_raw_handle() as isize).is_ok());
    if state.job.is_none() {
        end_with_nunjari(&child);
    }
    Ok(child)
}

fn finish(result: io::Result<std::process::Output>) -> Result<Finished, String> {
    let output = result.map_err(|e| crate::language::ssh_not_started(&e.to_string()))?;
    let error = String::from_utf8_lossy(&output.stderr);
    let error = without_escapes(error.lines().last().unwrap_or_default());
    match output.status.code() {
        Some(DISCONNECTED) | None => Err(connection_error(&error)),
        Some(code) => Ok(Finished {
            code,
            output: output.stdout,
            error,
        }),
    }
}

fn connection_error(detail: &str) -> String {
    crate::command_error(crate::language::not_connected(), detail)
}

/// Windows OpenSSH can print localized error text as octal escape sequences. Keep the readable
/// prefix.
fn without_escapes(line: &str) -> String {
    let escape = |at: usize| {
        let digits = line.as_bytes().get(at + 1..at + 4);
        digits.is_some_and(|d| d.iter().all(|b| (b'0'..=b'7').contains(b)))
    };
    let end = line.match_indices('\\').find(|&(at, _)| escape(at));
    let line = end.map_or(line, |(at, _)| &line[..at]);
    line.trim_end_matches([' ', ':', '\r']).trim().to_owned()
}

pub struct Finished {
    pub code: i32,
    pub output: Vec<u8>,
    /// The last line of the error output.
    pub error: String,
}

/// Ensure Windows terminates `child` when Nunjari exits, even after forced termination.
pub fn end_with_nunjari(child: &Child) {
    static JOB: OnceLock<Option<Job>> = OnceLock::new();
    if let Some(job) = JOB.get_or_init(job) {
        // Without the job, `ssh` still ends when its input closes.
        let _ = job.assign_process(child.as_raw_handle() as isize);
    }
}

/// A group of processes that ends with its last handle, which Windows closes when Nunjari ends.
fn job() -> Option<Job> {
    let mut limits = ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close();
    Job::create_with_limit_info(&limits).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_errors_include_only_readable_details() {
        assert_eq!(
            connection_error(&without_escapes(r"\276\313")),
            "서버에 연결할 수 없습니다."
        );
        assert_eq!(
            connection_error("Permission denied"),
            "서버에 연결할 수 없습니다: Permission denied"
        );
    }

    #[test]
    fn leaves_out_what_nobody_can_read() {
        let line = r"ssh: Could not resolve hostname a.invalid: \276\313\267 \310\243. ";
        let readable = "ssh: Could not resolve hostname a.invalid";
        assert_eq!(without_escapes(line), readable);
        let line = "user@a: Permission denied (publickey).\r";
        assert_eq!(without_escapes(line), line.trim());
        assert_eq!(without_escapes(r"cat: C:\new: no"), r"cat: C:\new: no");
    }

    #[test]
    fn quotes_words_for_the_shell() {
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("a'; rm -rf ~'"), r"'a'\''; rm -rf ~'\'''");
    }
}
