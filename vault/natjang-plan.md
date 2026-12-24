# Natjang 시제품 계획서

작성일: 2026-12-24

**Natjang**(낱장)은 Windows PC에서 로컬 파일과 SSH 서버의 문서를 읽고 Git 변경
내용을 확인할 수 있는 뷰어입니다. 텍스트, PDF, Markdown 문서를 지원합니다.

## 1. 목표와 범위

1. 노트북에서 Natjang을 계속 켜 두어도 **시스템 부담이 작고 전력 소모가
   적도록 하는 것**이 첫 번째 목표입니다.
   구체적인 기준은 3절에 정리했습니다.
2. **첫 번째 목표를 지키는 범위에서 편의 기능을 제공합니다.** Git diff 뷰어,
   구문 강조, Markdown 렌더러, PDF 뷰어가 여기에 해당합니다.

Natjang에서 파일을 읽기만 하도록 한 것은 전략적 선택입니다. 문서 열람과 변경
내용 확인은 Natjang에서, 편집과 저장은 기존 편집기에서 합니다.

서버의 문서도 파일을 따로 내려받지 않고 열 수 있습니다. 문서 내용이 바뀌면 보던
위치를 유지한 채 화면을 자동으로 새로 고칩니다.

**로컬 파일 뷰어를 먼저 완성한 뒤 SSH 서버 파일 뷰어를 만듭니다.**
1\~4단계에서는 로컬 파일만 다루고, 5단계에서 같은 뷰어로 서버 파일을 엽니다.

앱 이름과 명령어는 용도에 따라 다음과 같이 씁니다.

| 용도 | 이름 |
| --- | --- |
| 앱 | Natjang |
| 저장소, crate, 기본 명령 | `natjang` |
| 짧은 명령 | `njv` |

`njv`는 `natjang`의 별칭입니다. 문서의 실행 예시에는 기본 명령인
`natjang`을 씁니다.

## 2. 구조

아래 그림은 5단계까지 마친 구조입니다. 로컬 파일은 SSH를 거치지 않고 Natjang이
직접 읽습니다.

```text
Windows PC                                         Linux 서버
┌──────────────────────────────┐                   ┌─────────────────┐
│ Natjang                      │                   │ .pdf .tex .md   │
│  PDF       hayro → Pixels    │     ssh: 읽기     │ cat, find, git, │
│  텍스트    Rune CodeView     │ ◄──────────────── │ python3(inotify)│
│  Markdown  Rune Markdown     │ Windows ssh: 감시 │                 │
│  diff      Rune DiffView     │ ◄──────────────── │                 │
└──────────────────────────────┘                   └─────────────────┘
```

| 설계 방식 | 선택한 이유 |
| --- | --- |
| 로컬 파일 감시에는 Windows의 `ReadDirectoryChangesW` 사용 | 변경이 있을 때만 알림을 받으므로 주기적으로 확인할 필요가 없습니다. |
| 서버 파일 감시에는 Windows OpenSSH의 `ssh.exe` 사용 | 기존 키와 `~/.ssh/config`를 그대로 쓸 수 있고, 유휴 CPU 시간이 늘지 않았습니다. |
| 서버 파일을 읽는 방식은 5-1에서 결정 | 연결을 공유하면 빨라지지만 관리할 것이 늘어납니다. 실제 서버에서 시간을 잰 뒤 정합니다. |
| 서버에서 파일 변경 알림 전송 | 파일이 바뀌지 않으면 PC와 서버 모두 변경 여부를 반복해서 확인할 필요가 없습니다. |
| 파일 전체 전송 | `main_draft.pdf`의 크기가 약 0.4 MB여서 일부만 따로 보낼 필요가 없습니다. |
| PDF 렌더러로 hayro 사용 | Rust로만 작성되어 별도 DLL이 필요 없습니다. 기능이 부족하면 `pdfium-render`로 교체합니다. |
| Rune 버전을 특정 커밋으로 고정 | Rune은 아직 정식 출시 전이며 문서에서도 특정 커밋을 지정하도록 안내합니다. |

이 문서에서는 Windows OpenSSH의 `ssh.exe`를 Windows `ssh`, Git for Windows에
들어 있는 `ssh.exe`를 Git `ssh`라고 부릅니다.

**서버 파일 감시에는 Windows `ssh`를 씁니다.** 연결 하나를 계속 유지하고 열어 둔
파일이 바뀔 때만 알림을 받습니다. 감시에는 표준 입력 파이프가 필요합니다. 이
조건에서 60초 동안 늘어난 CPU 시간은 Git `ssh`가 약 235 ms, Windows `ssh`가 0
ms였습니다.

**서버의 파일, 목록, diff를 읽는 방식은 다음 두 가지 중에서 고릅니다.** 기본은
새 접속 방식입니다. 5-1의 선택 기준을 충족할 때만 공유 연결 방식을 씁니다.

| | 새 접속 | 공유 연결 |
| --- | --- | --- |
| 프로그램 | Windows `ssh` | Git `ssh` |
| 동작 | 읽을 때마다 새로 접속 | `-M -N`으로 연결 하나를 유지하고 `-O proxy`로 그 연결을 사용 |
| 임시 서버에서 잰 시간 | 270\~453 ms | 183\~264 ms |
| 추가 부담 | 없음 | 실행할 때 Git for Windows 필요, 인증 방식 두 가지 확인, 공유 연결의 생성·복구·종료, 소켓 파일 관리 |

Windows `ssh`는 연결 공유를 지원하지 않습니다. Git `ssh`는 일반적인 공유
방식에는 실패하지만 `-O proxy`를 붙이면 연결을 공유합니다. 표준 입력을 연결하지
않으면 Git `ssh`도 유휴 CPU 시간이 늘지 않았으므로, 공유 연결은 그 상태로
유지합니다.

PDF, 텍스트, Markdown 뷰어에서 함께 쓸 파일 읽기와 변경 감시 코드는 1단계에서
로컬용으로 구현합니다. 5단계에서는 여기에 서버용 코드를 추가합니다.

### 서버 파일 감시 방식

VS Code와 Zed의 소스 코드를 확인해 보니 두 앱은 같은 방식으로 파일 변경을
감지합니다. 서버에서 실행하는 프로그램이 Linux의 inotify로 변경을 감지하고 원격
연결로 알림을 보냅니다.

| | VS Code | Zed | Natjang |
| --- | --- | --- | --- |
| 서버 프로그램 | VS Code Server | `remote_server` | `python3`에 넘기는 짧은 스크립트 |
| 감지 | inotify | inotify | inotify |
| 이벤트를 모으는 시간 | 75 ms | 100 ms | 100 ms |
| 감시 범위 | 작업 폴더 전체 | 작업 폴더 전체 | 열린 파일이 있는 폴더만 |
| 주기적 확인 | 설정했을 때만 | NFS 등에서 2초 간격 | `python3`가 없거나 NFS 등을 쓸 때 5초 간격 |

