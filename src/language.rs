//! The display language, and all text that the window shows.
//!
//! Each entry of [`texts!`] has the Korean and the English text, so the app does not compile if one
//! is missing. A test finds Korean text in the other modules.

use std::sync::atomic::{AtomicBool, Ordering};

use rune::Label;
use rune_kit::diff::{DiffLabel, FileStatus};

/// The language setting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Language {
    /// Korean if Windows is displayed in Korean, and English otherwise.
    #[default]
    System,
    Korean,
    English,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::System, Language::Korean, Language::English];

    /// The value of the language field in settings.json.
    pub fn id(self) -> &'static str {
        match self {
            Language::System => "system",
            Language::Korean => "ko",
            Language::English => "en",
        }
    }

    /// Each language has its own name, so that its readers can find it in any language.
    pub fn label(self) -> &'static str {
        match self {
            Language::System => follow_system(),
            Language::Korean => "한국어",
            Language::English => "English",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Language::ALL.into_iter().find(|l| l.id() == id)
    }

    /// Whether the window shows Korean text with this setting.
    pub fn is_korean(self) -> bool {
        match self {
            Language::System => windows_is_korean(),
            Language::Korean => true,
            Language::English => false,
        }
    }

    /// Show all text in this language from now on. Messages that were written before stay as they are.
    pub fn apply(self) {
        set_korean(self.is_korean());
        rune::set_labels(own_label);
    }
}

/// Tests compare Korean text on any computer.
#[cfg(test)]
fn windows_is_korean() -> bool {
    true
}

#[cfg(not(test))]
fn windows_is_korean() -> bool {
    starts_with_korean(&rune::system_languages())
}

/// Windows lists the display language first, and then the languages that replace it when a program
/// does not support it.
fn starts_with_korean(languages: &[String]) -> bool {
    let first = languages.first().map(|l| l.to_lowercase());
    first.is_some_and(|l| l == "ko" || l.starts_with("ko-"))
}

/// Threads that read files also write messages.
#[cfg(not(test))]
static KOREAN: AtomicBool = AtomicBool::new(true);

// Tests run at the same time in threads of one process. Each has its own language.
#[cfg(test)]
thread_local! {
    static KOREAN: AtomicBool = const { AtomicBool::new(true) };
}

#[cfg(not(test))]
fn set_korean(korean: bool) {
    KOREAN.store(korean, Ordering::Relaxed);
}

#[cfg(test)]
fn set_korean(korean: bool) {
    KOREAN.with(|k| k.store(korean, Ordering::Relaxed));
}

/// Whether the window shows Korean text.
#[cfg(not(test))]
pub fn is_korean() -> bool {
    KOREAN.load(Ordering::Relaxed)
}

#[cfg(test)]
pub fn is_korean() -> bool {
    KOREAN.with(|k| k.load(Ordering::Relaxed))
}

/// Define a function for each text. One without parameters returns a `&'static str`. The others
/// insert their parameters and return a `String`.
macro_rules! texts {
    ($($name:ident $parameters:tt $korean:literal, $english:literal;)*) => {
        $(texts!(@one $name $parameters $korean $english);)*

        /// Every text, for the tests.
        #[cfg(test)]
        const ALL: &[(&str, &str, &str)] = &[$((stringify!($name), $korean, $english)),*];
    };
    (@one $name:ident () $korean:literal $english:literal) => {
        pub fn $name() -> &'static str {
            if is_korean() { $korean } else { $english }
        }
    };
    (@one $name:ident ($($parameter:ident: $kind:ty),+) $korean:literal $english:literal) => {
        pub fn $name($($parameter: $kind),+) -> String {
            if is_korean() { format!($korean) } else { format!($english) }
        }
    };
}

