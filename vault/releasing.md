# Nunjari 릴리스 절차

**버전을 올리는 PR에서 사용자 문서와 스크린샷을 완성합니다.** 그래야
릴리스 태그로 소스를 열어도 해당 버전의 사용법을 읽을 수 있습니다.
빌드와 전력 측정, 공개 다운로드 검증 결과는 게시 후에 기록합니다.

아래 명령은 저장소 루트에서 PowerShell로 실행합니다.
[개발 절차](../AGENTS.md#개발-절차)에 따라 관리자도 버전 변경은 PR로
진행합니다. 에이전트는 사용자가 요청한 범위에서만 커밋, 푸시, PR 생성과
병합, 릴리스 작업을 합니다.

## 1. 릴리스 범위 확정

직전 정식 릴리스의 태그와 최신 `origin/main`을 비교합니다. 아래 예시의
`v0.2.0`은 직전 릴리스의 태그로 바꿉니다.

```powershell
git status -sb
git fetch origin --tags
git log --first-parent --oneline v0.2.0..origin/main
git diff --stat v0.2.0..origin/main
```

- 병합한 PR과 열린 이슈를 대조합니다. 이번에 배포할 변경, 알려진 제약,
  다음 버전으로 미룬 작업을 구분합니다.
- 이전 버전의 설정 파일과 명령으로도 같은 작업을 할 수 있는지 확인합니다.
  사용자가 바꿔야 할 항목은 전환 방법과 함께 정리합니다.
- 첫 공개 전에는 저장소와 Git 이력에 공개하면 안 되는 정보가 있는지
  점검합니다.

## 2. 버전 변경 PR

최신 `origin/main`에서 작업 브랜치를 만듭니다. 직전 태그 이후의 변경을
기준으로 아래 항목을 검토하고, 필요한 수정은 모두 같은 PR에 넣습니다.

- [ ] `Cargo.toml`의 `package.version`과 `Cargo.lock`의 `nunjari` 버전을
  맞춥니다. 버전만 올릴 때는 의존성의 버전이나 체크섬이 바뀌지 않았는지
  확인합니다.
- [ ] [README](../README.md)의 설치 방법, 기능 설명, 메뉴 이름, 단축키와
  예시를 실제 앱과 대조합니다.
- [ ] [사용 설명서](../docs/) 전체와 [샘플 안내](../samples/README.md)를
  검토합니다. 파일 이름, 설정 예시와 이전 버전에서 옮기는 방법을 확인합니다.
- [ ] [릴리스 노트](../docs/release-notes.md)에 새 버전의 제목을 넣고
  `Unreleased`에서 이번에 배포할 항목을 옮깁니다. 빠진 변경을 보충하고
  다음 버전의 항목만 `Unreleased`에 남깁니다.
- [ ] [캡처 방법](../AGENTS.md#창을-띄우지-않고-화면-캡처하기)에 따라 이번
  버전으로 README와 사용 설명서의 스크린샷을 모두 다시 찍습니다. 두 테마의
  문구, 선택 범위와 메뉴가 설명과 맞는지 확인하고 바뀐 그림을 교체합니다.
  픽셀이 같으면 기존 파일을 유지합니다.
- [ ] 루트와 하위 폴더의 `AGENTS.md`, [계획서](nunjari-plan.md),
  [교훈](nunjari-lessons.md), [Rune 포크 기록](rune-fork.md)을 검토합니다.
  과거 측정값은 당시 버전과 조건을 유지합니다.
- [ ] 한글과 영어 문구를 다듬고 문서의 링크, 제목 앵커와 이미지 경로를
  확인합니다. 이번 배포본의 측정값이나 해시를 미리 적지 않습니다.
- [ ] 의존성이나 Rust 버전을 바꿨다면 [고지문 생성 방법](../tools/AGENTS.md)에
  따라 고지문을 갱신하고 차이를 검토합니다.

## 3. 검증과 병합

PR의 마지막 커밋에서 문서와 스크린샷을 실제 동작과 대조합니다.
아래 명령으로 변경 사항과 Markdown 서식을 검사합니다.

```powershell
git diff --check origin/main...HEAD
markdownlint-cli2 "**/*.md"
```

검사 대상 커밋과 Rune 고정 버전을 확인한 뒤 변경 범위에 따라 검사합니다.
**전체 검사** 명령은 다음과 같습니다.

```powershell
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
python tools/notices.py --check
```

**앞선 PR의 전체 검사 이후 버전과 문서만 바뀐 경우**에는 소스와 의존성이
같은지 확인하고 버전 표시, 정보 창과 고지문만 다시 검사합니다.

```powershell
cargo test --locked -- about::tests:: app::tests::the_app_tells_what_it_is
```

PR에 검사한 커밋과 결과를 적습니다. 실제 SSH 등 별도 환경이 필요한 검사를
생략했다면 이유도 적습니다. 마지막으로 검토한 커밋과 검사한 커밋이 같은지
확인하고 병합합니다.

## 4. 정식 빌드

병합 후 로컬 `main`을 갱신합니다. 작업 트리가 깨끗하고 `HEAD`와
`origin/main`이 같은지 확인한 뒤 전체 커밋 해시를 기록합니다.

```powershell
git switch main
git pull --ff-only origin main
git status -sb
git rev-parse HEAD origin/main
```

저장소의 `release` 설정으로 빌드합니다. `target-cpu=native`, `fast-release`
또는 `capture-ui`를 사용한 실행 파일은 배포하지 않습니다.

```powershell
cargo build --release --locked
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$exe = Join-Path $target "release/nunj.exe"
python tools/check_release_paths.py $exe
& $exe --version | Out-String
(Get-Item -LiteralPath $exe).VersionInfo
git rev-parse --short=8 HEAD
```

1. [로컬 경로 검사](../tools/AGENTS.md#check_release_pathspy--check-the-executable-for-local-paths)가
   통과했는지 확인합니다.
2. [Windows 파일 속성](nunjari-plan.md#16-1-버전과-실행-파일-확인),
   **보기 → Nunjari 정보**, `--version`의 버전을 대조합니다. 정보 창과
   명령 출력에 배포할 커밋이 표시되고 `-dirty`가 없어야 합니다.
3. 코드 서명을 한다면 서명까지 마친 뒤 SHA-256을 계산합니다. 아래 명령은
   실행 파일 옆에 `nunj.exe.sha256`을 만듭니다.

```powershell
$hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  nunj.exe" | Set-Content -LiteralPath "$exe.sha256" -Encoding ascii
```

빌드 도구가 없는 Windows x64 PC에서 실행 파일 하나로 로컬 문서를 열어
봅니다. 실행 파일을 다른 폴더로 옮긴 뒤 설정과 탭이 복원되는지 확인합니다.

## 5. 저전력 검증

4절에서 만든 `nunj.exe`를 저전력 검증용 PC에서 사용합니다. 빌드와
다른 검사를 마친 뒤 [계획서 3절](nunjari-plan.md#소비-전력-측정)에 따라
CPU 패키지 전력을 측정합니다. 창 표시와 최소화 구간에는
`samples/paper.pdf`만 엽니다.

- 측정 전후에 실행 파일의 SHA-256을 4절의 값과 대조합니다.
- 미실행, 창 표시, 최소화 상태의 측정값과 측정 조건, 원자료 위치를 남깁니다.
  반올림 전 값으로 판정합니다.
- 창 표시와 최소화가 모두 기준을 충족한 뒤 다음 단계로 넘어갑니다.
  실행 파일이 바뀌면 새 파일의 해시를 확인하고 다시 검증합니다.

## 6. GitHub 릴리스 초안

검증한 커밋의 전체 해시를 대상으로 지정합니다. 버전이 `0.2.0`이면 태그는
`v0.2.0`, 제목은 `Nunjari 0.2.0`입니다. 먼저 초안으로 저장합니다.

### 릴리스 노트 작성법

- 영어로 씁니다. 첫 문단에서 이번 버전으로 무엇을 할 수 있는지 설명합니다.
  본문 앞부분에 Windows x64용 `nunj.exe`를 **Assets**에서 받도록 안내합니다.
- **첫 공개** 때는 눈자리의 용도와 실행 방법을 먼저 소개합니다. 이어서
  독자가 따라 할 수 있는 예를 하나 듭니다. 예를 들어 Git diff에서 두 줄을
  선택하고 `Ctrl+Shift+C`를 누르면 어떤 참조가 복사되는지 보여 줍니다.
  전체 사용법은 `README.md`로 연결합니다.
- **업데이트** 때는 직전 정식 버전과 비교합니다. 사용자가 설정이나 명령을
  바꿔야 한다면 `Breaking changes`에 변경 전후와 전환 방법을 먼저 씁니다.
  나머지는 `Added`, `Changed`, `Fixed` 중 해당하는 항목만 씁니다.
- 새 기능은 메뉴 경로나 단축키와 함께 설명합니다. 오류 수정은 어떤 상황에서
  무슨 문제가 생겼고 이제 어떻게 동작하는지 씁니다. 관련 이슈나 PR이 있으면
  해당 항목에 연결합니다.
- `Requirements and known limitations`에는 테스트한 환경, 기능별 필수 도구와
  알려진 제약을 적습니다. 미지원과 미확인을 구분합니다.
- `Verify the download`에는 아래 PowerShell 명령과 4절의 SHA-256을 적습니다.
  값이 다르면 파일을 실행하지 않도록 안내합니다.

```powershell
(Get-FileHash .\nunj.exe -Algorithm SHA256).Hash.ToLowerInvariant()
```

### 참고할 릴리스 노트

| 프로젝트 | 참고할 점 |
| --- | --- |
| [Microsoft Edit 1.0.0](https://github.com/microsoft/edit/releases/tag/v1.0.0) | 첫 공개를 짧게 알리고 문제를 제보할 곳을 안내합니다. |
| [ImageGlass 9.2.0.1208](https://github.com/d2phap/ImageGlass/releases/tag/9.2.0.1208) | 이미지 크기 조절 도구의 메뉴 경로, 단축키, 적용 조건을 함께 적습니다. |
| [Typst 0.1.0](https://github.com/typst/typst/releases/tag/v0.1.0) | 명령 사용법이 바뀐 점을 먼저 알리고 새 명령의 예를 듭니다. |
| [ripgrep 14.1.1](https://github.com/BurntSushi/ripgrep/releases/tag/14.1.1) | 검색 결과가 누락된 사례를 검색식과 입력 문자열로 보여 줍니다. |
| [PowerToys 0.90.1](https://github.com/microsoft/PowerToys/releases/tag/v0.90.1) | 배포 파일이 여러 개일 때 설치 대상, 파일 이름, SHA-256을 표로 정리합니다. |

### 게시 전 확인

- [ ] [줄바꿈 규칙](../AGENTS.md#github-릴리스-본문과-readme)에 따라
  작성하고 GitHub 미리보기에서 문단, 목록과 코드 블록을 확인합니다.
- [ ] 측정한 `nunj.exe`와 `nunj.exe.sha256`, 같은 커밋의 `LICENSE`와
  `THIRD-PARTY-NOTICES.txt`를 첨부합니다. 네 파일의 SHA-256을 원본과
  대조합니다.
- [ ] 본문과 체크섬 파일의 해시가 첨부한 실행 파일의 해시와 같은지
  확인합니다. 태그 이름, 대상 커밋과 초안 상태도 확인합니다.

이 저장소는 게시 후 태그와 첨부 파일을 교체할 수 없습니다. 초안 작성까지만
요청받았다면 초안 링크를 전달하고 게시하지 않습니다.

## 7. 게시 후 검증

1. 공개한 태그가 4절에서 기록한 커밋을 가리키는지 확인합니다.
2. 로그인하지 않고 릴리스 페이지에서 첨부 파일 네 개를 내려받습니다.
   각각의 SHA-256을 게시 전 값과 대조합니다. 실행 파일은 공개한 본문과
   체크섬 파일의 값까지 비교합니다. 배포 파일을 수정할 때는 새 버전과
   새 태그를 사용합니다.
3. [릴리스 노트](../docs/release-notes.md)에 공개한 릴리스의 링크를
   추가합니다. [계획서 7절](nunjari-plan.md#7-확인한-내용과-남은-테스트)에
   최종 커밋, 실행 파일의 SHA-256, 전력 측정과 공개 다운로드 검증 결과를
   기록합니다. README에서 측정값을 인용하면 해당 버전의 기록으로 연결합니다.

게시 후 문서만 갱신할 때는 [개발 절차](../AGENTS.md#개발-절차)에 따라
관리자가 `main`에 직접 푸시할 수 있습니다. 여러 작업을 동시에 진행하거나
관리자가 아닌 기여자가 작업할 때는
[PR로 병합합니다](../AGENTS.md#pr로-병합할-때).