Natjang은 열어 둔 문서만 새로 고치면 되므로 해당 문서가 있는 폴더만 감시합니다.
2026-12-24에 이 서버에서 확인한 VS Code의 inotify 감시 항목은 4,189개였습니다.
Natjang은 열어 둔 문서가 있는 폴더마다 감시 항목을 하나씩 등록합니다.

## 3. 저전력 목표

| 지표 | 상태 | 목표 |
| --- | --- | --- |
| 소비 전력 | `main_draft.pdf`를 열고 조작하지 않을 때와 최소화했을 때 | Natjang을 실행하지 않은 상태와 구별되지 않음 |
| CPU 시간 | 위와 같음 | 60초 동안 증가량 0.1초 이하 |
| GPU 실행 시간 | 위와 같음 | 60초 동안 증가량 0.1초 이하 |
| 메모리 | `main_draft.pdf`를 열었을 때 | 200 MB 이하 |

**첫 번째 목표를 달성했는지는 소비 전력으로 판단합니다.** 이 계획서에서 소비
전력은 CPU 패키지의 평균 전력을 뜻합니다. CPU 시간과 GPU 실행
시간은 전력 소모의 간접 지표입니다. 짧게 자주 깨어나는 동작의 영향은 이 두
값에 충분히 드러나지 않을 수 있습니다. 두 지표는 개발 중에 문제를 빨리 찾는
용도로 씁니다.

CPU, GPU, 메모리의 수치는 임의로 정한 초기 목표입니다. 0-2에서 빈 Rune 앱의 자원
사용량을 측정한 뒤 조정합니다. 서버 파일을 열었을 때의 CPU 시간과 메모리
사용량은 Natjang과 Natjang이 계속 실행해 두는 `ssh.exe`의 측정값을 각각
합산합니다.

전력 소모를 줄이기 위해 다음 원칙에 따라 구현합니다.

- 화면에 보이는 내용이 바뀔 때만 화면을 다시 그립니다. Rune의 `poll`도 이때만
  `true`를 반환합니다.
- 앱을 조작하지 않을 때도 계속 작동하는 타이머나 애니메이션은 쓰지 않습니다.
  깜박이는 커서도 넣지 않습니다.
- 창이 가려지거나 최소화된 동안에는 파일이 바뀌었다는 사실만 기록합니다. 파일을
  다시 읽거나 화면을 그리지 않고, 창이 다시 보이면 한 번만 읽습니다.
- PDF는 화면에 보이는 페이지와 그 앞뒤로 한 페이지씩만 그립니다. 페이지 이미지는
  합계 64 MB까지만 보관합니다.
- 서버 연결이 끊기면 재접속 간격을 1초, 2초, 4초 순으로 늘립니다. 최대 간격은
  60초입니다. 창이 가려진 동안에는 재접속하지 않습니다.

### CPU, GPU, 메모리 측정

측정 전에 다른 창에서 사용 중인 `ssh`를 모두 종료합니다. 아래 두 명령을 60초
간격으로 두 번 실행하고 두 시점의 `CPU`와 `GpuMs` 값이 얼마나 차이 나는지
확인합니다. `CPU`의 단위는 초, `GpuMs`의 단위는 밀리초입니다.

```powershell
Get-Process natjang, ssh | Select-Object Name, Id, CPU, @{n='MB';e={[int]($_.PrivateMemorySize64/1MB)}}
```

```powershell
$id = (Get-Process natjang).Id
Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine | Where-Object Name -like "pid_${id}_*" | Measure-Object RunningTime -Sum | Select-Object @{n='GpuMs';e={$_.Sum/1e4}}
```

### 소비 전력 측정

CPU에 내장된 누적 에너지 값을 Windows에서 읽어 평균 전력을 계산합니다. 배터리
잔량을 쓰지 않으므로 전원 어댑터를 연결한 채 잴 수 있습니다. 실제로 쓸
노트북에서 아래 함수를 만들고 1분 동안 시험합니다.

```powershell
function Measure-Power($sec) {
  $read = { Get-CimInstance Win32_PerfRawData_PowerMeterCounter_EnergyMeter -Filter "Name LIKE '%_PKG'" }
  $a = & $read; Start-Sleep $sec; $b = & $read
  [math]::Round(($b.Energy - $a.Energy) * 3.6e-6 / ($b.Time - $a.Time), 2)
}
Measure-Power 60
```

결과의 단위는 W입니다. 오류가 나거나 0이 나오면 그 노트북에서는 이 방법을 쓸 수
없으므로 콘센트에 꽂는 전력계 등 다른 방법을 정합니다. 값이 나오면 다음 세
상태를 비교합니다.

- **A:** Natjang을 실행하지 않은 상태
- **B:** Natjang 창이 보이지만 조작하지 않는 상태
- **C:** Natjang 창을 최소화한 상태

1. 다른 앱을 종료합니다. 전원 연결 상태, 전원 모드, 화면 밝기, Wi-Fi는 측정하는
   동안 바꾸지 않습니다.
2. A, B, C, A, B, C, A 순서로 상태를 바꿉니다. 상태를 바꿀 때마다 30초를 기다린
   뒤 `Measure-Power 180`을 실행합니다. 전체 측정에는 약 25분이 걸립니다.
3. B와 C의 평균에서 A의 평균을 뺀 값을 각각 증가량으로 기록합니다.

세 번 잰 A의 최댓값과 최솟값의 차이를 측정 오차로 봅니다.

- 측정 오차가 0.5 W를 넘으면 조건을 점검하고 다시 측정합니다.
- B와 C의 증가량이 모두 측정 오차 이하이면 통과합니다.
- 하나라도 측정 오차보다 크면 통과하지 못한 것으로 보고 원인을 찾습니다.

3분, 30초, 0.5 W는 임의로 정한 값입니다. 0-2에서 측정한 뒤 조정합니다.

이 방법에는 다음과 같은 한계가 있습니다.

- CPU 패키지의 전력만 잽니다. 화면, Wi-Fi, SSD, 별도 그래픽 카드의 전력은
  포함하지 않습니다.
- 전원을 연결했을 때와 배터리를 쓸 때의 전력 설정이 다르면 결과도 다를 수
  있습니다.
- 측정 오차보다 작은 증가량은 찾아내지 못합니다.

## 4. 준비

아래 명령에서 `server`는 `~/.ssh/config`에 등록한 서버 이름으로 바꿉니다.
0단계에서는 시험용 문서를 내려받을 때만 서버에 접속합니다. 비밀번호를 입력하지
않아도 SSH 키로 접속할 수 있어야 합니다.

먼저 Git, Rust, Visual Studio C++ 빌드 도구를 설치합니다. Natjang을 실행할 때도
diff를 보려면 Git이 필요합니다. 5-1에서 공유 연결을 선택하면 Git for Windows의
`ssh`도 씁니다.

