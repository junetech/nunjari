# Nunjari 개발 계획

**Nunjari**(눈자리)는 Windows용 문서 뷰어입니다. 로컬 PC와 SSH 서버의 텍스트,
PDF, Markdown 문서와 이미지를 열고 Git 변경 내용을 확인할 수 있습니다.

사용법은 [README](../README.md)와
[단축키 안내](../docs/keyboard-shortcuts.md)에, 버전별 변경 사항은
[릴리스 노트](../docs/release-notes.md)에 있습니다.

## 목표와 범위

1. **시스템 부하와 전력 소모를 줄여** 노트북에서 Nunjari를 계속 켜 둘 수 있게
   합니다. 구체적인 기준은 [저전력 목표](measurements.md#저전력-목표)에
   있습니다.
2. **첫 번째 목표를 지키는 범위에서 편의 기능을 추가합니다.** Git diff 뷰어,
   구문 강조, Markdown 렌더러, PDF 뷰어가 여기에 해당합니다.

Nunjari에서는 문서와 Git 변경 내용을 읽기만 합니다. 문서 편집과 저장은 기존
편집기에 맡깁니다.

서버 문서를 열면 Nunjari가 파일을 가져옵니다. 문서가 바뀌면 읽던 위치를
유지하면서 화면을 자동으로 새로 고칩니다.

앱과 명령의 이름은 다음과 같습니다.

| 용도 | 이름 |
| --- | --- |
| 앱 | Nunjari(눈자리) |
| 저장소와 Rust 패키지 | `nunjari` |
| 실행 파일 | `nunj.exe` |
| 명령 | `nunj` |

## 구조

Nunjari의 구조는 다음과 같습니다. 로컬 파일은 Nunjari가 직접 읽습니다.

```text
Windows PC                                         Linux 서버
┌──────────────────────────────┐                   ┌─────────────────┐
│ Nunjari                      │                   │ .pdf .tex .md   │
│  PDF       hayro → Pixels    │     ssh: 읽기     │ cat, find, git, │
│  텍스트    Rune CodeView     │ ◄──────────────── │ python3(inotify)│
│  Markdown  Rune Markdown     │ Windows ssh: 감시 │                 │
│  diff      Rune DiffView     │ ◄──────────────── │                 │
│  이미지    Rune, rune-svg    │                   │                 │
└──────────────────────────────┘                   └─────────────────┘
```

| 설계 방식 | 선택한 이유 |
| --- | --- |
| 로컬 파일 감시에는 Windows의 `ReadDirectoryChangesW` 사용 | 파일이 바뀔 때만 알림을 받으므로 주기적으로 확인할 필요가 없습니다. |
| 서버 파일 감시에는 Windows OpenSSH의 `ssh.exe` 사용 | 기존 SSH 키와 `~/.ssh/config`를 그대로 사용할 수 있고, 유휴 상태에서 CPU 시간이 늘지 않았습니다. |
| 서버 파일은 읽을 때마다 새로 접속 | 연결을 공유하면 파일을 더 빨리 읽지만 연결을 따로 관리해야 합니다. [SSH 접속 실험](design/remote.md#5-1-ssh-접속-시간과-읽기-방식-선택)에서 측정한 시간 차이가 약 0.2초라서 매번 새로 접속합니다. |
| 서버에서 파일 변경 알림 전송 | inotify를 사용할 때는 서버가 변경 알림을 보내므로 PC와 서버에서 파일 상태를 주기적으로 확인할 필요가 없습니다. |
| 파일 전체 전송 | 25페이지 논문 PDF의 크기가 약 0.4 MB여서 일부만 따로 보낼 필요가 없습니다. |
| PDF 렌더러로 hayro 사용 | Rust로만 작성되어 별도 DLL이 필요 없습니다. 기능이 부족하면 `pdfium-render`로 교체합니다. |
| Rune 버전을 특정 커밋으로 고정 | Rune은 아직 정식 출시 전이며 Rune 문서에서도 특정 커밋을 지정하도록 안내합니다. |
| Rune 포크 사용 | Windows에서 수식 이미지의 반복 요청을 막고 최소화한 창에 닫기 요청을 전달합니다. diff에서 포인터를 반대쪽으로 옮겨도 선택을 유지합니다. 한글 줄 나눔 기준을 Markdown, 텍스트, diff에 적용합니다. Markdown에서는 HTML 주석을 숨기고 GFM의 취소선과 번호 목록 규칙을 적용합니다. 목록과 각주 안의 블록 수식, 표에 있는 HTML 태그, 메일 자동 링크도 처리합니다. [Rune 포크 관리](rune-fork.md)에 변경별 검증 방법과 제거 조건을 정리했습니다. |

## 개발 환경

개발에 필요한 Git, Rust, Visual Studio C++ 빌드 도구를 설치합니다. 로컬
저장소에서 변경 내용을 보려면 앱을 실행하는 PC에도 Git이 필요합니다.

```powershell
winget install Git.Git
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

새 PowerShell 창을 열고 Nunjari에서 사용하는 Rust 버전을 설치합니다.

```powershell
rustup toolchain install 1.101.0
```

Nunjari 저장소에서 `rustc --version`을 실행해 `rust-toolchain.toml`에 지정한
1.101.0이 선택됐는지 확인합니다. 다른 버전이 나오면 `PATH`에서 어느 폴더의
`rustc`와 `cargo`를 먼저 찾는지 확인합니다. 기본 버전을 바꿀 필요는 없습니다.

Rune 포크에서 직접 테스트하거나
[Rune 실험](design/documents.md#0-2-rune의-텍스트와-markdown)을 재현할 때는
Rune에서 지정한 Rust 1.99.1도 설치합니다. Nunjari를 빌드할 때는 Rune도
1.101.0으로 컴파일합니다.

설계 문서의 명령은 작업 폴더를 `C:\dev\`로 가정합니다. 다른 폴더를 쓰면
경로를 바꿉니다. `server`는 `~/.ssh/config`에 등록한 서버 이름으로 바꿉니다.
0단계에서는 테스트 문서를 받을 때만 서버에 접속합니다. 서버 테스트 전에는
[SSH 설정](design/remote.md#ssh-명령-준비)을 확인합니다.

## 개발 단계

2026-12-24에 작성한 시제품 계획에 이후 구현한 내용을 반영했습니다.
로컬 뷰어를 먼저 만들고, 같은 뷰어로 SSH 서버의 파일을 읽도록 확장했습니다.

### 첫 버전의 개발 범위

| 첫 버전에 넣을 기능 | 추후 결정할 기능 | 제외할 기능 |
| --- | --- | --- |
| 로컬 파일과 SSH 서버 파일 열기 | HTML을 기본 브라우저로 열기 | 편집과 저장 |
| PDF 뷰어 | 앱 안에서 HTML 보기 | `latexmk` 실행 |
| 텍스트 뷰어와 구문 강조 | macOS, Linux 지원 | 스테이징, 커밋, 되돌리기, 터미널, LSP |
| Markdown 렌더러 | 커밋이나 브랜치 비교 | 플러그인 |
| 파일 목록, 자동 새로 고침 | | PDF 간 비교 |
| Git diff 뷰어(커밋하지 않은 변경 내용) | | |
| 탭 복원, 앱 안에서 로컬 파일과 서버 폴더 열기 | | |
| 언어, 테마, 글꼴, 글꼴 크기, PDF 배율 선택 | | |
| PDF 텍스트 선택과 검색, 이름으로 파일 찾기 | | |
| SyncTeX로 PDF와 소스 사이 이동 | | |
| 창을 두 칸으로 나눠 보기 | | |
| 여러 창 | | |
| 이미지 보기 | | 이미지 편집, 형식 변환, 애니메이션 재생 |
| 참조 복사 | | |

### 단계별 설계와 검증

단계 번호는 시제품을 계획할 때 정한 개발 순서입니다. 각 단계의 통과 기준을
모두 충족한 뒤 다음 단계로 넘어가기로 했습니다. 실제 검증 결과는
[개발 단계별 기록](measurements.md#개발-단계별-기록)에 있습니다.

| 단계 | 내용 | 대상 파일 |
| --- | --- | --- |
| 0단계 | [PDF 렌더러와 Rune 테스트](design/documents.md#0단계-개발-전에-확인할-사항) | 로컬 |
| 1단계 | [PDF 뷰어와 공통 코드](design/documents.md#1단계-로컬-pdf-뷰어와-공통-코드) | 로컬 |
| 2단계 | [텍스트 뷰어](design/documents.md#2단계-로컬-텍스트-뷰어)와 [파일 목록](design/files.md#2단계-로컬-파일-목록) | 로컬 |
| 3단계 | [Markdown 렌더러](design/documents.md#3단계-로컬-markdown-렌더러) | 로컬 |
| 4단계 | [Git diff 보기](design/git.md#4단계-로컬-git-diff-보기) | 로컬 |
| 5단계 | [SSH 테스트와 서버 파일 뷰어](design/remote.md#5단계-ssh-서버-파일-뷰어) | SSH 서버 |
| 6단계 | [탭 복원과 파일 추가](design/workspace.md#6단계-탭-복원과-파일-추가) | 로컬, SSH 서버 |
| 7단계 | [테마, 글꼴, 크기](design/workspace.md#7단계-테마-글꼴-크기) | 로컬, SSH 서버 |
| 8단계 | [PDF 텍스트](design/documents.md#8단계-pdf-텍스트-선택과-검색)와 [파일 찾기](design/files.md#8-3-이름이나-경로로-파일-찾기) | 로컬, SSH 서버 |
| 9단계 | [SyncTeX로 PDF와 소스 사이 이동](design/synctex.md#9단계-pdf와-소스-사이의-이동) | 로컬, SSH 서버 |
| 10단계 | [화면 분할과 칸별 탭 관리](design/workspace.md#10단계-화면-분할과-칸별-탭-관리) | 로컬, SSH 서버 |
| 11단계 | [글꼴, 줄바꿈, 설정 파일](design/workspace.md#11단계-글꼴-줄바꿈-설정-파일) | 로컬, SSH 서버 |
| 12단계 | [검색줄](design/workspace.md#12단계-검색줄) | 로컬, SSH 서버 |
| 13단계 | [언어 선택과 앱 정보](design/workspace.md#13단계-언어-선택과-앱-정보) | 로컬, SSH 서버 |
| 14단계 | [diff 자동 새로 고침](design/git.md#14단계-diff-자동-새로-고침) | 로컬, SSH 서버 |
| 15단계 | [참조 복사](design/copy-reference.md#15단계-참조-복사) | 로컬, SSH 서버 |
| 16단계 | [GitHub Releases 배포](releasing.md#4-정식-빌드)와 [WinGet 등록 계획](#winget-등록-계획) | `nunj.exe` |
| 17단계 | [여러 창](design/workspace.md#17단계-여러-창) | 로컬, SSH 서버 |
| 18단계 | [이미지](design/documents.md#18단계-이미지) | 로컬, SSH 서버 |

- [저전력 목표와 측정 방법](measurements.md)에는 CPU, GPU, 메모리 기준과 실험
  결과를 정리했습니다.
- [개발하면서 배운 점](nunjari-lessons.md)에는 설계 결정을 뒷받침한 사례를
  모았습니다.
- [릴리스 절차](releasing.md)는 버전 변경부터 게시 후 검증까지 다룹니다.
  각 배포본의 SHA-256과 유휴 전력은 [릴리스 검증 기록](release-history.md)에
  남깁니다.

## 시제품 완료 기준과 추가 기능

일주일 동안 VS Code나 Zed에서 문서를 편집하면서 옆에 Nunjari를 띄워 둡니다.
이 기간에 다음 네 조건을 모두 충족하면 시제품이 완성된 것으로 봅니다.

- 로컬과 서버의 PDF, 텍스트, Markdown 문서와 커밋하지 않은 변경 내용을 확인할 때
  다른 뷰어를 열 필요가 없습니다.
- 화면을 새로 고치거나 서버에 다시 접속하려고 앱을 재시작할 필요가 없습니다.
- 완성된 앱으로 [소비 전력](measurements.md#소비-전력-측정)을 다시 측정해도
  목표를 충족합니다.
- 노트북을 배터리로 사용할 때도 전력을 아끼려고 Nunjari를 끄고 싶다는 생각이
  들지 않습니다.

일주일 동안 불편했던 점을 기록하고, 그 내용을 바탕으로 아래 기능을 추가할지
결정합니다.

| 후보 | 추가할 조건 | 방법 |
| --- | --- | --- |
| 커밋이나 브랜치 비교 | 커밋한 뒤에도 변경 내용을 자주 확인할 때 | 비교 대상을 고르는 화면을 만들고 `git diff <기준> <대상>`을 실행합니다. |
| HTML | 서버의 HTML 보고서를 자주 볼 때 | 먼저 기본 브라우저에서 엽니다. 이 방식이 부족하면 WebView2를 사용합니다. |

## WinGet 등록 계획

GitHub Releases에서 배포하는 실행 파일을 WinGet에도 등록할 계획입니다.
[WinGet 커뮤니티 저장소의 제출 절차](https://github.com/microsoft/winget-pkgs/blob/master/doc/FirstContribution.md)에
따라 진행합니다. 아래는 0.2.0을 기준으로 한 등록 예시입니다. 제출 전에 패키지
ID와 명령 이름이 다른 패키지와 겹치지 않는지 다시 확인합니다.

| 항목 | 값 |
| --- | --- |
| 패키지 ID | `JuneTech.Nunjari` |
| 게시자와 제품 이름 | `JuneTech`, `Nunjari` |
| 설치 형식과 아키텍처 | `portable`, `x64` |
| 실행 명령(`Commands`) | `nunj` |
| 다운로드 주소(`InstallerUrl`) | `https://github.com/junetech/nunjari/releases/download/v0.2.0/nunj.exe` |
| 해시(`InstallerSha256`) | [정식 빌드](releasing.md#4-정식-빌드)에서 계산한 최종 실행 파일의 SHA-256 |

1. `wingetcreate new`로 버전, 설치 정보, 기본 언어 설명을 담은 매니페스트를
   만듭니다. 기본 언어는 영어(`en-US`)로 하고 한국어(`ko-KR`) 설명을 추가합니다.
   다운로드 주소는 각 버전의 파일을 가리키도록 고정합니다.
2. `winget validate --manifest <폴더>`로 검사합니다. Windows Sandbox 등에서
   설치와 제거를 확인하고, 두 번째 버전부터는 이전 버전에서 업데이트해 봅니다.
3. 버전마다 매니페스트만 담은 PR을 `microsoft/winget-pkgs`에 제출합니다.
   승인 후 실제 설치가 가능해지면 README에 WinGet 설치 방법을 추가합니다.

### 통과 기준

- [ ] `winget install --id JuneTech.Nunjari -e`로 설치한 뒤 새 PowerShell
  창에서 `nunj --version`과 `nunj README.md`가 동작합니다.
- [ ] 다음 버전이 나오면 `winget upgrade --id JuneTech.Nunjari -e`로 업데이트한
  뒤 버전이 바뀌고 사용자 설정과 지난 세션이 유지되는지 확인합니다.
- [ ] `winget uninstall --id JuneTech.Nunjari -e`로 설치한 앱을 제거할 수
  있습니다.

## TODO

- [ ] 0.2.0의 공개 실행 파일을 Rust와 Visual Studio 빌드 도구가 없는 PC에서
  실행하고 폴더를 옮긴 뒤 설정과 탭이 복원되는지 확인합니다.
- [ ] [WinGet으로 설치](#winget-등록-계획)한 뒤 작업 표시줄 아이콘을 마우스
  가운데 단추로 누르면 빈 창이 열리는지 확인합니다.
- [ ] 분할 TeX 원고의 PDF 자동 탐색 2차 구현에서 빌드 출력 폴더와 파일 이름이
  소스와 다른 경우를 지원합니다. 1차에서 찾지 못한 후보를 더 찾는 데 아래
  단서를 사용하고, 최종 판단은 SyncTeX의 소스 경로와 줄 번호로 합니다.
  - `% !TEX root` 주석, `.fls`의 입력 목록, `.latexmkrc`와 `latexmkrc`의
    `$out_dir`, `$aux_dir` 값을 확인합니다. 설정 파일을 실행하지 않고 단순한
    문자열 대입만 읽습니다.
  - `.vscode/settings.json`의 LaTeX Workshop 출력 폴더 설정과 빌드 명령의
    `-output-directory`, `-outdir`, `-jobname` 옵션을 확인합니다.
  - 로컬과 SSH에서 본문과 부록의 출력 폴더가 서로 다를 때, PDF와 SyncTeX
    파일이 별도 폴더에 있을 때, 같은 소스를 여러 문서가 공유할 때를 검증합니다.
- [ ] TeX 빌드 설정에서 찾은 출력 PDF를 파일 목록에 표시할 때 사용자가 지정한
  `fileScanInclusions`와 함께 적용하는 방법을 정합니다. 빌드 명령이나 설정
  파일의 코드는 실행하지 않습니다.
- [x] 0.2.0부터 초록색 깔때기에 마우스를 올리면 파일을 추가한 포함 패턴이
  보입니다.
  [사용 예](../docs/file-visibility.md#copy-a-request-from-the-file-tree)를
  참고합니다.
- [ ] 파일을 숨긴 Git의 제외 규칙과 해당 파일의 포함 패턴을 함께 표시합니다.
- [x] [단축키 안내](../docs/keyboard-shortcuts.md)에 창, 파일 목록, 문서와
  diff의 단축키를 정리하고 README에서 연결했습니다.
- [ ] Markdown의 [수식 갱신](https://github.com/junetech/nunjari/issues/23),
  [각주와 이미지](https://github.com/junetech/nunjari/issues/24),
  [나머지 문법 차이](https://github.com/junetech/nunjari/issues/25)와
  [인라인 수식](https://github.com/junetech/nunjari/issues/26)을 검토한 뒤
  [호환성과 성능](https://github.com/junetech/nunjari/issues/27)을 검증합니다.
- [ ] 서버에서 다른 프로그램이 파일을 열어 둔 채 계속 써도 화면을 자동으로
  갱신합니다. 알림이 자주 올 수 있으므로 파일을 다시 읽는 간격을 제한합니다.
- [ ] 파일의 마지막 변경에서 `F7`과 `j`를 누르면 diff가 어디로 이동하는지
  확인합니다. IntelliJ IDEA에서는 마지막 변경에서 `F7`을 한 번 더 누르면 다음
  파일로 이동합니다. Nunjari에도 같은 동작이 필요한지 정합니다.
- [ ] [Rune 포크](rune-fork.md)의 변경을 원본과 계속 대조합니다.
  - [이슈 #12023](https://github.com/anomalyco/rune/issues/12023)의 수식 250개를
    원본으로 다시 측정합니다. 유휴 상태에서 재요청이 멈추는지 확인합니다.
  - 원본에서도 실패한 가상 목록 그리기, Win32 합성 메시지, GPU 준비 단계의
    오류 처리 테스트를 다음 갱신 때 다시 실행합니다.
- [ ] [참조 복사](design/copy-reference.md)에서 남은 PDF의 소스 위치 표시,
  사각형 선택, 줄 번호로 선택한 diff의 메뉴를 구현합니다. 소스 위치를 적을 때도
  PDF의 위치를 함께 적습니다.
- [ ] 큰 중괄호와 대괄호를 이루는 조각의 영역을 바로잡습니다. TeX 글꼴의 이
  조각은 기준점보다 아래에 그려지는데, 지금은 일반 글자처럼 기준선을 기준으로
  영역을 계산합니다. 고치면 `Ctrl+C`로 복사하는 수식의 글자 순서가 바뀔 수
  있으므로 함께 확인합니다.
- [ ] PDF의 소스 위치를 독립된 문서로 다시 검증합니다. 이 작업 때문에 참조 복사
  구현을 미루지 않습니다.
  - [SyncTeX 실험](design/synctex.md#9-3-정확도)의 문서 여덟 개와
    [소스 위치 실험](design/copy-reference.md#15-6-pdf의-소스-위치)에 쓴 arXiv
    논문 37편은 사용하지 않습니다.
  - 소스 위치 실험의 열 가지 선택 단위마다 출력률과 오류율을 계산하고, 오류율이
    0.01% 이하인지 확인합니다. 정답 위치와 다른 결과는 소스와 대조해 정답
    데이터의 오류와 실제 오류를 구분합니다.
  - 정답 위치가 없는 선택에서 출력한 결과도 일부를 골라 소스와 대조합니다.
  - 정답 위치가 있는 출력이 10,000건보다 적은 단위는 실제 오류가 한 건만 있어도
    기준을 넘습니다. 오류가 없을 때 95% 신뢰 상한이 0.01% 이하가 되려면 서로
    독립인 출력이 약 30,000건 필요합니다.
- [ ] Markdown에 삽입한 SVG에서도 글자를 표시합니다. 현재는 Rune의
  `ImageCache`로 이미지를 읽을 때 SVG의 텍스트가 빠집니다.

## 참고

- Rune: <https://github.com/anomalyco/rune> (MIT)
- Rune 문서: <https://github.com/anomalyco/rune/blob/dev/crates/rune/README.md>
- Rune 부품:
  <https://github.com/anomalyco/rune/blob/dev/crates/rune-kit/README.md>
- hayro: <https://github.com/LaurenzV/hayro> (Apache-2.0 또는 MIT)
- pdfium-render: <https://crates.io/crates/pdfium-render> (MIT 또는 Apache-2.0)
- GPUI Kit: <https://github.com/longbridge/gpui-kit> (Apache-2.0)
- 자동 테스트에 세 문장을 그대로 인용한 논문: 정동경, 「한국어 대역사전 외래어
  연구」, 『한국학』 48-3 (2025), 166\~204쪽,
  <https://doi.org/10.25024/ksq.48.3.202509.166>
  ([CC BY-ND 4.0](https://creativecommons.org/licenses/by-nd/4.0/),
  [라이선스 정보](https://copyright.oak.go.kr/search/copyInfo.do?jourCopySeq=443))
