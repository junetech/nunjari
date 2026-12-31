//! Stream to a temporary file so a failed transfer leaves the destination intact.
use super::*;
use crate::ssh;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::{self, TryRecvError};

impl App {
    pub(super) fn download(&mut self, host: String, path: String, dest: PathBuf) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let (sender, rx) = mpsc::channel();
        let task = std::thread::Builder::new()
            .name("download".into())
            .spawn(move || {
                let message = match save(&dest, |out| transfer(&host, &path, out)) {
                    Ok(()) => language::downloaded(&dest.to_string_lossy()),
                    Err(e) => language::download_failed(&e.to_string()),
                };
                let _ = sender.send(message);
                wake();
            });
        match task {
            Ok(_) => self.downloads.push(rx),
            Err(e) => self.notice = Some(language::download_failed(&e.to_string())),
        }
    }

    pub(super) fn poll_downloads(&mut self) -> bool {
        let mut changed = false;
        self.downloads.retain(|rx| match rx.try_recv() {
            Ok(message) => {
                self.notice = Some(message);
                changed = true;
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        changed
    }
}

fn save(dest: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let tmp = dest.with_file_name(format!(
        ".nunj-{}-{}.part",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut out = File::create_new(&tmp)?;
    let result = write(&mut out).and_then(|_| out.sync_all());
    drop(out);
    let result = result.and_then(|_| fs::rename(&tmp, dest));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn transfer(host: &str, path: &str, out: &mut File) -> io::Result<()> {
    let script = r#"[ -f "$1" ] && stat -L -c %s -- "$1" && exec cat -- "$1""#;
    let mut child = ssh::command(host, script, &[path])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    ssh::end_with_nunjari(&child);
    let input = child.stdout.take().expect("piped stdout");
    let result = receive(input, out);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(language::file_not_read()))
    }
}

fn receive(input: impl Read, out: &mut File) -> io::Result<()> {
    let mut input = BufReader::new(input);
    let mut header = String::new();
    (&mut input).take(32).read_line(&mut header)?;
    let bad = || io::Error::other(language::bad_answer());
    let size = header
        .strip_suffix('\n')
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(bad)?;
    // A file can grow during the transfer. Read at most one extra byte to detect it.
    if io::copy(&mut input.take(size.saturating_add(1)), out)? != size {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::TempDir;

    #[test]
    fn only_complete_downloads_replace_the_destination() {
        let dir = TempDir::new("download");
        let dest = dir.0.join("file.bin");
        fs::write(&dest, b"existing").unwrap();
        for data in [b"6\nabc".as_slice(), b"unexpected\n", b"0\nextra", b""] {
            assert!(save(&dest, |file| receive(data, file)).is_err());
            assert_eq!(fs::read(&dest).unwrap(), b"existing");
            assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
        }
        // A source that keeps growing must not fill the disk.
        let mut out = File::create(dir.0.join("partial")).unwrap();
        let excess = (&b"3\n"[..]).chain(io::repeat(0).take(64 * 1024));
        assert!(receive(excess, &mut out).is_err());
        assert_eq!(out.metadata().unwrap().len(), 4);
        save(&dest, |file| receive(&b"4\n\0\r\n\xff"[..], file)).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"\0\r\n\xff");
        save(&dest, |file| receive(&b"0\n"[..], file)).unwrap();
        assert_eq!(fs::metadata(&dest).unwrap().len(), 0);
    }

    #[test]
    #[ignore = "needs a server"]
    fn ssh_download() {
        let server = crate::server_tests::Server::new();
        let name = "a file.bin";
        let data = b"\x00\xff\n";
        server.write(name, data);
        let dir = TempDir::new("ssh download");
        let dest = dir.0.join(name);
        save(&dest, |out| {
            transfer(&server.host, &server.at(name).path(), out)
        })
        .unwrap();
        assert_eq!(fs::read(dest).unwrap(), data);
    }
}
