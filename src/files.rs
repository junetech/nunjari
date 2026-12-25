//! Finds a file of the folder by a part of its name, as `Ctrl+P` does in VS Code.

use rune::El;
use rune_kit::Kit;

use crate::choice::{About, Choice, find};
use crate::folder::Folder;

static ABOUT: About = About {
    title: "파일 찾기",
    asks: "파일 이름",
    rows: 14,
    label: |path| {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        (name.to_owned(), folder.to_owned())
    },
};

pub struct Files {
    pub list: Choice,
    /// The number of files searched.
    count: usize,
}

impl Files {
    pub fn new(folder: Option<&Folder>) -> Self {
        let mut files = Files {
            list: Choice::new(&ABOUT),
            count: 0,
        };
        files.search(folder, None);
        files
    }

    /// Searches again after the query or the files have changed. Chooses the best match unless
    /// `chosen` is still found.
    pub fn search(&mut self, folder: Option<&Folder>, chosen: Option<&str>) {
        let files = folder.and_then(Folder::files).unwrap_or_default();
        self.count = files.len();
        let found = find(files, &self.list.query.text, |f| f.into());
        self.list.show(found, chosen);
    }

    /// Why there is nothing to choose, or not everything.
    fn note(&self, folder: Option<&Folder>) -> Option<String> {
        let Some(folder) = folder else {
            return Some("파일을 이름으로 찾으려면 먼저 폴더를 여세요.".to_owned());
        };
        if folder.files().is_none() {
            let message = folder.files_error().unwrap_or("파일 목록을 읽는 중입니다.");
            return Some(message.to_owned());
        }
        if folder.files_cut() {
            let count = self.count;
            return Some(format!(
                "파일 목록을 일부만 읽어 파일 {count}개만 검색했습니다."
            ));
        }
        let none = self.list.is_empty();
        none.then(|| {
            if self.list.query.text.trim().is_empty() {
                "이 폴더에 검색할 파일이 없습니다.".to_owned()
            } else {
                "검색어와 일치하는 파일이 없습니다.".to_owned()
            }
        })
    }

    pub fn view(&self, folder: Option<&Folder>, k: &Kit, dark: bool) -> El {
        self.list.view(self.note(folder), k, dark)
    }
}