```powershell
winget install Git.Git
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

새 PowerShell 창을 열고 Rune에서 쓰는 Rust 버전을 설치합니다.

```powershell
rustup toolchain install 1.99.1
rustup default 1.99.1
```

PC에 `ssh.exe`가 여러 개 있을 수 있으므로 앱과 시험 명령에서는 전체 경로로
실행합니다. 5-1의 명령을 실행하기 전에 같은 PowerShell 창에서 두 경로를
지정합니다. Git을 현재 사용자용으로 설치했다면 `HKLM:`을 `HKCU:`로 바꿉니다.

```powershell
$winssh = "$env:SystemRoot\System32\OpenSSH\ssh.exe"
$gitssh = Join-Path (Get-ItemProperty HKLM:\SOFTWARE\GitForWindows).InstallPath 'usr\bin\ssh.exe'
```

Git `ssh`는 Windows의 `ssh-agent`에 등록한 키를 바로 쓰지 못합니다. 암호가 걸린
키를 이 에이전트로만 쓰고 있다면 Git `ssh`로는 접속하지 못할 수 있습니다.

이 계획서에서는 작업 폴더를 `C:\dev\`로 가정합니다. 다른 폴더를 쓰면 아래 명령의
경로도 그에 맞게 바꿉니다.

## 5. 개발 단계

### 첫 버전의 개발 범위

| 첫 버전에 넣을 기능 | 추후 결정할 기능 | 제외할 기능 |
| --- | --- | --- |
| 로컬 파일과 SSH 서버 파일 열기 | SyncTeX로 PDF와 소스 사이를 오가는 기능 | 편집과 저장 |
| PDF 뷰어 | HTML을 기본 브라우저로 열기 | `latexmk` 실행 |
| 텍스트 뷰어와 구문 강조 | 앱 안에서 HTML 보기 | 스테이징, 커밋, 되돌리기, 터미널, LSP |
| Markdown 렌더러 | macOS, Linux 지원 | 플러그인 |
| 파일 목록, 자동 새로 고침 | 커밋이나 브랜치 비교 | PDF 간 비교 |
| Git diff 뷰어(커밋하지 않은 변경 내용) | | |

각 단계의 통과 기준을 모두 충족하면 다음 단계로 넘어갑니다.

| 단계 | 내용 | 대상 파일 |
| --- | --- | --- |
| 0단계 | PDF 렌더러와 Rune 시험 | 로컬 |
| 1단계 | PDF 뷰어와 공통 코드 | 로컬 |
| 2단계 | 텍스트 뷰어와 파일 목록 | 로컬 |
| 3단계 | Markdown 렌더러 | 로컬 |
| 4단계 | Git diff 보기 | 로컬 |
| 5단계 | SSH 시험과 서버 파일 뷰어 | SSH 서버 |

### 0단계: 개발 전에 확인할 사항

앱을 만들기 전에 문제가 생길 가능성이 큰 PDF 렌더링과 Rune을 따로 시험합니다.
SSH 관련 시험은 5단계를 시작할 때 합니다.

#### 0-1. PDF 렌더링

```powershell
cd C:\dev
scp server:/절대/경로/main_draft.pdf .
git clone https://github.com/LaurenzV/hayro
cd hayro
cargo run --release -p hayro --example render -- C:\dev\main_draft.pdf C:\dev\pages
```

`C:\dev\pages`에 저장한 PNG와 평소 쓰는 PDF 뷰어에서 연 원고를 비교합니다.

- 본문 글꼴, 수식, 표의 선, 그림이 두 화면에서 모두 같게 보이면 통과합니다.
- **기준에 미치지 못하면** `pdfium-render`로 같은 PDF를 시험합니다. 이 경우에는
  Pdfium DLL을 앱과 함께 배포해야 합니다.

Windows PowerShell 5.1에서는 `>`로 출력을 저장하면 바이너리 파일이 손상됩니다.
따라서 PDF를 내려받을 때는 `ssh server cat ... > main.pdf`를 쓰지 않습니다.

#### 0-2. Rune의 텍스트와 Markdown

```powershell
cd C:\dev
cargo +1.99.1 install --git https://github.com/anomalyco/rune --rev fe9b5cfd5409a32d66958d3ecad4645197ae2c75 rune-cli
rune new natjang --rev fe9b5cfd5409a32d66958d3ecad4645197ae2c75
cd natjang
rune doctor
rune dev
```

기본 창이 열리면 `rune dev`를 끝내고 `cargo run --release`로 다시 실행합니다.
아무 기능도 넣지 않은 이 상태에서 3절의 방법으로 소비 전력, CPU 시간, GPU 실행
시간, 메모리를 측정해 기록합니다. PDF 뷰어를 만들기 전에 Rune만으로 저전력
목표를 달성할 수 있는지 확인하기 위해서입니다.

그다음 같은 커밋의 `rune-kit`을 의존성에 추가하고 `markdown`과 `math`
기능 플래그를 켭니다. 논문 저장소에서 `GLOSSARY.md`를 `scp`로 내려받아
`Markdown`과 `CodeView`로 각각 열어 봅니다. 이 파일에는 한글, 표, 수식이 함께
들어 있습니다.

구문 강조는 `sections/numerical_experiments.tex`와 `references.bib`를
`CodeView`로 열어 확인합니다.

- [ ] 한글이 네모나 빈칸으로 표시되지 않습니다.
- [ ] 표와 `$...$` 수식을 읽을 수 있습니다.
- [ ] `.tex` 파일에서 명령, 주석, 수식이 서로 다른 색으로 표시됩니다.
- [ ] `.bib` 파일에서 항목 종류, 필드 이름, 값을 색으로 구분할 수 있습니다.
- [ ] 스크롤이 끊기지 않습니다.
- [ ] 한글을 선택해 복사한 뒤 다른 앱에 붙여 넣으면 원문과 일치합니다.
- [ ] `cargo run --release`로 앱을 실행한 뒤 조작하지 않으면 창이 보일 때와
  최소화했을 때 모두 3절의 소비 전력, CPU, GPU 목표를 충족합니다.

#### 시험 결과에 따른 결정

- 0-1에서 두 렌더러가 모두 통과 기준에 미치지 못하면 개발을 중단합니다.
- 0-2를 통과하지 못하면 [GPUI Kit](https://github.com/longbridge/gpui-kit)으로
  유휴 전력 측정을 포함해 같은 시험을 반복합니다. Rune과 GPUI Kit의 라이선스는
  모두 상용 배포를 허용합니다.
- 다만 `.bib` 파일의 구문 강조만 제대로 작동하지 않으면 개발을 계속합니다.
  첫 버전에서는 `.bib` 파일을 구문 강조 없이 표시합니다.

### 1단계: 로컬 PDF 뷰어와 공통 코드

먼저 각 뷰어에서 함께 쓸 코드를 작성합니다.

1. `natjang C:\경로\main.pdf` 형식의 인자를 해석합니다. 상대 경로는 현재 폴더를
   기준으로 계산합니다.
2. 파일을 바이트 단위로 읽습니다. 파일을 읽는 코드와 감시하는 코드는 뷰어 코드와
   분리합니다. 5단계에서 뷰어를 고치지 않고 서버용 코드를 추가하기 위해서입니다.
3. 열어 둔 파일을 감시하다가 수정 시각이나 크기가 바뀌면 다시 읽습니다.
4. 파일 읽기와 렌더링은 화면을 그리는 스레드 밖에서 처리합니다.

#### 로컬 파일 감시

열어 둔 파일이 있는 폴더를 Windows의 `ReadDirectoryChangesW`로 감시합니다. 하위
폴더는 감시하지 않습니다.

- 폴더를 감시하므로 편집기가 원본을 임시 파일로 교체해도 변경을 감지할 수
  있습니다.
- 100 ms 동안 들어온 이벤트를 모아 한 번만 처리합니다.
- 이벤트가 너무 많아 일부를 받지 못하면 열어 둔 파일의 수정 시각과 크기를 모두
  다시 확인합니다.
- 다른 프로그램이 파일을 쓰는 중이어서 읽지 못하면 기존 화면을 그대로 두고 잠시
  뒤 다시 읽습니다.

#### PDF 화면

공통 코드가 준비되면 PDF 뷰어를 만듭니다.

1. hayro로 화면에 보이는 페이지와 그 앞뒤로 한 페이지씩만 그립니다.
2. 렌더링한 이미지를 `Pixels::from_rgba`에 넘겨 화면에 표시합니다.
3. 세로 스크롤, 확대, 화면 폭에 맞추기 기능을 추가하고 페이지 번호를 표시합니다.

빌드 중에는 PDF 파일이 아직 완성되지 않았을 수 있습니다. 새 PDF가 열리지 않으면
기존 화면을 그대로 두고 잠시 뒤 파일을 다시 읽습니다.

#### 통과 기준

- [ ] 로컬에 저장한 `main_draft.pdf`와 `supplement_draft.pdf`를 처음부터 끝까지 볼
  수 있습니다.
- [ ] PDF를 새 파일로 바꾸면 보던 페이지와 스크롤 위치를 유지한 채 새 PDF가
  표시됩니다.
- [ ] 경로에 공백과 한글이 있어도 파일을 열 수 있습니다.
- [ ] 파일을 열어 둔 동안에도 다른 프로그램이 그 파일을 수정하거나 교체할 수
  있습니다.
- [ ] `main_draft.pdf`를 연 상태로 소비 전력을 포함한 3절의 목표를 모두
  충족합니다.

첫 버전의 PDF 뷰어에서는 텍스트 선택과 검색 기능을 제외합니다. 직접 써 보고
필요하면 추가합니다.

### 2단계: 로컬 텍스트 뷰어와 파일 목록

1. 텍스트 파일은 `CodeView`로 열고 줄 번호와 구문 강조를 켭니다.
2. Rune의 `lang_for_path`로 파일의 언어를 판별합니다. 언어를 알 수 없으면 구문
   강조 없이 표시합니다.
3. 현재 파일에서 텍스트를 검색하거나 원하는 줄 번호로 이동할 수 있게 합니다.
4. 폴더를 열면 화면 왼쪽에 파일 목록을 표시합니다.
5. 여러 문서를 각각 별도의 탭에서 열 수 있게 합니다.

#### 구문 강조

구문 강조에는 Rune의 내장 기능을 그대로 씁니다. 첫 버전에서는 TeX, BibTeX,
Python, Markdown, JSON, YAML, TOML, 셸의 구문 강조를 확인합니다. 다른 언어는
Rune에서 지원하는 범위까지 표시하고 따로 시험하지 않습니다.

- 먼저 글자를 표시하고 구문 분석이 끝나면 색을 입힙니다. 구문 분석은 화면을
  그리는 스레드 밖에서 처리합니다.
- 파일을 열거나 내용이 바뀔 때만 구문을 분석합니다. 가려진 탭은 다시 보일 때까지
  분석을 미룹니다.
- Rune의 `SyntaxTheme::from_kit`을 바탕으로 밝은 테마와 어두운 테마에 맞는 색을
  각각 정합니다.
- Rune은 기본 설정에서 20 KiB를 넘는 줄에 구문 강조를 적용하지 않습니다. 이
  제한은 그대로 둡니다.
- `.log`, `.csv`, `.txt` 파일은 Rune이 언어를 판별하지 않으므로 구문 강조 없이
  표시합니다.

#### 파일 목록

Git 저장소에서는 아래 명령으로 파일 목록을 가져옵니다. `.gitignore` 규칙에 따라
목록에서 빠지는 PDF도 있으므로 프로젝트 폴더 바로 아래의 PDF는 따로 찾아 목록에
추가합니다.

```text
git -C <프로젝트> ls-files -z -co --exclude-standard
```

Git 저장소가 아니면 폴더를 펼칠 때 해당 폴더의 목록만 읽습니다.

바이너리 파일이나 UTF-8 이외의 인코딩을 쓴 파일은 내용 대신 안내 문구를
표시합니다. 텍스트 파일이 10 MB를 넘으면 사용자에게 파일을 열어도 되는지
묻습니다. 10 MB는 임의로 정한 기준이며 시험 후 조정합니다.

#### 통과 기준

- [ ] `.tex`, `.bib`, `.py`, `.md` 파일과 로그 파일이 제대로 표시됩니다.
- [ ] 여덟 언어의 예제 파일에서 아래 요소의 색이 나머지 글자의 색과 구별됩니다.
  0-2에서 `.bib` 파일의 구문 강조가 작동하지 않았다면 이 항목에서 BibTeX는
  제외합니다.
  - TeX: 명령, 주석
  - BibTeX: 항목 종류, 필드 이름
  - Python, 셸, YAML, TOML: 주석, 문자열
  - JSON: 문자열
  - Markdown: 제목, 코드
- [ ] 밝은 테마와 어두운 테마 모두에서 글자 색과 관계없이 내용을 읽을 수
  있습니다.
- [ ] 1 MB 텍스트 파일을 열면 구문 강조가 끝나기 전에 글자가 보이고 스크롤이
  끊기지 않습니다.
- [ ] 구문 강조가 끝난 뒤 앱을 조작하지 않으면 3절의 CPU와 GPU 목표를
  충족합니다.
- [ ] 파일을 수정하면 보던 위치를 유지한 채 새 내용이 표시됩니다.
- [ ] 탭을 다섯 개 열어 두어도 3절의 CPU와 GPU 목표를 충족합니다.

### 3단계: 로컬 Markdown 렌더러

1. `.md` 파일을 열면 먼저 렌더링한 문서를 보여 줍니다. 단추를 누르면 원문으로
   전환할 수 있습니다.
2. 이미지 경로가 상대 경로이면 문서가 있는 폴더를 기준으로 경로를 계산합니다.
   1단계의 공통 코드로 이미지를 읽어 `Markdown::images`에 넘깁니다.
3. 사용자가 링크를 누르면 `Markdown::on_link`로 처리합니다. 상대 경로로 연결된
   문서는 Natjang에서 열고 `https://` 주소는 기본 브라우저에서 엽니다.
