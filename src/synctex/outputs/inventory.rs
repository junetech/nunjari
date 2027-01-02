//! Read project files in bounded batches. Parse both local and remote settings in Rust.
use super::Location;
use crate::ssh::{self, Stop};
use std::io::Read;
use std::path::Path;

#[derive(Default)]
pub(super) struct Inventory {
    pub files: Vec<Location>,
    pub text: Vec<(Location, String)>,
    pub overflow: bool,
}

fn regular(path: &Path, directory: bool) -> bool {
    use std::os::windows::fs::MetadataExt;
    path.symlink_metadata().is_ok_and(|m| {
        // Exclude junctions as well as symbolic links.
        m.file_attributes() & 0x400 == 0 && if directory { m.is_dir() } else { m.is_file() }
    })
}

impl Inventory {
    pub fn scan(
        &mut self,
        top: &Location,
        source: &Location,
        dirs: &[Location],
        stop: &Stop,
    ) -> Result<(), String> {
        if dirs.is_empty() || stop.is_stopped() {
            return Ok(());
        }
        if let Some(host) = top.server() {
            let mut names = vec![top.path(), source.path()];
            names.extend(dirs.iter().map(Location::path));
            let args: Vec<_> = names.iter().map(String::as_str).collect();
            let done = ssh::run_until(host, include_str!("list.sh"), &args, stop)?;
            if done.code != 0 {
                return Err(crate::language::bad_answer().to_owned());
            }
            let mut records = done.output.split(|b| *b == 0);
            while let Some(record) = records.next() {
                if record == b"x" {
                    self.overflow = true;
                    break;
                }
                let Some((&tag, path)) = record.split_first() else {
                    continue;
                };
                let content = (tag == b't').then(|| records.next()).flatten();
                let Ok(path) = std::str::from_utf8(path) else {
                    continue;
                };
                let Some(at) = Location::remote(host, path) else {
                    continue;
                };
                let parent = at.parent();
                if !dirs.contains(&parent)
                    && !(at.name() == "settings.json"
                        && parent.name() == ".vscode"
                        && dirs.contains(&parent.parent()))
                {
                    continue;
                }
                match (tag, content) {
                    (b'f', _) if at.has_extension(&["pdf"]) || path.ends_with(".synctex.gz") => {
                        self.files.push(at)
                    }
                    (b't', Some(bytes)) => self.add_text(at, bytes),
                    _ => {}
                }
            }
            return Ok(());
        }
        let Location::Local(top) = top else {
            unreachable!()
        };
        let mut metadata = 24;
        let mut records = 8;
        let mut remaining = 256;
        for dir in dirs {
            let Location::Local(path) = dir else {
                unreachable!()
            };
            if stop.is_stopped() {
                break;
            }
            if !path
                .ancestors()
                .take_while(|p| *p != top)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .all(|p| regular(p, true))
            {
                continue;
            }
            let Ok(entries) = path.read_dir() else {
                continue;
            };
            let mut read = |at: Location, count: &mut usize, size: u64| {
                let Location::Local(p) = &at else { return };
                if *count == 0 || !regular(p, false) {
                    return;
                }
                *count -= 1;
                let mut bytes = Vec::new();
                if std::fs::File::open(p)
                    .and_then(|f| f.take(size).read_to_end(&mut bytes))
                    .is_ok()
                {
                    self.add_text(at, &bytes);
                }
            };
            if source.parent().same(dir) {
                read(source.clone(), &mut metadata, 65536);
            }
            for name in [".latexmkrc", "latexmkrc"] {
                read(dir.join(name), &mut metadata, 65536);
            }
            if regular(&path.join(".vscode"), true) {
                read(dir.join(".vscode/settings.json"), &mut metadata, 65536);
            }
            let mut files = Vec::new();
            for entry in entries.flatten() {
                if stop.is_stopped() {
                    return Ok(());
                }
                let file = Location::Local(entry.path());
                if file.has_extension(&["fls"]) {
                    read(file, &mut records, 262144);
                } else if (file.has_extension(&["pdf"])
                    || file.name().to_ascii_lowercase().ends_with(".synctex.gz"))
                    && regular(&entry.path(), false)
                {
                    if remaining == 0 {
                        self.overflow = true;
                        return Ok(());
                    }
                    remaining -= 1;
                    files.push(file);
                }
            }
            self.files.extend(files);
        }
        Ok(())
    }

    fn add_text(&mut self, file: Location, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        self.text
            .push((file, text.trim_start_matches('\u{feff}').to_owned()));
    }
}
