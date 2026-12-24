//! Reads a file that other programs may be writing. Used by every viewer.

use std::path::Path;
use std::time::{Duration, SystemTime};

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

/// Modification time and size: a file with the same stamp is not read again.
pub type Stamp = (Option<SystemTime>, u64);

fn message(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "파일을 찾을 수 없습니다.".to_owned(),
        _ => format!("파일을 읽을 수 없습니다: {e}"),
    }
}

/// Taken before [`read`]: a write in between leaves an old stamp, and its event reads again.
pub fn stamp(path: &Path) -> Result<Stamp, String> {
    let meta = std::fs::metadata(path).map_err(message)?;
    Ok((meta.modified().ok(), meta.len()))
}

pub fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(message)
}