4. 문서의 링크가 다른 프로그램을 실행하지 않도록 그 밖의 주소 형식은 열지
   않습니다.
5. `https://` 이미지는 자동으로 내려받지 않고 대체 텍스트를 표시합니다.

Rune의 Markdown 구성 요소에서 HTML 태그를 렌더링하는 코드는 찾지 못했습니다.
따라서 `<img>`나 `<details>`가 들어 있는 문서는 GitHub에서 볼 때와 다르게 보일
수 있습니다. 첫 버전에서는 `html_as_text`를 켜서 태그를 텍스트로 표시합니다.
이 때문에 자주 불편을 겪으면 `<img>`와 `<br>`부터 직접 처리합니다.

#### 통과 기준

- [ ] `GLOSSARY.md`와 `instructions/notation/symbols.md`의 표와 수식을 읽을 수
  있습니다.
- [ ] 상대 경로로 지정한 이미지가 보이고 링크를 누르면 연결된 문서가 열립니다.
- [ ] 문서를 수정하면 새 내용이 표시되고 스크롤 위치는 보던 곳에서 크게 벗어나지
  않습니다.
- [ ] 렌더링하지 못한 부분이 아무런 표시 없이 사라지지 않습니다.

이 논문 저장소의 Markdown 문서에는 상대 경로로 지정한 이미지가 없어 시험용
문서를 따로 만듭니다.

