//! Runs commands on a server with the `ssh.exe` of Windows, which uses the keys and the settings
//! that the user already has.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;

use win32job::{ExtendedLimitInfo, Job};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// What `ssh` returns when the connection fails.
const DISCONNECTED: i32 = 255;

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
    command
        .args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"])
        .args(["-o", "ServerAliveInterval=30"])
        .args(["-o", "ServerAliveCountMax=3", host])
        .arg(line)
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// One word for the shell. Without this a file name could run as a command.
pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// The output of a script that has ended, and its exit code.
pub fn run(host: &str, script: &str, args: &[&str]) -> Result<Finished, String> {
    let mut command = command(host, script, args);
    command.stdin(Stdio::null());
    let output = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|child| {
            end_with_natjang(&child);
            child.wait_with_output()
        })
        .map_err(|e| format!("ssh를 실행할 수 없습니다: {e}"))?;
    let error = String::from_utf8_lossy(&output.stderr);
    let error = error.lines().last().unwrap_or_default().trim().to_owned();
    match output.status.code() {
        Some(DISCONNECTED) | None => Err(format!("서버에 연결할 수 없습니다: {error}")),
        Some(code) => Ok(Finished {
            code,
            output: output.stdout,
            error,
        }),
    }
}

pub struct Finished {
    pub code: i32,
    pub output: Vec<u8>,
    /// The last line of the error output.
    pub error: String,
}

/// Makes Windows end `child` when Natjang ends, even if Natjang is stopped by force.
pub fn end_with_natjang(child: &Child) {
    static JOB: OnceLock<Option<Job>> = OnceLock::new();
    let job = JOB.get_or_init(|| {
        let mut limits = ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        Job::create_with_limit_info(&limits).ok()
    });
    if let Some(job) = job {
        // Without the job, `ssh` still ends when its input closes.
        let _ = job.assign_process(child.as_raw_handle() as isize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_words_for_the_shell() {
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("a'; rm -rf ~'"), r"'a'\''; rm -rf ~'\'''");
    }
}
