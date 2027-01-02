//! Shared file access for all viewers. Resolve local and remote paths and read files even while
//! other programs write to them.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::language;
use crate::ssh;

/// Events that arrive within this time are handled together.
pub const SETTLE: Duration = Duration::from_millis(100);
/// Retry delays for missing or incomplete files.
pub const RETRY: [Duration; 5] = [
    Duration::from_millis(300),
    Duration::from_millis(600),
    Duration::from_millis(1200),
    Duration::from_millis(2400),
    Duration::from_millis(4800),
];

/// Modification time since 1970 and file size. Skip files with an unchanged stamp.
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
    /// Parse `server:/path` or a local path. Resolve relative paths from `folder`.
    pub fn parse(arg: &OsStr, folder: Option<&Path>) -> Self {
        let remote = arg.to_str().and_then(|a| a.split_once(':'));
        if let Some((host, path)) = remote
            // A single letter denotes a drive.
            && host.len() > 1
            && let Some(remote) = Location::remote(host, path)
        {
            return remote;
        }
        let path = folder.map_or_else(|| PathBuf::from(arg), |f| f.join(arg));
        Location::Local(std::path::absolute(&path).unwrap_or(path))
    }

    /// Return None if the host name is invalid or the remote path is not absolute.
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

    /// Determine whether the path names a directory. For remote paths, infer this from a trailing
    /// slash or a final component without a dot.
    pub fn is_folder(&self) -> bool {
        match self {
            Location::Local(path) => path.is_dir(),
            Location::Remote { path, .. } => {
                path.ends_with('/') || !path.rsplit('/').next().is_some_and(|n| n.contains('.'))
            }
        }
    }

    /// Server name for a remote path.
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

    /// Return the local path or `host:path` for a remote file or folder.
    pub fn full(&self) -> String {
        match self {
            Location::Local(_) => self.path(),
            Location::Remote { host, path } => format!("{host}:{path}"),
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

    /// Parent directory.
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

    /// On Windows, ignore ASCII case and treat both path separators alike.
    /// Compare remote paths and host names exactly.
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Location::Local(a), Location::Local(b)) => {
                if a.as_os_str().eq_ignore_ascii_case(b.as_os_str()) {
                    return true;
                }
                let mut parts = b.components();
                a.components().all(|part| {
                    parts.next().is_some_and(|other| {
                        part.as_os_str().eq_ignore_ascii_case(other.as_os_str())
                    })
                }) && parts.next().is_none()
            }
            _ => self == other,
        }
    }

    /// Try to make local paths absolute. Resolve . and .. in remote paths.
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
    /// The stamp matches the one supplied by the caller.
    Same,
    /// File exceeds the size limit. No data was read.
    Large(Stamp),
    Data(Stamp, Vec<u8>),
}

/// The reason a file read failed.
#[derive(Debug)]
pub struct Failure {
    pub message: String,
    /// A connection error prevented the read. This tells us nothing about the file itself.
    pub is_connection: bool,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure {
            message,
            is_connection: false,
        }
    }
}

impl From<Failure> for String {
    fn from(failure: Failure) -> Self {
        failure.message
    }
}

fn message(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => language::no_file().to_owned(),
        _ => format!("{}: {e}", language::file_not_read()),
    }
}

/// Skip the read if the file stamp matches `loaded` or the file exceeds `limit`.
pub fn load(at: &Location, loaded: Option<Stamp>, limit: Option<u64>) -> Result<Loaded, Failure> {
    match at {
        Location::Local(path) => {
            // Read the stamp before the contents so a concurrent write can trigger another read.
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

/// Print the stamp, then the file unless the stamp matches `$2` or the size exceeds `$3`.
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
) -> Result<Loaded, Failure> {
    let old = loaded.map(write_stamp).unwrap_or_default();
    let most = limit.map(|l| l.to_string()).unwrap_or_default();
    let mut done = ssh::run(host, READ, &[path, &old, &most]).map_err(|message| Failure {
        message,
        is_connection: true,
    })?;
    match done.code {
        0 => {}
        44 => return Err(language::no_file().to_owned().into()),
        45 => return Err(language::folder_needs_slash().to_owned().into()),
        _ => return Err(crate::command_error(language::file_not_read(), &done.error).into()),
    }
    let broken = || language::bad_answer().to_owned();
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
    fn compare_mixed_separators_only_on_windows() {
        let a = Location::Local(r"C:\논문/pdf/report.pdf".into());
        let b = Location::Local(r"c:\논문\PDF\report.pdf".into());
        assert!(a.same(&b) && b.same(&a));
        assert!(!a.same(&b.parent()) && !a.parent().same(&b));
        assert!(!remote("/x/a.pdf").same(&remote(r"/x\a.pdf")));
        assert!(!remote("/x/a.pdf").same(&remote("/x/A.pdf")));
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
