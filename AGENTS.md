# Nunjari 개발 및 문서 작성 지침

설계와 검증 기록은 [개발 문서 색인](vault/AGENTS.md)에서 찾습니다.

## 개발 절차

에이전트는 사용자가 요청한 범위에서만 커밋, 푸시, PR 생성과 병합을 합니다.
관리자 계정으로 작업할 때도 이 원칙을 지킵니다.

`junetech/nunjari`에서 관리자는 `main`에 직접 푸시할 수 있습니다.
관리자에게도 `main`의 강제 푸시와 삭제, `v*` 태그의 변경과 삭제는
금지됩니다. GitHub는 계정의 권한을 확인합니다. 변경 내용에 따른 아래
구분은 같은 계정을 쓰는 사람과 에이전트가 직접 지킵니다.

- 관리자는 문서 수정, 오탈자 교정, 간단한 버그 수정을 `main`에 직접
  푸시할 수 있습니다.
- 기능 추가, 구조 변경, 의존성 변경, 릴리스 버전 변경은 관리자도 작업
  브랜치에서 풀 리퀘스트(PR)를 만들어 병합합니다.
- 여러 작업을 동시에 진행할 때는 작업별로 브랜치를 나눠 PR을 사용합니다.
- 관리자가 아닌 기여자는 모든 변경을 PR로 제출합니다.

작업을 시작할 때는 `git status -sb`로 현재 브랜치와 변경 사항을 확인합니다.
진행 중인 작업을 마치거나 보관한 뒤 최신 `origin/main`에서 시작합니다.

### 관리자가 직접 푸시할 때

1. `git switch main`과 `git pull --ff-only origin main`을 실행합니다.
   `git status -sb`로 의도하지 않은 로컬 커밋이 없는지 확인합니다.
2. 변경에 맞는 검사를 하고 커밋합니다. `git log --oneline origin/main..HEAD`로
   푸시할 커밋을 확인한 뒤 `git push origin main`을 실행합니다.
3. 원격에 새 커밋이 있어 푸시가 거절되면 `git fetch origin`을 실행하고
   `git log --oneline --left-right HEAD...origin/main`으로 차이를 확인합니다.
   필요하면 로컬 커밋에서 작업 브랜치를 만들어 PR로 진행합니다.

### PR로 병합할 때

1. 아래 예시의 `docs/example`을 작업에 맞는 브랜치 이름으로 바꿉니다.

   ```powershell
   git fetch origin
   git switch --no-track -c docs/example origin/main
   ```

2. 변경에 맞는 검사를 실행하고 관련 변경끼리 묶어 커밋합니다. 작업 브랜치를
   처음 푸시할 때는 `git push -u origin HEAD`를 사용합니다.
3. `main`을 대상으로 PR을 만듭니다. 변경 목적과 검사 결과를 적고, 전체
   변경 사항을 검토한 뒤 GitHub에서 병합합니다. 필수 승인 수는 0명이므로
   병합 권한이 있는 작성자는 직접 검토하고 병합할 수 있습니다.
4. 병합 후 진행 중인 작업을 마치거나 보관한 뒤 로컬 `main`을 갱신합니다.

   ```powershell
   git switch main
   git pull --ff-only origin main
   ```

### 릴리스 준비

버전을 올리거나 릴리스를 준비할 때는
[릴리스 절차](vault/releasing.md)를 먼저 읽습니다.