### 4단계: 로컬 Git diff 보기

커밋하지 않은 변경 내용만 보여 줍니다. 스테이징, 커밋, 되돌리기 단추는 두지
않습니다.

1. 변경된 파일 목록에 Git이 아직 추적하지 않는 파일도 포함합니다.
   추적하지 않는 파일을 누르면 2단계에서 만든 텍스트 뷰어로 엽니다.
2. 사용자가 비교 범위를 선택할 수 있게 합니다. 기본값은 전체 변경입니다.
3. `diff::parse`로 diff를 읽고 `DiffView`로 표시합니다.
4. 단추를 눌러 한 화면에 합쳐 보거나 좌우로 나눠 볼 수 있게 합니다. 창이 좁으면
   합쳐서 보여 줍니다.
5. LaTeX 원고는 한 줄이 길어 줄 단위로만 비교하면 바뀐 곳을 찾기 어렵습니다.
   그래서 바뀐 단어를 표시하고 자동 줄바꿈을 켭니다.
6. 다음 변경 위치나 다음 파일로 이동하는 단축키를 추가합니다.

PC에 설치된 `git.exe`로 아래 두 명령을 실행해 파일 목록과 diff를 가져옵니다.
셸을 거치지 않고 인자를 직접 넘깁니다.

```text
git --no-pager --no-optional-locks -c core.quotePath=false -C <프로젝트> status --porcelain=v2 -z --untracked-files=all
git --no-pager --no-optional-locks -c core.quotePath=false -C <프로젝트> diff --no-color --no-ext-diff --no-textconv HEAD
```

| 비교 범위 | `git diff`의 인자 |
| --- | --- |
| 전체 변경 | `HEAD` |
| 스테이징한 변경 | `--cached` |
| 스테이징하지 않은 변경 | 없음 |

각 옵션은 다음과 같은 이유로 사용합니다.

- `--no-optional-locks`는 조회할 때 Git 인덱스 파일을 갱신하지 않도록 합니다.
  이렇게 하면 인덱스 갱신을 두고 다른 Git 작업과 충돌하는 일을 피할 수 있습니다.
- `core.quotePath=false`는 한글 파일 이름을 그대로 출력하도록 합니다.
- `--no-ext-diff`와 `--no-textconv`는 저장소 설정에 등록된 외부 프로그램이
  실행되지 않도록 합니다.

아직 커밋이 없는 저장소에서는 `HEAD`를 쓸 수 없으므로 `--cached`를 사용합니다.

변경되지 않은 부분을 펼쳐 보려면 파일 전체 내용이 필요합니다. 사용자가 펼치기
단추를 누르면 해당 파일에만 `-U1000000`을 붙여 `git diff`를 다시 실행합니다.
결과는 `diff::parse_folded`로 읽습니다. 처음부터 모든 파일에 이 옵션을 적용하면
읽을 양이 늘어납니다. 현재 논문 저장소의 변경 내용을 기준으로 보면 약 109 KB에서
681 KB로 늘어납니다.

전력 소모를 줄이기 위해 **저장소 전체를 감시하지 않습니다.** 다음 세 경우에만
diff를 새로 고칩니다.

- diff 화면을 열 때
- 다른 창에 있다가 Natjang으로 돌아올 때
- 새로 고침 단추를 누를 때

#### 통과 기준

- [ ] 파일 목록과 변경 내용이 같은 옵션으로 직접 실행한 `git diff` 결과와
  일치합니다.
- [ ] 긴 줄에서도 어떤 단어가 바뀌었는지 구분할 수 있습니다.
- [ ] 새 파일, 삭제한 파일, 이름을 바꾼 파일, 바이너리 파일이 오류 없이
  표시됩니다.
- [ ] 파일 이름에 한글과 공백이 있어도 이름이 제대로 표시됩니다.
- [ ] diff를 보는 동안 `.git/index`가 바뀌지 않습니다.
- [ ] 변경된 파일이 40개이고 diff 크기가 약 100 KB일 때 스크롤이 끊기지
  않습니다.
- [ ] diff 화면을 열어 둔 채 앱을 조작하지 않으면 3절의 CPU와 GPU 목표를
  충족합니다.

파일 40개와 diff 100 KB는 2026-12-24에 논문 저장소에서 확인한 변경량(파일 37개,
약 109 KB)을 기준으로 정했습니다.

### 5단계: SSH 서버 파일 뷰어

1\~4단계의 통과 기준을 모두 충족한 뒤 시작합니다. 뷰어는 그대로 쓰고 서버 파일을
읽고 감시하는 코드를 추가합니다. 먼저 5-1과 5-2의 시험을 합니다.

#### 5-1. SSH 접속 시간과 읽기 방식 선택

실제로 쓸 서버에서 측정합니다. 먼저 두 프로그램이 비밀번호를 묻지 않고
접속하는지 확인합니다. Windows `ssh`는 감시에도 쓰므로 반드시 접속할 수 있어야
합니다.

