//! The display language and all user interface text.
//!
//! Each [`texts!`] entry requires both Korean and English. A test flags Korean text in other modules.

use std::sync::atomic::{AtomicBool, Ordering};

use rune::Label;
use rune_kit::diff::DiffLabel;

/// The language setting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Language {
    /// Korean if the Windows display language is Korean, English otherwise.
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

    /// Show each language name in that language, regardless of the current setting.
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

    /// Use this language for new text. Existing messages keep their original language.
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

// Tests run concurrently in one process. Each thread has its own language.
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
    close_tab() "탭 닫기", "Close tab";
    open_file() "파일 열기", "Open file";
    open_folder() "폴더 열기", "Open folder";
    open_server_folder() "서버 폴더 열기", "Open server folder";
    drop_here() "파일이나 폴더를 이 창에 끌어다 놓으세요.", "Drop a file or folder into this window.";
    choose_from_list() "왼쪽 목록에서 파일을 선택하면 여기에 표시됩니다.", "Select a file on the left to view it here.";
    split_panes() "좌우로 나누기", "Split into two panes";
    // Not "Merge", because the diff viewer is about Git.
    join_panes() "하나로 합치기", "Join panes";
    resize_panes() "좌우 칸 너비 조절", "Resize panes";
    move_left() "왼쪽으로 옮기기", "Move to the left pane";
    move_right() "오른쪽으로 옮기기", "Move to the right pane";
    copy_left() "왼쪽에도 열기", "Also open in the left pane";
    copy_right() "오른쪽에도 열기", "Also open in the right pane";
    move_to_window() "새 창으로 옮기기", "Move to a new window";
    close() "닫기", "Close";

    // The view menu.
    view() "보기", "View";
    // Keep the language menu recognizable in either language.
    language(value: &str) "언어 / Language: {value}", "언어 / Language: {value}";
    follow_system() "시스템 설정 따르기", "Follow system settings";
    theme(value: &str) "테마: {value}", "Theme: {value}";
    light() "밝게", "Light";
    dark() "어둡게", "Dark";
    text_font() "본문 글꼴", "Body font";
    code_font() "코드 글꼴", "Code font";
    word_wrap() "자동 줄바꿈", "Word wrap";
    korean_break(value: &str) "줄 나눔 기준: {value}", "Korean line breaks: {value}";
    break_words() "어절", "Words";
    break_letters() "글자", "Letters";
    copy_visibility_prompt() "파일 표시 설정 프롬프트 복사", "Copy file visibility prompt";
    edit_settings() "설정 파일 열기", "Open settings file";
    new_window() "새 창", "New window";
    // Restore each window with an open tab or folder on the next launch.
    quit() "모두 종료", "Exit";

    create_visibility_prompt()
        "아래 예시를 바탕으로 Git 저장소 루트에 .nunjari.jsonc를 만들어 주세요.\n\
         주석은 그대로 두고 요청에 맞는 패턴을 넣어 주세요.\n\
         .gitignore와 Git 추적 상태는 변경하지 마세요.\n\n\
         ```jsonc\n\
         // 눈자리(Nunjari)는 읽기 전용 문서 뷰어입니다.\n\
         // Git이 무시하는 파일 중 다음 패턴에 맞는 파일을 기본 목록에 표시합니다.\n\
         // Git glob 패턴은 저장소 루트를 기준으로 작성합니다.\n\
         // 경로는 /로 구분합니다. 포함 규칙만 지원합니다.\n\
         // 예시: \"build/paper.pdf\", \"output/**/*.sol\"\n\
         // 안내: https://github.com/junetech/nunjari/blob/main/docs/file-visibility.md\n\
         {\n  \"fileScanInclusions\": []\n}\n```\n\n요청 사항:\n\n",
        "Create .nunjari.jsonc at the Git repository root using the template below.\n\
         Keep the comments and update the patterns to match my request.\n\
         Do not modify .gitignore or Git tracking.\n\n\
         ```jsonc\n\
         // Nunjari is a read-only file viewer.\n\
         // Show files that Git ignores if they match one of the patterns below.\n\
         // Patterns are Git globs relative to the repository root.\n\
         // Use forward slashes. Only inclusion rules are supported.\n\
         // Examples: \"build/paper.pdf\", \"output/**/*.sol\"\n\
         // Docs: https://github.com/junetech/nunjari/blob/main/docs/file-visibility.md\n\
         {\n  \"fileScanInclusions\": []\n}\n```\n\nMy request:\n\n";
    update_visibility_prompt()
        "요청에 맞게 Git 저장소 루트의 .nunjari.jsonc를 수정해 주세요.\n\
         주석과 요청에 관계없는 규칙은 그대로 두세요.\n\
         .gitignore와 Git 추적 상태는 변경하지 마세요.\n\n요청 사항:\n\n",
        "Update .nunjari.jsonc at the Git repository root to match my request.\n\
         Preserve comments and unrelated rules.\n\
         Do not modify .gitignore or Git tracking.\n\nMy request:\n\n";
    prompt_check_failed() ".nunjari.jsonc가 있는지 확인할 수 없어 프롬프트를 복사하지 못했습니다.", "Couldn’t copy the prompt because Nunjari couldn’t check for .nunjari.jsonc.";
    prompt_copied() "프롬프트를 복사했습니다. AI 채팅에 붙여 넣고 어떤 파일을 표시할지 적으세요.", "Prompt copied. Paste it into your AI chat and say which files to show.";
    prompt_not_copied() "프롬프트를 클립보드에 복사하지 못했습니다.", "Could not copy the prompt to the clipboard.";

    // The menu of selected text.
    copy() "복사", "Copy";
    copy_reference() "참조 복사", "Copy reference";
    open_side() "옆 칸에 열기", "Open to the Side";
    open_default() "기본 앱으로 열기", "Open with Default App";
    reveal_file() "파일 탐색기에서 보기", "Reveal in File Manager";
    copy_relative() "상대 경로 복사", "Copy Relative Path";
    copy_absolute() "절대 경로 복사", "Copy Absolute Path";
    download() "다운로드", "Download";
    downloaded(path: &str) "{path}에 저장했습니다.", "Saved to {path}";
    download_failed(problem: &str) "파일을 다운로드하지 못했습니다. {problem}", "Couldn’t download the file. {problem}";
    reference_not_copied(problem: &str) "참조를 복사하지 않았습니다. {problem}", "Reference not copied. {problem}";
    selection_changed() "메뉴를 연 뒤 문서나 선택한 내용이 바뀌었습니다.", "The document or selection changed after you opened the menu.";
    path_not_written() "파일 경로에 텍스트로 표현할 수 없는 문자가 있습니다.", "Cannot represent this file path as text.";

    // Links to web pages and mail addresses.
    ask_browser() "이 주소를 브라우저에서 열까요?", "Open this address in your browser?";
    open_browser() "브라우저에서 열기", "Open in browser";
    browser_not_opened() "브라우저를 열 수 없습니다.", "Couldn’t open the browser.";
    ask_mail() "이 주소로 메일을 작성할까요?", "Compose an email to this address?";
    open_mail() "메일 앱 열기", "Open mail app";
    mail_not_opened() "메일 앱을 열 수 없습니다.", "Couldn’t open the mail app.";
    mail_not_supported() "받는 사람의 주소 하나만 있는 메일 링크를 열 수 있습니다.", "Email links must contain just one address and no other fields.";
    copy_address() "주소 복사", "Copy address";
    address_copied() "주소를 복사했습니다.", "Address copied.";
    address_not_copied() "주소를 클립보드에 복사하지 못했습니다.", "Could not copy the address to the clipboard.";
    cancel() "취소", "Cancel";

    // About this program.
    about() "Nunjari 정보", "About Nunjari";
    version(number: &str) "버전 {number}", "Version {number}";
    built_from(commit: &str) "커밋 {commit}에서 빌드했습니다.", "Built from commit {commit}.";
    built_after(commit: &str) "커밋 {commit}에 아직 커밋하지 않은 변경 사항을 더해 빌드했습니다.", "Built from commit {commit} with uncommitted changes.";
    licensed() "Nunjari는 MIT 라이선스를 따릅니다.", "Nunjari uses the MIT License.";
    settings_at(path: &str) "설정 파일: {path}", "Settings file: {path}";
    open_repository() "GitHub 저장소 열기", "Open GitHub repository";
    show_licenses() "라이선스 보기", "Show licenses";
    licenses_not_written(problem: &str) "라이선스 파일을 만들지 못했습니다. {problem}", "Could not write the license file. {problem}";

    // Sizes.
    font_size() "글꼴 크기", "Font size";
    zoom() "확대율", "Zoom";
    smaller() "축소", "Smaller";
    larger() "확대", "Larger";
    fit_width() "너비 맞춤", "Fit width";
    fit_picture() "창에 맞춤", "Fit";
    own_size() "원본 크기", "Actual size";
    default_size() " (기본)", " (default)";
    keep_size() "현재 크기를 기본값으로 설정", "Use this size as the default";

    // Images.
    large_image_file(megabytes: f64) "이미지 파일({megabytes:.0} MB)이 너무 커서 열 수 없습니다.", "This image file ({megabytes:.0} MB) is too large to open.";
    large_image(width: u32, height: u32) "이미지({width} × {height})가 너무 커서 표시할 수 없습니다.", "This image ({width} × {height}) is too large to display.";
    image_not_shown(problem: &str) "이미지를 표시하지 못했습니다. {problem}", "Could not display the image. {problem}";
    damaged() "파일이 손상되었을 수 있습니다.", "The file may be damaged.";
    reduced() "메모리를 절약하려고 해상도를 낮춰 표시합니다.", "Displaying at a lower resolution to save memory.";
    // List SVG preview limitations after this message.
    not_exact(items: &str) "미리보기 제한 사항: {items}", "Preview limitations: {items}";
    outside_files(count: usize) "외부 파일 {count}개를 불러오지 않음", "external files skipped ({count})";
    broken_images(count: usize) "내장 이미지 {count}개를 표시하지 못함", "embedded images not shown ({count})";
    missing_text() "일부 텍스트를 표시하지 못함", "some text not shown";
    letters_without_font(letters: &str) "글꼴에 없는 글자({letters})", "characters missing from available fonts ({letters})";
    html_as_text() "HTML을 일반 텍스트로 표시", "HTML shown as plain text";
    straight_text() "곡선 위의 글자를 직선으로 표시", "curved text shown in a straight line";
    not_animated() "애니메이션을 재생하지 않음", "animations not played";
    no_scripts() "스크립트를 실행하지 않음", "scripts not run";
    other_fonts() "내장 글꼴을 사용하지 않음", "embedded fonts not used";
    unknown_names(names: &str) "지원하지 않는 속성({names})", "unsupported properties ({names})";

    // The settings file.
    settings_not_opened(problem: &str) "설정 파일을 열지 못했습니다. {problem}", "Could not open the settings file. {problem}";
    settings_not_saved(problem: &str) "설정을 저장하지 못했습니다. {problem}", "Could not save the settings. {problem}";
    settings_not_read(problem: &str) "settings.json을 읽지 못했습니다. {problem}", "Could not read settings.json. {problem}";
    settings_broken(line: usize) "settings.json의 {line}번째 줄 부근에 오류가 있어 설정을 적용하지 않았습니다.", "Error near line {line} in settings.json. Nunjari skipped this file.";
    settings_wrong(names: &str) "settings.json에 알 수 없는 항목이나 잘못된 값이 있습니다({names}). 잘못된 값은 기본값으로 대체합니다.", "Unknown settings or invalid values in settings.json ({names}). Nunjari uses defaults for invalid values.";
    settings_kept() "앱에서 설정을 바꾸면 기존 파일을 settings.json.bad로 백업한 뒤 저장합니다.", "If you change a setting in the app, Nunjari backs up the file as settings.json.bad before saving.";

    // The font list.
    font_name() "글꼴 이름", "Font name";
    default_font() "기본값", "Default";
    no_hangul() "한글 없음", "No Hangul";
    no_such_font() "검색어와 일치하는 글꼴이 없습니다.", "No matching fonts.";
    font_preview() "글꼴을 고르면 화면에서 미리 볼 수 있습니다. Enter로 저장하거나 Esc로 취소하세요.", "Select a font to preview it. Press Enter to save or Esc to cancel.";

    // The file list.
    file_list() "파일 목록", "File list";
    files() "파일", "Files";
    changed_files() "변경된 파일 목록", "Changed files";
    changed() "변경", "Changed";
    repository(name: &str) "저장소: {name}", "Repository: {name}";
    branch(name: &str) "브랜치: {name}", "Branch: {name}";
    refresh() "새로 고침", "Refresh";
    refresh_list() "목록 새로 고침", "Refresh list";
    close_folder() "폴더 닫기", "Close folder";
    find() "찾기", "Find";
    find_file() "파일 찾기", "Find file";
    file_name() "파일 이름", "File name";
    file_name_or_path() "파일 이름 또는 전체 경로", "File name or full path";
    open_folder_first() "전체 경로를 입력하거나 폴더를 열어 이름으로 검색하세요.", "Enter a full path or open a folder to search by name.";
    checking_file() "파일을 확인하는 중입니다.", "Checking file…";
    reading_files() "파일 목록을 읽는 중입니다.", "Reading the file list.";
    files_not_read(problem: &str) "파일 목록을 읽을 수 없습니다: {problem}", "Could not read the file list: {problem}";
    files_cut(count: usize) "목록을 끝까지 읽지 못해 파일 {count}개만 검색했습니다.", "Incomplete file list. Files searched: {count}";
    no_files() "이 폴더에 검색할 파일이 없습니다.", "No files to search in this folder.";
    filter_help() "모든 파일 표시\nGit이 무시하는 파일도 표시합니다.\n파일 목록에서 흐리게 표시된 항목을 오른쪽 클릭하면 표시 설정 프롬프트를 복사할 수 있습니다.", "Show all files\nShow files ignored by Git.\nRight-click a dimmed item in Files to copy a visibility prompt.";
    visibility_hint() "흐리게 표시된 파일이나 폴더를 오른쪽 클릭하거나 길게 누르면 표시 설정 프롬프트를 복사할 수 있습니다.", "Right-click or press and hold a dimmed file or folder to copy a visibility prompt.";
    dismiss_visibility_hint() "파일 표시 안내 닫기", "Dismiss file visibility hint";
    show_tex_pdfs() "TeX 출력 PDF 자동 표시", "Automatically show TeX output PDFs";
    tex_output_help(file: &str) "TeX 출력 PDF로 자동 표시됨\n근거 파일: {file}", "Automatically included as a TeX output PDF\nIdentified from {file}";
    inclusion_help(pattern: &str) ".nunjari.jsonc로 표시됨\n적용된 패턴: {pattern}", "Included by .nunjari.jsonc\nMatching pattern: {pattern}";
    visibility_file() "이 파일만", "This file";
    visibility_direct(folder: &str) "{folder} 바로 아래의 파일", "Files directly in {folder}";
    visibility_tree(folder: &str) "{folder} 아래의 모든 파일(하위 폴더 포함)", "All files in {folder} and its subfolders";
    visibility_extension(folder: &str, ext: &str) "{folder} 바로 아래의 {ext} 파일", "All {ext} files directly in {folder}";
    visibility_recursive(folder: &str, ext: &str) "{folder} 아래의 {ext} 파일(하위 폴더 포함)", "All {ext} files in {folder} and its subfolders";
    visibility_repo(ext: &str) "저장소의 모든 {ext} 파일", "All {ext} files in the repository";
    visibility_root(ext: &str) "저장소 루트 바로 아래의 {ext} 파일", "All {ext} files in the repository root";
    visibility_pattern(scope: &str, pattern: &str) "다음 파일을 기본 목록에 표시해 주세요.\n{scope}\n\n아래 패턴을 fileScanInclusions에 추가하세요.\n{pattern}", "Show these files in the default list.\n{scope}\n\nAdd the following pattern to fileScanInclusions.\n{pattern}";
    visibility_submenu() "표시 설정 프롬프트 복사", "Copy Visibility Prompt";
    visibility_request_copied() "프롬프트를 복사했습니다. AI 채팅에 붙여 넣고 보내세요.", "Prompt copied. Paste it into your AI chat and send it.";
    show_all_files() "모든 파일 표시", "Show all files";
    apply_filters() "파일 표시 규칙 적용", "Apply file filters";
    search_all_files() "모든 파일에서 찾기", "Search all files";
    no_such_file() "검색어와 일치하는 파일이 없습니다.", "No matching files.";
    folder_not_read() "폴더를 읽을 수 없습니다", "Could not read the folder";
    project_not_read() ".nunjari.jsonc를 읽을 수 없습니다. 기본 파일 목록을 표시합니다.", "Could not read .nunjari.jsonc. Showing the default file list.";
    project_too_large() ".nunjari.jsonc가 16 KiB를 초과해 기본 파일 목록을 표시합니다.", ".nunjari.jsonc exceeds 16 KiB. Showing the default file list.";
    invalid_inclusions() ".nunjari.jsonc의 형식이나 경로 패턴이 잘못되었습니다. 기본 파일 목록을 표시합니다.", "Invalid JSONC or file patterns in .nunjari.jsonc. Showing the default file list.";
    inclusions_failed() ".nunjari.jsonc의 패턴에 맞는 파일 목록을 가져오지 못했습니다. 기본 파일 목록을 표시합니다.", "Could not list files matching the patterns in .nunjari.jsonc. Showing the default file list.";

    // Servers.
    server_name() "서버 이름", "Server name";
    server_list() "서버 목록", "Server list";
    back_to_servers() "← 서버 목록", "← Servers";
    choose_server() "서버를 고르거나 이름을 입력하세요. SSH 키로 접속할 수 있어야 합니다.", "Select a server or enter its name. You need an SSH key to connect.";
    no_servers() "표시할 서버가 없습니다. 서버 이름을 직접 입력하세요.", "No servers listed. Enter a server name.";
    no_ssh_config() "~/.ssh/config 파일을 찾을 수 없습니다. 서버 이름을 직접 입력하세요.", "Could not find ~/.ssh/config. Enter a server name.";
    ssh_config_denied() "~/.ssh/config 파일에 접근할 수 없습니다. 파일 권한을 확인하세요.", "Could not access ~/.ssh/config. Check the file permissions.";
    ssh_config_not_read() "~/.ssh/config 파일을 읽을 수 없습니다. 경로와 파일 상태를 확인하세요.", "Could not read ~/.ssh/config. Check the path and make sure the file is readable.";
    bad_server_name() "서버 이름이 올바르지 않습니다. 입력한 이름을 확인하세요.", "Invalid server name. Check your entry.";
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
    bad_answer() "서버의 응답을 읽을 수 없습니다.", "Could not read the server response.";

    // Documents.
    opening() "파일을 여는 중…", "Opening file…";
    no_file() "파일을 찾을 수 없습니다.", "Could not find the file.";
    file_not_read() "파일을 읽을 수 없습니다", "Could not read the file";
    folder_needs_slash() "폴더를 열려면 경로 끝에 /를 붙이세요.", "To open a folder, add / to the end of the path.";
    old_contents(problem: &str) "{problem} 이전 내용을 표시합니다.", "{problem} Showing the previous version.";
    pdf_not_loaded(problem: &str) "PDF를 불러오지 못했습니다: {problem}", "Could not load the PDF: {problem}";
    not_a_pdf() "PDF로 열 수 없는 파일입니다.", "This file cannot be opened as a PDF.";
    page(number: usize) "페이지 {number}", "Page {number}";
    text_not_loaded(problem: &str) "텍스트를 불러오지 못했습니다: {problem}", "Could not load the text: {problem}";
    not_text() "바이너리 파일이거나 UTF-8 형식이 아니어서 표시할 수 없습니다.", "Cannot display this file. It is binary or contains invalid UTF-8.";
    large_file(megabytes: f64) "이 파일({megabytes:.1} MB)을 열까요?", "Open this file ({megabytes:.1} MB)?";
    open() "열기", "Open";
    document() "문서", "Document";
    show_document() "렌더링한 문서 보기", "Show the rendered document";
    source() "원문", "Source";
    show_source() "원문 보기", "Show the source";
    preview() "미리보기", "Preview";
    show_preview() "그림으로 보기", "Show preview";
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
    no_synctex(name: &str) "{name} 파일을 찾지 못했습니다. TeX에서 -synctex=1 옵션으로 PDF를 다시 만드세요.", "Could not find {name}. Rebuild the PDF with the TeX option -synctex=1.";
    synctex_too_large(name: &str) "{name}: 파일 크기가 한도를 넘었습니다.", "{name}: File exceeds the size limit.";
    synctex_not_unpacked(name: &str) "{name}: 압축을 풀 수 없습니다.", "{name}: Could not decompress the file.";
    no_source_line() "클릭한 위치에 해당하는 소스 줄을 찾지 못했습니다.", "Could not find the source line for this position.";
    no_place_in_pdf() "이 줄에 해당하는 위치를 PDF에서 찾지 못했습니다.", "Could not find the PDF location for this line.";
    no_pdf() "이 소스에 해당하는 PDF를 찾지 못했습니다. 전체 문서의 PDF를 열고 다시 시도하세요.", "Could not find a matching PDF. Open the PDF for the full document and try again.";
    choose_pdf() "이동할 PDF 선택", "Choose a PDF to open";
    too_many_pdfs() "확인할 PDF가 너무 많습니다. 해당 PDF를 열고 다시 시도하세요.", "Too many PDFs to check. Open the PDF you want and try again.";

    // Uncommitted changes.
    changes() "변경 내용", "Changes";
    reading_changes() "변경 내용을 읽는 중입니다.", "Reading the changes.";
    changes_not_started(problem: &str) "변경 내용을 읽는 작업을 시작하지 못했습니다: {problem}", "Could not start loading changes: {problem}";
    no_changes() "선택한 범위에 변경 내용이 없습니다.", "No changes in the selected scope.";
    nothing_to_compare() "선택한 범위에 비교할 내용이 없습니다. 왼쪽에서 파일을 선택하세요.", "Nothing to compare in the selected scope. Select a file on the left.";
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
    git_not_started(problem: &str) "Git을 실행할 수 없습니다: {problem}", "Could not run Git: {problem}";
    git_failed() "Git 명령이 실패했습니다", "The Git command failed";
}

