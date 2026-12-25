//! Names files on this computer and on servers, and reads them while other programs may be
//! writing them. Used by every viewer.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::ssh;

/// Events that arrive within this time are handled together.
pub const SETTLE: Duration = Duration::from_millis(100);
/// Waits before each new attempt to read a file that is missing or incomplete.
pub const RETRY: [Duration; 5] = [
    Duration::from_millis(300),
    Duration::from_millis(600),
    Duration::from_millis(1200),
    Duration::from_millis(2400),
    Duration::from_millis(4800),
];

/// Modification time since 1970 and size: a file with the same stamp is not read again.
pub type Stamp = (Option<Duration>, u64);

/// A file or a folder.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    Local(PathBuf),
    /// An absolute path on a server that `ssh` knows by this name.
    Remote {
        host: String,
        path: String,
    },
}

impl Location {
    /// Reads `server:/path`, or a path on this computer, which may start from `folder`.
    pub fn parse(arg: &OsStr, folder: Option<&Path>) -> Self {
        let remote = arg.to_str().and_then(|a| a.split_once(':'));
        if let Some((host, path)) = remote
            // One letter is a drive.
            && host.len() > 1
            && let Some(remote) = Location::remote(host, path)
        {
            return remote;
        }
        let path = folder.map_or_else(|| PathBuf::from(arg), |f| f.join(arg));
        Location::Local(std::path::absolute(&path).unwrap_or(path))
    }

    /// `None` when `host` can't be the name of a server, or `path` does not start from the top.
    pub fn remote(host: &str, path: &str) -> Option<Self> {
        let named = !host.is_empty()
            // It would be an option of `ssh`.
            && !host.starts_with('-')
            && !host.contains(['/', '\\', ':'])
            && !host.contains(char::is_whitespace);
        (named && path.starts_with('/')).then(|| Location::Remote {
            host: host.to_owned(),
            path: path.to_owned(),
        })
    }

    /// Whether to list a folder. A server is not asked: a path there names a folder when it ends
    /// with `/` or its last part has no dot.
    pub fn is_folder(&self) -> bool {
        match self {
            Location::Local(path) => path.is_dir(),
            Location::Remote { path, .. } => {
                path.ends_with('/') || !path.rsplit('/').next().is_some_and(|n| n.contains('.'))
            }
        }
    }

    /// The server it is on.
    pub fn server(&self) -> Option<&str> {
        match self {
            Location::Local(_) => None,
            Location::Remote { host, .. } => Some(host),
        }
    }

    /// The path as text.
    pub fn path(&self) -> String {
        match self {
            Location::Local(path) => path.to_string_lossy().into_owned(),
            Location::Remote { path, .. } => path.clone(),
        }
    }

    /// The last part of the path.
    pub fn name(&self) -> String {
        let name = match self {
            Location::Local(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()),
            Location::Remote { path, .. } => {
                let name = path.trim_end_matches('/').rsplit('/').next();
                name.filter(|n| !n.is_empty()).map(str::to_owned)
            }
        };
        name.unwrap_or_else(|| self.path())
    }

    pub fn has_extension(&self, extensions: &[&str]) -> bool {
        let name = self.name();
        let extension = name.rsplit_once('.').map(|(_, e)| e);
        extension.is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
    }

    /// A path below this folder, with `/` between its parts.
    pub fn join(&self, below: &str) -> Self {
        match self {
            // Joining the parts gives Windows separators, so that equal paths compare equal.
            Location::Local(path) => {
                Location::Local(below.split('/').fold(path.clone(), |p, part| p.join(part)))
            }
            Location::Remote { host, path } => Location::Remote {
                host: host.clone(),
                path: format!("{}/{below}", path.trim_end_matches('/')),
            },
        }
    }

    /// The folder of a file.
    pub fn parent(&self) -> Self {
        match self {
            Location::Local(path) => {
                Location::Local(path.parent().unwrap_or(Path::new(".")).to_owned())
            }
            Location::Remote { host, path } => Location::Remote {
                host: host.clone(),
                path: match path.rsplit_once('/') {
                    Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
                    _ => "/".to_owned(),
                },
            },
        }
    }

    /// Whether both name the same file. Windows does not tell capital letters from small ones.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Location::Local(a), Location::Local(b)) => {
                a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
            }
            _ => self == other,
        }
    }

    /// Follows the `.` and `..` in a path, so that a file has one path however it is reached.
    pub fn normal(self) -> Self {
        match self {
            Location::Local(path) => Location::Local(std::path::absolute(&path).unwrap_or(path)),
            Location::Remote { host, path } => {
                let mut parts = Vec::new();
                for part in path.split('/') {
                    match part {
                        "" | "." => {}
                        ".." => {
                            parts.pop();
                        }
                        _ => parts.push(part),
                    }
                }
                Location::Remote {
                    host,
                    path: format!("/{}", parts.join("/")),
                }
            }
        }
    }
}

pub enum Loaded {
    /// The stamp is the one given.
    Same,
    /// The file is larger than the limit and was not read.
    Large(Stamp),
    Data(Stamp, Vec<u8>),
}

pub const MISSING: &str = "파일을 찾을 수 없습니다.";