```powershell
& $winssh -o BatchMode=yes server true; $LASTEXITCODE
& $gitssh -o BatchMode=yes server true; $LASTEXITCODE
```

접속에 실패해 빨리 끝난 실행도 짧은 시간으로 기록됩니다. 그래서 실행 시간과 종료
코드를 함께 출력하는 함수를 씁니다.

```powershell
function Measure-Ssh($exe, [string[]]$arg) {
  1..10 | ForEach-Object {
    $ms = (Measure-Command { & $exe @arg }).TotalMilliseconds
    [pscustomobject]@{ ms = [int]$ms; exit = $LASTEXITCODE }
  } | Sort-Object ms
}
```

새로 접속하는 시간을 잽니다.

```powershell
Measure-Ssh $winssh '-o', 'BatchMode=yes', 'server', 'true'
```

그다음 공유 연결을 만들고 이 연결로 명령을 실행하는 시간을 잽니다. 마지막 명령은
공유 연결을 끝냅니다.

```powershell
$sock = "$env:TEMP\nj-test.sock" -replace '\\', '/'
Start-Process $gitssh -WindowStyle Hidden -ArgumentList '-M', '-S', $sock, '-N', '-o', 'BatchMode=yes', 'server'
Start-Sleep 5
Measure-Ssh $gitssh '-S', $sock, '-O', 'proxy', 'server', 'true'
& $gitssh -S $sock -O exit server
```

열 번의 종료 코드가 모두 0일 때만 그 방식을 성공으로 봅니다. 하나라도 0이 아니면
원인을 고친 뒤 다시 측정하고, 고칠 수 없으면 실패로 봅니다. 시간은 열 번의
중앙값으로 비교합니다. 정렬된 결과에서 다섯 번째와 여섯 번째 값의 평균입니다.