texts! {
    // Tabs, panes and menus.
    add_tab() "탭 추가", "Add tab";
    close_tab() "탭 닫기", "Close tab";
    open_file() "파일 열기", "Open file";
    open_folder() "폴더 열기", "Open folder";
    open_server_folder() "서버 폴더 열기", "Open server folder";
    drop_here() "파일이나 폴더를 이 창에 끌어다 놓으세요.", "Drop a file or folder into this window.";
    choose_from_list() "왼쪽 목록에서 파일을 선택하면 이곳에 내용이 표시됩니다.", "Choose a file from the list on the left to show it here.";
    split() "나누기", "Split";
    split_panes() "좌우로 나누기", "Split into two panes";
    // Not "Merge", because the diff viewer is about Git.
    join() "합치기", "Join";
    join_panes() "하나로 합치기", "Join into one pane";
    resize_panes() "좌우 칸 너비 조절", "Resize panes";
    move_left() "왼쪽으로 옮기기", "Move to the left pane";
    move_right() "오른쪽으로 옮기기", "Move to the right pane";
    copy_left() "왼쪽에도 열기", "Also open in the left pane";
    copy_right() "오른쪽에도 열기", "Also open in the right pane";
    move_to_window() "새 창으로 옮기기", "Move to a new window";
    close() "닫기", "Close";

    // The view menu.
    view() "보기", "View";
    // The same in both, so that nobody gets stuck in a language that they cannot read.
    language(value: &str) "언어 / Language: {value}", "언어 / Language: {value}";
    follow_system() "시스템 설정 따르기", "Follow system settings";
    theme(value: &str) "테마: {value}", "Theme: {value}";
    light() "밝게", "Light";
    dark() "어둡게", "Dark";
    text_font() "본문 글꼴", "Body font";
    code_font() "코드 글꼴", "Code font";
    word_wrap() "자동 줄바꿈", "Word wrap";
    korean_break(value: &str) "줄 나눔 기준: {value}", "Break Korean lines between: {value}";
    break_words() "어절", "Words";
    break_letters() "글자", "Letters";
    copy_visibility_prompt() "파일 표시 설정 프롬프트 복사", "Copy file visibility prompt";
    edit_settings() "설정 파일 열기", "Open settings file";
    new_window() "새 창", "New window";
    // Closes every window. The next start restores them.
    quit() "모두 종료", "Exit";

    // Leave a blank line for the user to add their request after pasting.
    visibility_prompt()
        "눈자리(Nunjari)는 Git이 무시하는 파일을 기본적으로 숨기는 읽기 전용 문서 뷰어입니다.\n\n\
         아래 요청에 맞게 Git 저장소 루트의 .nunjari.json을 설정해 주세요.\n\n\
         예시\n\
         {\"fileScanInclusions\": [\"build/paper.pdf\", \"output/**/*.sol\"]}\n\n\
         저장소 루트 기준의 Git glob 패턴을 사용하고 경로는 /로 구분하세요.\n\
         포함 규칙만 지원합니다. 파일이 없으면 만들고 관련 없는 기존 규칙은 유지하세요.\n\
         .gitignore와 Git 추적 상태는 변경하지 마세요.\n\n\
         요청 사항:\n\n",
        "Nunjari is a read-only document viewer that hides Git-ignored files by default.\n\n\
         Configure .nunjari.json at the Git repository root to show the files I request below.\n\n\
         Example\n\
         {\"fileScanInclusions\": [\"build/paper.pdf\", \"output/**/*.sol\"]}\n\n\
         Use repository-relative Git glob patterns with forward slashes.\n\
         Only inclusion rules are supported. Create the file if needed and preserve unrelated rules.\n\
         Leave .gitignore and Git tracking unchanged.\n\n\
         My request:\n\n";
    prompt_copied() "프롬프트를 복사했습니다. AI 채팅에 붙여 넣고 원하는 파일을 설명하세요.", "Prompt copied. Paste it into your AI chat and describe the files you want to see.";
    prompt_not_copied() "프롬프트를 클립보드에 복사하지 못했습니다.", "Could not copy the prompt to the clipboard.";

    // The menu of selected text.
    copy() "복사", "Copy";
    copy_reference() "참조 복사", "Copy reference";
    reference_not_copied(problem: &str) "참조를 복사하지 않았습니다. {problem}", "The reference was not copied. {problem}";
    selection_changed() "메뉴를 연 뒤 문서나 선택한 내용이 바뀌었습니다.", "The document or the selection has changed since the menu opened.";
    path_not_written() "파일 경로에 텍스트로 적을 수 없는 문자가 있습니다.", "The path of the file has characters that cannot be written as text.";

    // About this program.
    about() "Nunjari 정보", "About Nunjari";
    version(number: &str) "버전 {number}", "Version {number}";
    built_from(commit: &str) "커밋 {commit}에서 빌드했습니다.", "Built from commit {commit}.";
    built_after(commit: &str) "커밋 {commit}에 커밋하지 않은 변경을 더해 빌드했습니다.", "Built from commit {commit} with uncommitted changes.";
    licensed() "Nunjari는 MIT 라이선스로 배포합니다.", "Nunjari is distributed under the MIT License.";
    settings_at(path: &str) "설정 파일: {path}", "Settings file: {path}";
    open_repository() "GitHub 저장소 열기", "Open GitHub repository";
    show_licenses() "라이선스 보기", "Show licenses";
    licenses_not_written(problem: &str) "라이선스 파일을 만들지 못했습니다. {problem}", "Could not write the license file. {problem}";

    // Sizes.
    font_size() "글꼴 크기", "Font size";
    zoom() "확대 비율", "Zoom";
    smaller() "축소", "Smaller";
    larger() "확대", "Larger";
    fit_width() "너비 맞춤", "Fit width";
    fit_picture() "창에 맞춤", "Fit";
    own_size() "원본 크기", "Actual size";
    default_size() " (기본)", " (default)";
    keep_size() "현재 크기를 기본값으로 설정", "Use this size as the default";

    // Images.
    large_image_file(megabytes: f64) "이미지 파일이 너무 커서({megabytes:.0} MB) 열지 않았습니다.", "The image file is too large to open ({megabytes:.0} MB).";
    large_image(width: u32, height: u32) "이미지가 너무 커서({width} × {height}) 표시할 수 없습니다.", "The image is too large to show ({width} × {height}).";
    image_not_shown(problem: &str) "이미지를 표시하지 못했습니다. {problem}", "Could not show the image. {problem}";
    damaged() "파일이 손상되었을 수 있습니다.", "The file may be damaged.";
    reduced() "메모리를 아끼려고 원본보다 낮은 해상도로 표시합니다.", "Shown below its own resolution to save memory.";
    // What an SVG preview lacks. The items follow the first text.
    not_exact(items: &str) "원본과 다를 수 있습니다: {items}", "May differ from the original: {items}";
    outside_files(count: usize) "외부 파일 {count}개를 불러오지 않음", "{count} external files not loaded";
    broken_images(count: usize) "내장 이미지 {count}개를 표시하지 못함", "{count} embedded images not shown";
    missing_text() "일부 텍스트를 표시하지 못함", "some text not shown";
    letters_without_font(letters: &str) "글꼴에 없는 글자({letters})", "characters without a font ({letters})";
    html_as_text() "HTML을 일반 텍스트로 표시", "HTML shown as plain text";
    straight_text() "곡선을 따라가는 글자를 직선으로 표시", "text on a curve shown straight";
    not_animated() "애니메이션을 재생하지 않음", "animations not played";
    no_scripts() "스크립트를 실행하지 않음", "scripts not run";
    other_fonts() "파일에 들어 있는 글꼴을 사용하지 않음", "embedded fonts not used";
    unknown_names(names: &str) "지원하지 않는 속성({names})", "unsupported properties ({names})";

    // The settings file.
    settings_not_opened(problem: &str) "설정 파일을 열지 못했습니다. {problem}", "Could not open the settings file. {problem}";
    settings_not_saved(problem: &str) "설정을 저장하지 못했습니다. {problem}", "Could not save the settings. {problem}";
    settings_not_read(problem: &str) "settings.json을 읽지 못했습니다. {problem}", "Could not read settings.json. {problem}";
    settings_broken(line: usize) "settings.json의 {line}번째 줄 근처에 오류가 있습니다. 이 파일의 설정을 적용하지 않았습니다.", "settings.json has an error near line {line}. Its settings were not applied.";
    settings_wrong(names: &str) "settings.json에 알 수 없는 항목이나 잘못된 값이 있습니다({names}). 잘못된 값에는 기본값을 사용합니다.", "settings.json has unknown items or invalid values ({names}). Invalid values are replaced by the defaults.";
    settings_kept() "앱에서 설정을 변경하면 기존 파일을 settings.json.bad로 복사한 뒤 새 설정을 저장합니다.", "If you change a setting in the app, it copies this file to settings.json.bad before it saves the new settings.";

    // The font list.
    font_name() "글꼴 이름", "Font name";
    default_font() "기본값", "Default";
    no_hangul() "한글 없음", "No Hangul";
    no_such_font() "검색어와 일치하는 글꼴이 없습니다.", "No font matches the query.";
    font_preview() "선택한 글꼴을 바로 미리 볼 수 있습니다. Enter를 누르면 저장하고 Esc를 누르면 취소합니다.", "The window shows the selected font at once. Press Enter to save it, or Esc to cancel.";

    // The file list.
    file_list() "파일 목록", "File list";
    files() "파일", "Files";
    changed_files() "변경된 파일 목록", "List of changed files";
    changed() "변경", "Changed";
    refresh() "새로 고침", "Refresh";
    refresh_list() "목록 새로 고침", "Refresh list";
    close_folder() "폴더 닫기", "Close folder";
    find() "찾기", "Find";
    find_file() "파일 찾기", "Find file";
    file_name() "파일 이름", "File name";
    open_folder_first() "파일을 이름으로 찾으려면 먼저 폴더를 여세요.", "To find files by name, open a folder first.";
    reading_files() "파일 목록을 읽는 중입니다.", "Reading the file list.";
    files_not_read(problem: &str) "파일 목록을 읽을 수 없습니다: {problem}", "Could not read the file list: {problem}";
    files_cut(count: usize) "파일 목록을 일부만 읽어 파일 {count}개만 검색했습니다.", "Only a part of the file list was read. Files searched: {count}";
    no_files() "이 폴더에 검색할 파일이 없습니다.", "This folder has no files to search.";
    show_all_files() "모든 파일 표시", "Show all files";
    apply_filters() "파일 표시 규칙 적용", "Apply file filters";
    search_all_files() "모든 파일에서 찾기", "Search all files";
    no_such_file() "검색어와 일치하는 파일이 없습니다.", "No file matches the query.";
    folder_not_read() "폴더를 읽을 수 없습니다", "Could not read the folder";
    project_not_read() ".nunjari.json을 읽을 수 없습니다. 기본 파일 목록을 표시합니다.", "Could not read .nunjari.json. Showing the default file list.";
    project_too_large() ".nunjari.json이 16 KiB를 초과해 기본 파일 목록을 표시합니다.", ".nunjari.json exceeds 16 KiB. Showing the default file list.";
    invalid_inclusions() ".nunjari.json의 형식이나 파일 경로가 잘못되었습니다. 기본 파일 목록을 표시합니다.", "Invalid JSON or file patterns in .nunjari.json. Showing the default file list.";
    inclusions_failed() ".nunjari.json에 지정한 파일을 찾는 중에 오류가 발생했습니다. 기본 파일 목록을 표시합니다.", "Could not list files matching .nunjari.json. Showing the default file list.";

    // Servers.
    server_name() "서버 이름", "Server name";
    server_list() "서버 목록", "Server list";
    back_to_servers() "← 서버 목록", "← Servers";
    choose_server() "서버를 고르거나 이름을 입력하세요. SSH 키로 접속할 수 있어야 합니다.", "Choose a server or enter its name. You must be able to connect with an SSH key.";
    no_servers() "표시할 서버가 없습니다. 서버 이름을 직접 입력하세요.", "There are no servers to show. Enter the name of a server.";
    no_ssh_config() "~/.ssh/config 파일을 찾을 수 없습니다. 서버 이름을 직접 입력하세요.", "Could not find ~/.ssh/config. Enter the name of a server.";
    ssh_config_denied() "~/.ssh/config 파일에 접근할 수 없습니다. 파일 권한을 확인하세요.", "Could not access ~/.ssh/config. Check the permissions of the file.";
    ssh_config_not_read() "~/.ssh/config 파일을 읽을 수 없습니다. 파일 경로와 상태를 확인하세요.", "Could not read ~/.ssh/config. Check the path and the state of the file.";
    bad_server_name() "서버 이름이 올바르지 않습니다. 입력한 이름을 확인하세요.", "This is not a valid server name. Check the name.";
    path() "경로", "Path";
    open_this_folder() "이 폴더 열기", "Open this folder";
    refresh_folder() "폴더 새로 고침", "Refresh folder";
    files_here(count: usize) "파일 {count}개", "Files: {count}";
    no_folders() "하위 폴더가 없습니다.", "This folder has no subfolders.";
    reading_folders() "폴더 목록을 읽는 중입니다.", "Reading the folder list.";
    folders_not_read(problem: &str) "폴더 목록을 읽을 수 없습니다: {problem}", "Could not read the folder list: {problem}";
    folder_not_opened() "폴더를 열 수 없습니다", "Could not open the folder";
    ssh_not_started(problem: &str) "ssh를 실행할 수 없습니다: {problem}", "Could not run ssh: {problem}";
    not_connected() "서버에 연결할 수 없습니다", "Could not connect to the server";
    bad_answer() "서버의 응답을 읽을 수 없습니다.", "Could not read the answer of the server.";

    // Documents.
    opening() "여는 중입니다.", "Opening.";
    no_file() "파일을 찾을 수 없습니다.", "Could not find the file.";
    file_not_read() "파일을 읽을 수 없습니다", "Could not read the file";
    folder_needs_slash() "폴더를 열려면 경로 끝에 /를 붙이세요.", "To open a folder, add / to the end of the path.";
    old_contents(problem: &str) "{problem} 이전 내용을 표시합니다.", "{problem} The previous contents are shown.";
    pdf_not_loaded(problem: &str) "PDF를 불러오지 못했습니다: {problem}", "Could not load the PDF: {problem}";
    not_a_pdf() "PDF로 열 수 없는 파일입니다.", "This file cannot be opened as a PDF.";
    page(number: usize) "페이지 {number}", "Page {number}";
    text_not_loaded(problem: &str) "텍스트를 불러오지 못했습니다: {problem}", "Could not load the text: {problem}";
    not_text() "바이너리 파일이거나 UTF-8로 읽을 수 없어 내용을 표시하지 않습니다.", "The contents are not shown, because the file is binary or not valid UTF-8.";
    large_file(megabytes: f64) "파일 크기가 {megabytes:.1} MB입니다. 이 파일을 열까요?", "The size of this file is {megabytes:.1} MB. Do you want to open it?";
    open() "열기", "Open";
    document() "문서", "Document";
    show_document() "렌더링한 문서 보기", "Show the rendered document";
    source() "원문", "Source";
    show_source() "원문 보기", "Show the source";
    preview() "미리보기", "Preview";
    show_preview() "그림으로 보기", "Show the picture";
    line_number() "줄 번호", "Go to line";
    lines(count: usize) "{count}줄", "Lines: {count}";

    // The search bar.
    search() "검색", "Search";
    previous_match() "이전 결과", "Previous match";
    next_match() "다음 결과", "Next match";
    close_search() "검색 닫기", "Close search";
    searching(count: usize) "검색 중 · {count}개", "Searching · {count}";
    matches(count: usize) "{count}개", "{count} found";
    no_text() "검색할 텍스트 없음", "No text to search";

    // SyncTeX.
    reading_synctex() "SyncTeX 파일을 읽는 중입니다.", "Reading the SyncTeX file.";
    synctex_not_read() "SyncTeX 파일을 읽지 못했습니다.", "Could not read the SyncTeX file.";
    no_synctex(name: &str) "{name} 파일을 찾지 못했습니다. TeX에 -synctex=1 옵션을 지정해 PDF를 다시 만드세요.", "Could not find {name}. Build the PDF again with the TeX option -synctex=1.";
    synctex_too_large(name: &str) "{name}: 파일 크기가 허용 한도를 초과했습니다.", "{name}: The file is larger than the limit.";
    synctex_not_unpacked(name: &str) "{name}: 압축을 풀 수 없습니다.", "{name}: Could not decompress the file.";
    no_source_line() "클릭한 위치에 해당하는 소스 줄을 찾지 못했습니다.", "Could not find the source line for this position.";
    no_place_in_pdf() "이 줄에 해당하는 위치를 PDF에서 찾지 못했습니다.", "Could not find this line in the PDF.";
    no_pdf() "이 소스에 해당하는 PDF를 찾지 못했습니다. 전체 문서의 PDF를 열고 다시 시도하세요.", "Could not find a matching PDF. Open the PDF for the full document and try again.";
    choose_pdf() "이동할 PDF 선택", "Choose a PDF to open";
    too_many_pdfs() "확인할 PDF가 너무 많습니다. 해당 PDF를 열고 다시 시도하세요.", "Too many PDFs to check. Open the PDF you want and try again.";

    // Uncommitted changes.
    changes() "변경 내용", "Changes";
    reading_changes() "변경 내용을 읽는 중입니다.", "Reading the changes.";
    changes_not_started(problem: &str) "변경 내용을 불러오는 작업을 시작하지 못했습니다: {problem}", "Could not start to read the changes: {problem}";
    no_changes() "선택한 범위에 변경 내용이 없습니다.", "There are no changes in the selected scope.";
    nothing_to_compare() "선택한 범위에서 비교할 내용이 없습니다. 왼쪽 목록에서 파일을 선택하세요.", "There is nothing to compare in the selected scope. Choose a file from the list on the left.";
    no_automatic_refresh() "자동 새로 고침 안 됨", "No automatic refresh";
    scope() "비교 범위", "Scope";
    all_changes() "전체", "All";
    staged() "스테이징함", "Staged";
    unstaged() "스테이징 안 함", "Unstaged";
    diff_layout() "보기 방식", "Layout";
    unified() "합쳐 보기", "Unified";
    side_by_side() "나눠 보기", "Side by side";
    previous() "이전", "Previous";
    previous_change() "이전 변경", "Previous change";
    next() "다음", "Next";
    next_change() "다음 변경", "Next change";
    untracked() "미추적", "Untracked";
    conflict() "충돌", "Conflict";
    modified() "수정", "Modified";
    added() "추가", "Added";
    deleted() "삭제", "Deleted";
    renamed() "이름 변경", "Renamed";
    copied() "복사", "Copied";
    git_not_started(problem: &str) "Git을 실행할 수 없습니다: {problem}", "Could not run Git: {problem}";
    git_failed() "Git 명령이 실패했습니다", "The Git command failed";
}

