//! Notices changes to one file through Windows change notifications, without polling.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use notify::{EventKind, RecursiveMode, Watcher};

/// Watches the folder of a file, so that an editor may replace the file with a new one.
pub struct Watch {
    changed: Arc<AtomicBool>,
    _watcher: notify::RecommendedWatcher,
}

impl Watch {
    /// `wake` is called when the file may have changed, once until [`Self::take`].
    pub fn start(path: &Path, wake: impl Fn() + Send + 'static) -> notify::Result<Self> {
        let changed = Arc::new(AtomicBool::new(false));
        let flag = changed.clone();
        let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let relevant = match &event {
                    // Lost events or an error: the file may have changed.
                    Err(_) => true,
                    Ok(e) if e.need_rescan() => true,
                    Ok(e) => {
                        !matches!(e.kind, EventKind::Access(_))
                            && e.paths.iter().any(|p| {
                                p.file_name().map(|n| n.to_string_lossy().to_lowercase()) == name
                            })
                    }
                };
                if relevant && !flag.swap(true, Ordering::AcqRel) {
                    wake();
                }
            })?;
        let folder = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        watcher.watch(folder, RecursiveMode::NonRecursive)?;
        Ok(Self {
            changed,
            _watcher: watcher,
        })
    }

    /// Whether the file may have changed since the last call.
    pub fn take(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use super::*;
    use crate::render::tests::TempDir;

    #[test]
    fn reports_writes_and_replacements_of_the_file_only() {
        let dir = TempDir::new("watch 감시");
        let path = dir.0.join("원고.pdf");
        std::fs::write(&path, "1").unwrap();
        let (tx, rx) = channel();
        let watch = Watch::start(&path, move || tx.send(()).unwrap()).unwrap();
        let wait = Duration::from_secs(5);

        std::fs::write(dir.0.join("other.txt"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());

        std::fs::write(&path, "22").unwrap();
        rx.recv_timeout(wait).expect("a write");
        std::thread::sleep(Duration::from_millis(200));
        assert!(watch.take());
        assert!(!watch.take());

        std::fs::write(dir.0.join("new.tmp"), "333").unwrap();
        std::fs::rename(dir.0.join("new.tmp"), &path).unwrap();
        rx.recv_timeout(wait).expect("a replacement");
        assert!(watch.take());
    }
}