| 새 접속(Windows `ssh`) | 공유 연결(Git `ssh`) | 선택 |
| --- | --- | --- |
| 1초 이내 | 실패했거나, 새 접속보다 300 ms 이상 빠르지 않음 | 새 접속 |
| 1초 이내 | 새 접속보다 300 ms 이상 빠름 | 공유 연결 |
| 1초 초과 | 1초 이내 | 공유 연결 |
| 1초 초과 | 실패했거나 1초 초과 | [russh](https://crates.io/crates/russh) 검토 |

russh를 쓰면 앱이 연결 하나를 직접 유지합니다. 이 경우에는 앱이 키와 접속 설정도
직접 읽어야 합니다.

1초는 파일을 열 때 이 정도는 기다릴 수 있다고 보고 임의로 정한 값입니다. 300
ms는 공유 연결의 추가 부담을 받아들일 만한 차이로 보고 임의로 정한 값입니다.

#### 5-2. SSH 연결을 포함한 유휴 전력

서버용 기능을 모두 만들기 전에 SSH 연결을 유지해도 저전력 목표를 달성할 수
있는지 확인합니다.

1. 4단계까지 만든 앱에 아래 감시 스크립트를 실행하는 코드를 추가합니다. 5-1에서
   공유 연결을 선택했다면 공유 연결도 함께 유지합니다. 여기서 만든 코드는
   5-3에서 이어서 씁니다.
2. 서버의 파일 하나를 감시하면서 3절의 방법으로 소비 전력, CPU 시간, GPU 실행
   시간, 메모리를 측정합니다.

- [ ] 창이 보일 때와 최소화했을 때 모두 3절의 소비 전력, CPU, GPU 목표를
  충족합니다.
- [ ] 서버에서 감시 중인 파일을 수정하면 앱이 알림을 받습니다.

전력, CPU, GPU 목표를 충족하지 못하면 공유 연결, 감시 연결 순으로 하나씩 빼고
다시 측정해 원인을 찾습니다. 공유 연결이 원인이면 읽기를 새 접속 방식으로
바꿉니다. 두 연결을 모두 빼도 통과하지 못하면 이 단계에서 추가한 다른 코드를
확인합니다.

#### 5-3. 서버 파일 읽기와 감시

1. `natjang server:/절대/경로/main.pdf` 형식의 인자를 해석합니다. `C:\`나
   `C:/`처럼 드라이브 문자로 시작하는 경로는 로컬 파일로 처리합니다.
2. 5-1에서 선택한 방식으로 `cat -- <경로>`를 실행하고 표준 출력을 바이트 단위로
   읽습니다.
3. 열어 둔 파일을 감시하다가 수정 시각이나 크기가 바뀌면 다시 읽습니다.
4. SSH 통신은 화면을 그리는 스레드 밖에서 처리합니다.

원격 셸에 넘길 경로는 작은따옴표로 감싸고, 경로 안의 작은따옴표는 `'\''`로
바꿉니다. 이 처리를 빠뜨리면 공백이 있는 경로를 열 수 없고 파일 이름이 명령으로
실행될 수 있습니다.

#### 공유 연결

5-1에서 공유 연결을 선택한 경우에만 구현합니다. 아래 첫 번째 명령으로 공유
연결을 유지하고, 파일을 읽을 때마다 두 번째 명령을 실행합니다.

```text
<Git ssh> -M -S <소켓> -N -o BatchMode=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 server
<Git ssh> -S <소켓> -O proxy server "cat -- '<경로>'"
```

- 두 명령 모두 표준 입력을 연결하지 않습니다. Rust에서는 `Stdio::null()`을
  씁니다.
- 소켓 파일은 `%TEMP%`에 두고 연결할 때마다 새 이름을 씁니다. 공유 연결이 강제로
  종료되면 소켓 파일이 남고, 같은 이름으로는 연결을 다시 공유할 수 없습니다.
  앱을 시작할 때 남은 소켓 파일을 `-O check`로 확인해 응답이 없는 것만 지웁니다.
- 공유 연결이 없으면 `-O proxy`는 새로 접속하지 않고 종료 코드 255로 끝납니다.
  이때는 공유 연결을 다시 맺고 한 번 더 읽습니다.
- 앱을 닫을 때는 `-O exit`로 공유 연결을 끝냅니다. 이 처리가 없으면 앱이 종료된
  뒤에도 `ssh.exe`가 PC에 남습니다. 앱이 강제로 종료될 때를 대비해 `ssh.exe`를
  Windows의 Job Object에 넣어 함께 종료되게 합니다.
- 동시에 읽는 파일은 4개까지로 제한합니다. OpenSSH 서버는 기본 설정에서 연결
  하나에 세션을 10개까지만 허용합니다. 4개는 임의로 정한 값입니다.
- 원격 명령은 공백이 들어 있는 인자 하나로 넘깁니다. Git `ssh`는 공백이 없는
  인자에서 작은따옴표를 없앱니다.

#### 감시 연결

아래 감시 스크립트는 앱 안에 문자열로 저장합니다. 서버에는 스크립트 파일을
만들지 않습니다.

```python
import ctypes, os, select, struct, sys, time
libc = ctypes.CDLL(None, use_errno=True)
fd = libc.inotify_init1(os.O_CLOEXEC)
MASK = 0x8 | 0x80 | 0x40 | 0x200  # CLOSE_WRITE, MOVED_TO, MOVED_FROM, DELETE
files = {os.path.abspath(p) for p in sys.argv[1:]}
dirs = {}
for d in {os.path.dirname(p) for p in files}:
    wd = libc.inotify_add_watch(fd, os.fsencode(d), MASK)
    if wd < 0:
        sys.exit(f"inotify: {os.strerror(ctypes.get_errno())}: {d}")
    dirs[wd] = d

def report(paths):
    for p in sorted(paths):
        try:
            s = os.stat(p)
            print(s.st_mtime_ns, s.st_size, p, sep="\t", flush=True)
        except FileNotFoundError:
            print("-", "-", p, sep="\t", flush=True)

report(files)
while True:
    ready, _, _ = select.select([0, fd], [], [])
    if 0 in ready and not os.read(0, 4096):
        break
    if fd in ready:
        time.sleep(0.1)
        buf, i, hit = os.read(fd, 65536), 0, set()
        while i < len(buf):
            wd, mask, _, n = struct.unpack_from("iIII", buf, i)
            name = os.fsdecode(buf[i + 16:i + 16 + n].rstrip(b"\0"))
            if mask & 0x4000:  # queue overflow
                hit |= files
            hit.add(os.path.join(dirs.get(wd, ""), name))
            i += 16 + n
        report(hit & files)
```

Windows `ssh`로 스크립트를 실행합니다. 스크립트 전체를 작은따옴표로 감싸므로
스크립트 안에는 작은따옴표를 쓰지 않습니다.

```text
<Windows ssh> -T -o BatchMode=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 server "python3 -c '<스크립트>' '<경로1>' '<경로2>'"
```

- 스크립트가 시작되면 감시 대상 파일의 상태를 모두 한 번씩 보냅니다. 재접속할 때
  이 정보로 연결이 끊긴 동안의 변경을 확인합니다.
- 파일이 있는 폴더를 감시하므로 편집기가 원본을 임시 파일로 교체해도 알림을
  받습니다.
- 앱이 감시용 `ssh.exe`의 표준 입력을 닫으면 스크립트가 종료됩니다. 감시하는
  동안에는 표준 입력을 열어 둡니다.
- 노트북이 절전 모드에서 돌아왔을 때 연결이 끊겨 있으면 `ssh.exe`가 종료되기까지
  최대 90초 정도 걸립니다. 창이 다시 보이는 시점에 유지하던 연결을 모두
  새로 맺으면 기존 연결이 종료될 때까지 기다릴 필요가 없습니다.
- 열어 둔 문서 목록이 바뀌면 감시 연결만 새로 맺습니다. 공유 연결을 쓰고
  있다면 그대로 둡니다.

`python3`가 없으면 반복문에서 5초마다 `stat`을 실행합니다. NFS나 sshfs
폴더에서도 같은 방식을 씁니다. 다른 컴퓨터에서 파일을 수정하면 inotify가 변경을
알리지 않기 때문입니다.

#### 5-4. 뷰어별 서버 기능

PDF와 텍스트는 5-3의 코드로 읽습니다. 나머지 기능은 다음과 같이 처리합니다.

- **파일 목록:** Git 저장소에서는 아래 두 명령의 결과를 합칩니다. Git 저장소가
  아니면 폴더를 펼칠 때 `find -maxdepth 1`로 해당 폴더의 목록만 읽습니다.
- **Markdown:** 상대 경로로 지정한 이미지를 SSH로 내려받습니다. 상대 경로로
  연결된 문서는 같은 서버에서 엽니다.
- **Git diff:** 서버의 `git`을 씁니다. 원격 명령을 한 번 실행해 파일 목록과
  diff를 함께 가져옵니다. 비교 범위와 새로 고침 조건은 4단계와 같습니다.

파일 목록을 가져오는 명령은 다음과 같습니다.

```bash
git -C '/프로젝트' ls-files -z -co --exclude-standard
find '/프로젝트' -maxdepth 1 -name '*.pdf' -print0
```

Git 변경 내용을 가져오는 명령은 다음과 같습니다.

```bash
G="git --no-pager --no-optional-locks -c core.quotePath=false -C /프로젝트"
$G status --porcelain=v2 -z --untracked-files=all
$G diff --no-color --no-ext-diff --no-textconv HEAD
```

#### 통과 기준

- [ ] 서버의 PDF, 텍스트, Markdown 문서와 Git diff를 로컬에서와 같은 화면으로 볼
  수 있습니다.
- [ ] 서버에서 PDF를 다시 빌드하면 보던 페이지와 스크롤 위치를 유지한 채 새
  PDF가 표시됩니다.
- [ ] 네트워크 연결이 끊겼다가 복구되면 앱을 다시 실행하지 않아도 서버에
  재접속합니다.
- [ ] 경로에 공백과 한글이 있어도 파일을 열 수 있습니다.
- [ ] 앱을 닫으면 서버에 감시 프로세스가 남지 않습니다.
- [ ] 앱을 닫거나 작업 관리자에서 강제로 종료해도 PC에 Natjang이 실행한
  `ssh.exe`가 남지 않습니다.
- [ ] 공유 연결을 선택했다면, 공유 연결용 `ssh.exe`를 강제로 종료해도 다음
  파일을 열 수 있습니다.
- [ ] 서버에서 텍스트나 Markdown 문서를 수정하면 보던 위치에서 크게 벗어나지
  않고 새 내용이 표시됩니다.
- [ ] 서버의 Markdown 문서에서 상대 경로로 지정한 이미지가 보이고 링크를 누르면
  연결된 문서가 열립니다.
- [ ] 파일 목록과 변경 내용이 서버에서 같은 옵션으로 실행한 `git diff` 결과와
  일치합니다.
- [ ] diff를 보는 동안 서버의 `.git/index`가 바뀌지 않습니다.
- [ ] 서버의 `main_draft.pdf`를 연 상태로 소비 전력을 포함한 3절의 목표를 모두
  충족합니다.
- [ ] 서버 문서로 탭을 다섯 개 열어 두어도 3절의 CPU와 GPU 목표를 충족합니다.
- [ ] 노트북이 절전 모드에서 돌아오면 서버에 다시 연결됩니다.

## 6. 시제품 완료 기준과 추가 기능

일주일 동안 VS Code나 Zed에서 문서를 편집하면서 옆에 Natjang을 띄워 둡니다.
이 기간에 다음 네 조건을 모두 충족하면 시제품이 완성된 것으로 봅니다.

- 로컬과 서버의 PDF, 텍스트, Markdown 문서와 커밋하지 않은 변경 내용을 확인할 때
  다른 뷰어를 열 필요가 없습니다.
- 화면을 새로 고치거나 서버에 다시 연결하려고 앱을 재시작할 필요가 없습니다.
- 완성된 앱으로 3절의 소비 전력을 다시 측정해도 목표를 충족합니다.
- 노트북을 배터리로 사용할 때도 전력을 아끼려고 Natjang을 끄고 싶다는 생각이
  들지 않습니다.

일주일 동안 불편했던 점을 기록하고, 그 내용을 바탕으로 아래 기능을 추가할지
결정합니다.

| 후보 | 추가할 조건 | 방법 |
| --- | --- | --- |
| SyncTeX | PDF를 보면서 소스의 해당 위치를 자주 찾을 때 | 서버에서 `synctex`를 실행하고 Natjang의 텍스트 뷰어로 소스를 엽니다. |
| PDF 텍스트 선택과 검색 | PDF에서 텍스트를 자주 복사하거나 검색할 때 | 채택한 PDF 렌더러가 텍스트 추출을 지원하는지 확인합니다. |
| 커밋이나 브랜치 비교 | 커밋한 뒤에도 변경 내용을 자주 확인할 때 | 비교 대상을 고르는 화면을 만들고 `git diff <기준> <대상>`을 실행합니다. |
| HTML | 서버의 HTML 보고서를 자주 볼 때 | 먼저 기본 브라우저에서 엽니다. 이 방식이 부족하면 WebView2를 사용합니다. |

아래 SyncTeX 명령은 서버에 있는 현재 원고로 실행해 결과를 확인했습니다.
`$P`는 프로젝트 폴더의 절대 경로입니다.

```bash
bash -lc 'synctex edit -o "3:200:300:$P/main_draft.pdf"'
bash -lc 'synctex view -i "20:1:$P/sections/intro_sample.tex" -o "$P/main_draft.pdf"'
```

## 7. 확인한 내용과 남은 시험

| 항목 | 상태 |
| --- | --- |
| VS Code와 Zed의 감시 방식 | 두 저장소의 소스 코드에서 확인했습니다. |
| `ReadDirectoryChangesW`로 로컬 파일 감시 | 아직 확인하지 않았습니다. 1단계에서 시험합니다. |
| 서버 감시 스크립트 | 서버에서 파일을 수정·교체·삭제할 때 알림이 오는지 확인했습니다. 표준 입력을 닫으면 스크립트가 종료되는 것도 확인했습니다. 유휴 상태에서 8초 동안 CPU 시간 증가량은 0이었고 메모리 사용량은 약 10 MB였습니다. SSH를 통한 실행은 아직 시험하지 않았습니다. |
| Windows `ssh`와 Git `ssh`의 동작 비교 | Windows PC 안에 띄운 임시 SSH 서버로 확인했습니다(Windows `ssh` 9.5p2, Git `ssh` 10.2p1). `-O proxy`로 4 MB 파일을 정확히 받았고 동시 요청 5개도 처리했습니다. 5-1의 명령으로 재면 새로 접속할 때 270\~453 ms, 공유 연결을 쓸 때 183\~264 ms가 걸렸습니다. 읽기가 끝난 뒤 30초 동안 두 프로그램의 CPU 시간 증가량은 0이었습니다. 실제 서버의 시간은 5-1에서 측정합니다. |
| Job Object로 `ssh.exe` 종료 | 아직 확인하지 않았습니다. 5단계에서 시험합니다. |
| 3절의 측정 명령 | GPU 실행 시간은 다른 프로세스로 시험해 누적값이 나오는 것을 확인했습니다. 소비 전력은 데스크톱 PC(i9-12900K)에서 유휴 때 약 11\~18 W, 코어 하나를 계속 쓸 때 약 25 W로 나왔습니다. i5-7200U PC에서는 2026-12-24에 A 상태를 180초씩 연달아 세 번 재어 2.015 W, 1.857 W, 1.948 W를 얻었습니다(평균 1.940 W, 최댓값과 최솟값의 차이 0.158 W). 이때 Claude Code와 터미널이 실행 중이었습니다. 실제로 쓸 노트북에서는 아직 확인하지 않았습니다. |
| Rune 앱의 유휴 CPU 시간과 GPU 실행 시간 | 아직 측정하지 않았습니다. 0-2에서 측정합니다. |
| Natjang의 소비 전력 | 아직 측정하지 않았습니다. 로컬 파일은 1단계에서, 서버 파일은 5단계에서 측정합니다. |
| `synctex` 명령 | 서버에서 실행해 확인했습니다. SSH를 통한 실행은 아직 시험하지 않았습니다. |
| Rune의 `CodeView`, `Markdown`, 수식 기능 | 소스 코드와 문서에서 확인했습니다. 직접 실행해 보지는 않았습니다. |
| Rune의 구문 강조 | 소스 코드에서 TeX 시험 코드, 파일 이름으로 언어를 판별하는 함수, 줄 길이 제한을 확인했습니다. BibTeX 지원 여부는 소스 코드에서 확인하지 못했습니다. 실제 화면에서 구문 강조가 어떻게 보이는지는 아직 확인하지 않았습니다. |
| 5-4의 `git status`, `git diff` 명령 | 서버에서 실행해 보니 논문 저장소의 Git 인덱스 파일은 바뀌지 않았고 한글 파일 이름도 그대로 출력됐습니다. |
| Rune의 `DiffView` | 소스 코드와 문서에서 확인했습니다. 직접 실행해 보지는 않았습니다. |
| Windows에서 Rune의 한글 표시 | 아직 확인하지 않았습니다. 0-2에서 시험합니다. |
| hayro의 원고 렌더링 | 아직 확인하지 않았습니다. 0-1에서 시험합니다. |
| 4절의 설치 명령, 0단계와 5-1의 Windows 명령 | 5-1의 명령은 임시 SSH 서버로 실행해 동작을 확인했습니다. 나머지는 아직 확인하지 않았습니다. |
| `natjang` 이름 | 2026-12-24에 crates.io, npm, PyPI, GitHub 저장소에서 같은 이름을 찾지 못했습니다. 상표와 도메인은 확인하지 않았습니다. |

## 8. 참고

- Rune: <https://github.com/anomalyco/rune> (MIT)
- Rune 문서: <https://github.com/anomalyco/rune/blob/dev/crates/rune/README.md>
- Rune 부품:
  <https://github.com/anomalyco/rune/blob/dev/crates/rune-kit/README.md>
- hayro: <https://github.com/LaurenzV/hayro> (Apache-2.0 또는 MIT)
- pdfium-render: <https://crates.io/crates/pdfium-render> (MIT 또는 Apache-2.0)
- GPUI Kit: <https://github.com/longbridge/gpui-kit> (Apache-2.0)