pub fn status(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Modified => modified(),
        FileStatus::Added => added(),
        FileStatus::Deleted => deleted(),
        FileStatus::Renamed => renamed(),
        FileStatus::Copied => copied(),
    }
}

/// Text in the diff view. Rune has the English text.
pub fn diff_label(label: DiffLabel<'_>) -> Option<String> {
    if !is_korean() {
        return None;
    }
    Some(match label {
        DiffLabel::List => changes().into(),
        DiffLabel::NoNewlineAtEndOfFile => "파일 끝에 줄바꿈 없음".into(),
        DiffLabel::UnchangedLines(n) => format!("변경되지 않은 {n}줄"),
        DiffLabel::ShowHiddenLines(n) | DiffLabel::ShowAllLines(n) => format!("{n}줄 모두 펼치기"),
        DiffLabel::ShowMoreLinesAbove(n) => format!("위로 {n}줄 펼치기"),
        DiffLabel::ShowMoreLinesBelow(n) => format!("아래로 {n}줄 펼치기"),
        DiffLabel::ExpandFile => "파일 펼치기".into(),
        DiffLabel::CollapseFile => "파일 접기".into(),
        DiffLabel::FileStatus(of) => status(of).into(),
        DiffLabel::BinaryFile => "바이너리 파일의 내용은 표시하지 않습니다.".into(),
        DiffLabel::MovedWithoutChanges => "내용은 그대로이고 경로만 바뀌었습니다.".into(),
        DiffLabel::ModeChanged => "파일 모드가 변경됐습니다.".into(),
        DiffLabel::EmptyFile => "빈 파일".into(),
        DiffLabel::NoChanges => "변경 내용 없음".into(),
        _ => return None,
    })
}