fn message(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => MISSING.to_owned(),
        _ => format!("파일을 읽을 수 없습니다: {e}"),
    }
}

/// Reads a file unless it is the one `loaded` before or larger than `limit`.
pub fn load(at: &Location, loaded: Option<Stamp>, limit: Option<u64>) -> Result<Loaded, String> {
    match at {
        Location::Local(path) => {
            // Taken before reading: a write in between leaves an old stamp, and its event reads
            // again.
            let stamp = stamp(path)?;
            if loaded == Some(stamp) {
                return Ok(Loaded::Same);
            }
            if limit.is_some_and(|l| stamp.1 > l) {
                return Ok(Loaded::Large(stamp));
            }
            Ok(Loaded::Data(stamp, std::fs::read(path).map_err(message)?))
        }
        Location::Remote { host, path } => load_remote(host, path, loaded, limit),
    }
}

pub fn stamp(path: &Path) -> Result<Stamp, String> {
    let meta = std::fs::metadata(path).map_err(message)?;
    let time = meta.modified().ok();
    let time = time.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
    Ok((time, meta.len()))
}

/// Writes the stamp, and the file after it unless `$2` is the same stamp or `$3` is smaller.
const READ: &str = r#"[ -e "$1" ] || exit 44
[ -d "$1" ] && exit 45
stamp=$(stat -L -c '%.9Y %s' -- "$1") || exit 1
printf '%s\n' "$stamp"
[ "$stamp" = "$2" ] && exit 0
[ -n "$3" ] && [ "${stamp#* }" -gt "$3" ] && exit 0
exec cat -- "$1""#;

fn load_remote(
    host: &str,
    path: &str,
    loaded: Option<Stamp>,
    limit: Option<u64>,
) -> Result<Loaded, String> {
    let old = loaded.map(write_stamp).unwrap_or_default();
    let most = limit.map(|l| l.to_string()).unwrap_or_default();
    let mut done = ssh::run(host, READ, &[path, &old, &most])?;
    match done.code {
        0 => {}
        44 => return Err(MISSING.to_owned()),
        45 => return Err("폴더를 열려면 경로 끝에 /를 붙이세요.".to_owned()),
        _ => return Err(crate::command_error("파일을 읽을 수 없습니다", &done.error)),
    }
    let broken = || "서버의 응답을 읽을 수 없습니다.".to_owned();
    let end = done.output.iter().position(|&b| b == b'\n');
    let end = end.ok_or_else(broken)?;
    let line = std::str::from_utf8(&done.output[..end]).map_err(|_| broken())?;
    let stamp = read_stamp(line).ok_or_else(broken)?;
    if loaded == Some(stamp) {
        return Ok(Loaded::Same);
    }
    if limit.is_some_and(|l| stamp.1 > l) {
        return Ok(Loaded::Large(stamp));
    }
    Ok(Loaded::Data(stamp, done.output.split_off(end + 1)))
}

/// Seconds with nine decimals, and the size.
fn read_stamp(line: &str) -> Option<Stamp> {
    let (time, size) = line.split_once(' ')?;
    let (seconds, nanos) = time.split_once('.')?;
    let time = Duration::new(seconds.parse().ok()?, nanos.parse().ok()?);
    Some((Some(time), size.parse().ok()?))
}

fn write_stamp((time, size): Stamp) -> String {
    let time = time.unwrap_or_default();
    format!("{}.{:09} {size}", time.as_secs(), time.subsec_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(path: &str) -> Location {
        Location::Remote {
            host: "server".into(),
            path: path.into(),
        }
    }

    #[test]
    fn tells_servers_from_drives() {
        let parse = |a: &str| Location::parse(OsStr::new(a), None);
        assert_eq!(parse("server:/논문/a b.pdf"), remote("/논문/a b.pdf"));
        for local in [r"C:\a.pdf", "C:/a.pdf", "-oProxyCommand=x:/a", "a.pdf"] {
            assert!(matches!(parse(local), Location::Local(_)), "{local}");
        }
        let folder = Some(Path::new(r"C:\논문"));
        let from = |a: &str| Location::parse(OsStr::new(a), folder);
        assert_eq!(from("a.pdf"), Location::Local(r"C:\논문\a.pdf".into()));
        assert_eq!(from(r"D:\a.pdf"), Location::Local(r"D:\a.pdf".into()));
        assert_eq!(from("server:/a"), remote("/a"));
    }

    #[test]
    fn follows_paths_on_a_server() {
        let file = remote("/논문/절/a.md");
        assert_eq!(file.name(), "a.md");
        assert!(file.has_extension(&["MD"]) && !file.is_folder());
        assert_eq!(file.parent(), remote("/논문/절"));
        assert_eq!(remote("/a").parent(), remote("/"));
        assert_eq!(remote("/").join("a"), remote("/a"));
        assert_eq!(
            file.parent().join("../b/./c.png").normal(),
            remote("/논문/b/c.png")
        );
        assert!(remote("/논문/").is_folder() && remote("/논문").is_folder());
    }

    #[test]
    fn keeps_every_digit_of_a_stamp() {
        let line = "1766555555.012345678 1234";
        let stamp = read_stamp(line).unwrap();
        assert_eq!(stamp.1, 1234);
        assert_eq!(write_stamp(stamp), line);
    }
}