[버전 변경 PR](vault/releasing.md#2-버전-변경-pr)에 문서와 스크린샷 갱신을
포함합니다. 병합 전에 설명과 그림이 실제 동작과 일치하는지 확인합니다.
[게시 후 검증 결과](vault/releasing.md#7-게시-후-검증)는
[릴리스 검증 기록](vault/release-history.md)에 남깁니다. 이때 문서만 갱신한다면
위의 직접 푸시 기준을 적용합니다.

### 병합 전에 작업 브랜치를 이어서 사용할 때

- 작업 브랜치 이름과 마지막으로 푸시한 커밋 해시를 확인합니다.
- `git fetch origin`으로 원격 브랜치 정보를 갱신합니다.
  위 예시의 브랜치를 처음 받는다면 `git switch --track origin/docs/example`을
  실행합니다. 로컬에 이미 있다면 `git switch docs/example`로 전환한 뒤
  `git pull --ff-only origin docs/example`로 갱신합니다.
- 작업을 시작하기 전에 `git rev-parse HEAD`로 커밋을 대조합니다.
- 이미 푸시한 이력은 다시 쓰지 않습니다. 갱신에 실패하면 강제 푸시나
  초기화 대신 양쪽의 커밋부터 확인합니다.

## 창을 띄우지 않고 화면 캡처하기

UI를 바꾼 뒤에는 가상 창에서 화면을 캡처해 확인할 수 있습니다.
테스트는 임시 저장소와 설정 파일, 세션을 사용합니다.
마우스와 키보드 입력은 가상 창에만 보냅니다.

### 모든 장면 캡처하기

Git이 설치돼 있어야 하며 Rune에서 GPU를 쓸 수 있어야 합니다.
저장소 루트에서 PowerShell로 아래 명령을 실행합니다.

```powershell
cargo test --locked --features capture-ui app::capture::capture_ui -- --exact --ignored --nocapture --test-threads=1
node tools/capture-gallery.mjs
```

- 첫 번째 명령은 `target/captures/dark`와 `target/captures/light`에
  PNG 파일을 39개씩 저장합니다. 캡처 테스트 1개가 통과했는지 확인합니다.
  `capture-ui`는 캡처할 때만 켜고 릴리스 빌드에서는 끕니다.
- 두 번째 명령은 테마마다 파일 목록 비교 그림, 프롬프트 복사 안내 그림과
  파일 표시 규칙 메뉴 그림을 만듭니다.
  이 단계는 선택 사항이며 Node.js와 ImageMagick 7의 `magick`이 필요합니다.
  `target/captures/index.html`에서 두 테마를 나란히 볼 수 있습니다.
  그림을 클릭하면 원본이 열립니다.
- 이름이 같은 파일은 덮어씁니다. 이전 결과와 구분하려면 아래 예시처럼
  새 폴더를 지정합니다. README의 그림은 자동으로 바뀌지 않습니다.

### 원하는 장면만 캡처하기

```powershell
$env:NUNJARI_SHOTS = "target/captures-review"
$env:NUNJARI_SCENES = "git,tex,visibility,include,prompt,visibility-menu"
try {
    cargo test --locked --features capture-ui app::capture::capture_ui -- --exact --ignored --nocapture --test-threads=1
    if ($LASTEXITCODE -eq 0) { node tools/capture-gallery.mjs }
} finally {
    Remove-Item Env:NUNJARI_SCENES, Env:NUNJARI_SHOTS
}
```

위 예시는 README와 [파일 표시 안내](docs/file-visibility.md)에 쓸 장면만
캡처합니다. `NUNJARI_SCENES`에 원하는
장면 이름을 쉼표로 구분해 적습니다. 예를 들어 `git-list`는 변경 목록과
나눠 보기, `markdown`은 원문과 미리보기, `server`는 서버 목록과 폴더
탐색 화면을 캡처합니다.

[`capture-scenes.txt`](src/app/capture-scenes.txt)의 각 줄은 장면 이름으로
시작합니다. 장면마다 새 가상 창을 엽니다. 동작은 세미콜론으로 구분하고
`save 이름`으로 현재 화면을 저장합니다. 나머지 동작은
[`capture.rs`](src/app/capture.rs)의 `act` 함수를 참고합니다.

### 결과 검토

- 가상 창의 크기는 1,220 × 736이고 화면 배율은 150%입니다. D2Coding이
  없거나 UI가 바뀌면 줄바꿈 위치나 클릭 좌표가 달라질 수 있습니다.
  선택 범위와 메뉴 위치, 수식과 PDF가 제대로 보이는지 확인합니다.
  비교 그림에서 필요한 부분이 잘리지 않았는지도 살펴봅니다.
- 제목 표시줄과 창 테두리가 없으므로 `tools/screenshot.mjs`로 테두리를
  다듬을 필요가 없습니다. 팝업 메뉴는 Rune이 창 안에 그립니다. 전체
  보기의 흐린 항목은 실제 창에서도 Rune 메뉴를 사용합니다. 나머지 팝업의
  항목은 Windows 기본 메뉴와 같습니다.
- SSH 화면의 호스트 이름과 경로는 예시입니다. 실제 SSH 연결과 한글 입력기,
  Windows 대화 상자, 창 포커스는 따로 확인합니다.

Git 화면에서 저장소와 브랜치, 선택한 두 줄과 README 아이콘을 확인합니다.
PDF 화면에서는 첫 문단만 선택돼 있어야 합니다. 확인한 그림을 아래 이름으로
`assets/screenshots`에 복사합니다.

| 캡처 폴더의 파일 | 저장소 파일 이름 |
| --- | --- |
| `dark/copy-reference-diff.png` | `copy-reference-diff.png` |
| `light/copy-reference-pdf.png` | `copy-reference-pdf.png` |
| `dark/file-visibility.png` | `file-visibility.png` |
| `light/file-visibility.png` | `file-visibility-light.png` |
| 각 테마의 `file-visibility-prompt.png` | `file-visibility-prompt-dark.png`, `file-visibility-prompt-light.png` |
| 각 테마의 `file-visibility-menu.png` | `file-visibility-menu-dark.png`, `file-visibility-menu-light.png` |

## 메모리 단위

- 코드, 측정 스크립트, 문서에서 메모리 사용량과 한도는 바이트로 계산하고
  비교합니다. 표시할 때는 1,024배씩 커지는 이진 단위를 사용합니다.
  1 KiB는 1,024 B, 1 MiB는 1,024 KiB, 1 GiB는 1,024 MiB입니다.
- 여러 프로세스의 사용량은 바이트로 더한 뒤 단위를 바꿉니다.
  결과를 표시할 때만 반올림합니다.
- 이전 기록은 계산 근거를 확인한 뒤에만 단위를 바꿉니다. 파일 크기와
  전송량은 메모리 사용량과 구분합니다.
- 측정 명령은
  [자원 측정 방법](vault/measurements.md#cpu-gpu-메모리-측정)을
  참고합니다.

## Markdown 작성 규칙

Markdown 파일을 작성하거나 수정할 때는 `.markdownlint-cli2.jsonc`를 따릅니다.

- 본문은 한 줄에 80칸까지 씁니다. 한글 한 글자는 2칸으로 셉니다. 제목, 표, 코드
  블록, 수식 블록은 줄 길이 검사에서 제외합니다.
- 글머리 기호는 `-`, 기울임은 `*`, 굵은 글씨는 `**`를 씁니다.
  제목은 단계에 맞게 `#`으로 표시합니다.
- 표 구분행은 각 칸에 대시를 세 개씩 씁니다. 공백으로 열을 맞추지 않습니다.
- 문법 문자를 글자 그대로 쓸 때는 필요에 따라 앞에 `\`를 붙입니다.
  예를 들어 범위는 `10\~20`, 금액은 `\$9.99`로 씁니다.
- 명령, 식별자, 경로는 인라인 코드로 감쌉니다. 인라인 코드 안에서는 문법 문자를
  그대로 씁니다. 단, 표 안에서 세로줄을 표시하려면 인라인 코드 안에서도 세로줄
  앞에 역슬래시를 붙여 `\|`로 씁니다.
- 인라인 수식에서 별표는 `\ast`로 씁니다. 강조한 구절이 문장부호로 끝나고
  바로 뒤에 조사가 붙으면 조사까지 강조 범위에 넣습니다.

### GitHub 릴리스 본문과 README

- GitHub 릴리스 본문과 `README.md`에는 80칸 제한을 적용하지 않습니다.
  한 문단이나 목록 항목의 본문은 한 줄로 쓰고, 화면 너비에 따라 줄이
  바뀌도록 둡니다. 문단 사이의 빈 줄과 코드 블록의 줄바꿈은 유지합니다.
- GitHub 릴리스 미리보기에서는 문장 중간에 넣은 줄바꿈이 그대로 보일 수
  있습니다. 게시 전에 미리보기에서 문장과 목록 항목이 도중에 끊기지
  않는지 확인합니다.
- `README.md` 맨 위의 `line-length-display-width` 예외를 유지합니다.
  릴리스 초안을 Markdown 파일로 검사할 때도 이 규칙을 끕니다.

## Markdown 검사

저장소 루트에서 실행합니다. Node.js와 `markdownlint-cli2`가 필요합니다.
보조 도구의 의존성은 아래 명령으로 한 번만 설치합니다.

```powershell
npm ci --prefix .markdownlint/tools
```

아래 명령을 실행할 때는 예시 경로 대신 수정한 파일의 경로를 씁니다.

```powershell
node .markdownlint/tools/reflow.mjs vault/nunjari-plan.md
markdownlint-cli2 vault/nunjari-plan.md
```

`reflow.mjs`는 줄 길이 제한을 넘은 문단의 줄바꿈을 조정합니다. 렌더링 결과가
달라지면 파일을 저장하지 않습니다. 남은 오류를 고친 뒤 다시 검사합니다.

줄바꿈을 조정한 뒤에도 화면에 똑같이 보여야 한다면 아래 명령으로 수정 전후를
비교합니다. 기본 비교 대상은 `HEAD`입니다. 새 문서는 비교에서 빠지므로 검사한
파일 수를 확인합니다.

```powershell
node .markdownlint/tools/render-diff.mjs vault/nunjari-plan.md
```

저장소 전체를 검사할 때는 `markdownlint-cli2 "**/*.md"`를 실행합니다.
