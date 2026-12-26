# Nunjari에서 쓰는 Rune 포크

Nunjari는 [Rune 원본](https://github.com/anomalyco/rune)의 `dev`에 필요한 변경을
추가한 [포크](https://github.com/junetech/rune)를 사용합니다. 포크의
`nunjari` 브랜치에서 변경을 관리하고 [Cargo.toml](../Cargo.toml)의 `rev`에
검증한 커밋의 전체 해시를 지정합니다.

## 현재 기준

| 구분 | 커밋 또는 태그 |
| --- | --- |
| 원본 기준 커밋 | `fe9b5cfd5409a32d66958d3ecad4645197ae2c75` |
| Nunjari에서 사용하는 커밋 | `4ef93af7f315938b02094a8a584d1caf1d66d115` |
| 보존 태그 | `nunjari-4ef93af7f` |

Rune 저장소에서 `upstream`은 원본, `origin`은 포크입니다. `origin/dev`는
원본을 따라갑니다. 아래 다섯 커밋은 위에서부터 차례로 적용했습니다.

## 포크에 남겨 둔 변경

| 커밋 | 변경한 이유 | 원본으로 대체하기 전에 확인할 사항 |
| --- | --- | --- |
| `1a2d6a983` | 수식 이미지를 CPU 메모리에도 보관해 [반복 요청](https://github.com/anomalyco/rune/issues/12023)을 막습니다. | 서로 다른 수식 250개가 있는 Markdown을 화면에 띄우고 이미지가 모두 표시된 뒤 재요청이 멈추는지 확인합니다. |
| `d17b8f016` | [한글을 어절 단위로 줄바꿈](https://github.com/anomalyco/rune/issues/12025)할 수 있게 합니다. | 어절과 글자 중 선택한 기준이 적용되고 일본어와 중국어의 줄바꿈이 그대로인지 확인합니다. 원본 API가 다르면 Nunjari의 호출부도 바꿉니다. |
| `cfef9e9d6` | Windows에서 보조 창이 받은 닫기 요청을 앱 창에 전달합니다. | 최소화한 창을 다른 프로그램에서 닫았을 때 앱이 종료되고 다시 열면 탭과 읽던 위치가 복원되는지 확인합니다. |
| `c971c8c81` | 두 가상 목록의 순서가 바뀌어도 [그리기 캐시](https://github.com/anomalyco/rune/issues/11867)를 올바르게 갱신하도록 슬롯 번호를 정렬합니다. | 두 목록의 순서를 바꾸고 스크롤한 뒤 각 목록의 캐시 키가 맞는지 확인합니다. Nunjari의 탭 이동 테스트도 디버그와 릴리스에서 실행합니다. |
| `4ef93af7f` | diff에서 마우스 단추를 누른 쪽을 기준으로 텍스트를 선택합니다. 반대쪽 줄로 포인터를 옮겨도 선택이 유지됩니다. | 합쳐 보기와 나눠 보기에서 추가한 줄과 삭제한 줄을 번갈아 선택합니다. 일반 복사와 참조 복사가 모두 되고, 화면 밖의 줄까지 선택해도 양쪽 내용이 섞이지 않는지 확인합니다. |

BibTeX 구문 강조는 포크에서 따로 고치지 않습니다.
[PR #12028](https://github.com/anomalyco/rune/pull/12028)이 원본에 병합되면
다음 업데이트 때 반영하고, 두 테마에서 `.bib`와 `.BIB` 파일을 확인합니다.

## 원본 갱신 절차

### Rune 저장소

1. 작업 트리가 깨끗한지 확인하고 두 원격의 필요한 브랜치만 가져옵니다.

   ```powershell
   git fetch upstream dev:refs/remotes/upstream/dev
   git fetch origin dev:refs/remotes/origin/dev nunjari:refs/remotes/origin/nunjari
   git log --oneline origin/dev..upstream/dev
   git log --reverse --oneline origin/dev..origin/nunjari
   ```

2. 현재 Nunjari가 사용하는 커밋에 보존 태그가 있는지 확인합니다. 태그 이름은
   `nunjari-` 뒤에 커밋 해시의 앞 아홉 자를 붙입니다. 이미 푸시한 태그는
   옮기거나 지우지 않습니다. 이전 버전을 빌드할 때도 이 커밋이 필요합니다.
3. `upstream/dev`에서 임시 브랜치를 만듭니다. 원본에서 해결된 변경은 위 표의
   조건으로 검증하고 나머지 커밋만 순서대로 `git cherry-pick`으로 적용합니다.
   수정과 회귀 테스트가 같은 커밋에 있으면 테스트만 먼저 적용해 원본을
   확인합니다.
4. 관련 테스트를 실행합니다. 가상 목록 테스트의 이름은
   `reordered_virtual_lists_keep_their_own_keys`입니다.

   ```powershell
   cargo test --locked -p rune --test runtime_paint keep::scan::clean_spans_tests
   cargo test --locked -p rune-text --lib hangul_words_tests
   cargo test --locked -p rune-window --features windows --lib wm_close_on_helper_window
   cargo test --locked -p rune-kit-core --lib diff::
   cargo test --locked -p rune --test runtime_scroll_sel_web selection::
   ```

5. 검증한 커밋에 새 보존 태그를 만들고 먼저 포크에 푸시합니다. 포크의
   `dev`는 기존 이력을 유지할 수 있을 때만 원본과 맞춥니다. 두 저장소의
   `dev`에는 강제 푸시하지 않습니다.

   ```powershell
   git push origin refs/remotes/upstream/dev:refs/heads/dev
   ```

### Nunjari 저장소

1. `Cargo.toml`에서 일반 의존성과 개발 의존성의 Rune `rev`를 모두 새 태그가
   가리키는 커밋으로 바꿉니다. `cargo tree`로 잠금 파일을 갱신하고 다른
   의존성까지 바뀌지 않았는지 확인합니다.
2. 고지문을 다시 만들고 테스트합니다.

   ```powershell
   python tools/notices.py
   cargo test --locked
   cargo test --release --locked
   ```

3. 위 표의 동작과 [저전력 목표](nunjari-plan.md#3-저전력-목표)를 확인합니다.
   문제가 있으면 기존 커밋을 유지합니다.
4. 검증을 마치면 포크의 `nunjari`를 새 커밋으로 옮깁니다. 이력이 갈라졌다면
   처음 확인한 원격 커밋과 현재 원격 커밋이 같은지 확인하고 그 해시를
   `--force-with-lease`에 명시합니다. 다른 사람이 추가한 커밋이 있으면 먼저
   내용을 검토합니다.
5. 이 문서의 기준 커밋, 보존 태그, 변경 목록과 계획서의 TODO를 갱신합니다.
   `Cargo.toml`, `Cargo.lock`, `THIRD-PARTY-NOTICES.txt`를 함께 커밋합니다.