/// Translate diff labels into Korean. Use Rune's English file status labels in both languages.
pub fn diff_label(label: DiffLabel<'_>) -> Option<String> {
    if !is_korean() {
        return None;
    }
    Some(match label {
        DiffLabel::List => changes().into(),
        DiffLabel::NoNewlineAtEndOfFile => "파일 끝에 줄바꿈 없음".into(),
        DiffLabel::UnchangedLines(n) => format!("변경 없는 {n}줄"),
        DiffLabel::ShowHiddenLines(n) | DiffLabel::ShowAllLines(n) => format!("{n}줄 모두 펼치기"),
        DiffLabel::ShowMoreLinesAbove(n) => format!("위로 {n}줄 펼치기"),
        DiffLabel::ShowMoreLinesBelow(n) => format!("아래로 {n}줄 펼치기"),
        DiffLabel::ExpandFile => "파일 펼치기".into(),
        DiffLabel::CollapseFile => "파일 접기".into(),
        DiffLabel::BinaryFile => "바이너리 파일의 내용은 표시하지 않습니다.".into(),
        DiffLabel::MovedWithoutChanges => "내용은 그대로이고 경로만 바뀌었습니다.".into(),
        DiffLabel::ModeChanged => "파일 모드가 변경됐습니다.".into(),
        DiffLabel::EmptyFile => "빈 파일".into(),
        DiffLabel::NoChanges => "변경 내용 없음".into(),
        _ => return None,
    })
}

/// Korean labels for Rune context menus. Rune supplies the English labels.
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