/// Text in the menus that Rune opens on a right click. Rune has the English text.
fn own_label(label: Label<'_>) -> Option<String> {
    if !is_korean() {
        return None;
    }
    let text = match label {
        Label::Cut => "잘라내기",
        Label::Copy => copy(),
        Label::Paste => "붙여넣기",
        Label::SelectAll => "모두 선택",
        Label::Undo => "실행 취소",
        Label::Redo => "다시 실행",
        Label::OpenLink => "링크 열기",
        Label::CopyLink => "링크 복사",
        Label::Close => "닫기",
        _ => return None,
    };
    Some(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_hangul(text: &str) -> bool {
        text.chars().any(|c| matches!(c, 'ㄱ'..='ㅣ' | '가'..='힣'))
    }

    #[test]
    fn the_language_of_windows_is_the_first_one() {
        let korean = |tags: &[&str]| {
            let tags: Vec<String> = tags.iter().map(|t| t.to_string()).collect();
            starts_with_korean(&tags)
        };
        assert!(korean(&["ko-KR", "en-US"]) && korean(&["ko"]));
        assert!(!korean(&["en-US", "ko-KR"]) && !korean(&["kok-IN"]) && !korean(&[]));
    }

    #[test]
    fn both_languages_have_the_same_parameters() {
        let parameters = |text: &str| {
            let mut names: Vec<_> = text.split('{').skip(1).collect();
            names
                .iter_mut()
                .for_each(|n| *n = n.split('}').next().unwrap());
            names.sort_unstable();
            names.join(" ")
        };
        for (name, korean, english) in ALL {
            assert_eq!(parameters(korean), parameters(english), "{name}");
            let both = *name == "language";
            assert!(
                !english.is_empty() && has_hangul(english) == both,
                "{name}: {english}"
            );
        }
    }

    #[test]
    fn no_other_module_has_korean_text() {
        // Names of fonts, and ranges of letters.
        let allowed = [
            ("fonts.rs", "\", \""),
            ("fonts.rs", "'가'"),
            ("words.rs", "'가'..='힣'"),
        ];
        let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut read = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if !name.ends_with(".rs") || name.ends_with("_tests.rs") || name == "language.rs" {
                    continue;
                }
                read += 1;
                let text = std::fs::read_to_string(&path).unwrap();
                // The tests come last.
                let mut code = text.lines().take_while(|l| !l.ends_with("mod tests {"));
                let korean = code.find(|line| {
                    let allowed = allowed
                        .iter()
                        .any(|(n, part)| *n == name && line.contains(part));
                    has_hangul(line) && !line.trim_start().starts_with("//") && !allowed
                });
                assert!(korean.is_none(), "{name}: {korean:?}");
            }
        }
        assert!(read > 20, "{read} files");
    }
}
