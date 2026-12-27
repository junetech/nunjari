# Nunjari에서 쓰는 Rune 포크

Nunjari는 [Rune 원본](https://github.com/anomalyco/rune)의 `dev`에 필요한 변경을
추가한 [포크](https://github.com/junetech/rune)를 사용합니다. 빌드할 때는
[Cargo.toml](../Cargo.toml)의 `rev`에 지정한 커밋을 가져옵니다. 포크의
`nunjari` 브랜치를 옮겨도 기존 빌드에 필요한 커밋은 보존 태그로 남겨 둡니다.

## 현재 기준

| 구분 | 커밋 또는 태그 |
| --- | --- |
| 원본 기준 커밋 | [`b6ce000ee0dfe1c1de3c7ab8ea1ed5419e298621`](https://github.com/anomalyco/rune/commit/b6ce000ee0dfe1c1de3c7ab8ea1ed5419e298621) |
| Nunjari에서 사용하는 커밋 | [`206b7f8c2072c7df2d32daa0f28f6bf197ccc0e4`](https://github.com/junetech/rune/commit/206b7f8c2072c7df2d32daa0f28f6bf197ccc0e4) |
| 보존 태그 | [`nunjari-206b7f8c2`](https://github.com/junetech/rune/tree/nunjari-206b7f8c2) |

## 포크에 남겨 둔 변경

아래 네 커밋을 위에서부터 차례로 적용했습니다.

| 커밋 | 변경한 이유 | 원본으로 대체하기 전에 확인할 사항 |
| --- | --- | --- |
| [`c4858c8a9`](https://github.com/junetech/rune/commit/c4858c8a9467f02aff684e821e8d9cd3a6118fcd) | Windows에서 수식 이미지를 CPU 메모리에도 보관해 [반복 요청](https://github.com/anomalyco/rune/issues/12023)을 막습니다. | 서로 다른 수식 20개와 250개가 있는 Markdown을 각각 띄웁니다. 수식 표시가 끝나면 이미지 재요청이 멈추고 화면에 빈칸이 없는지 확인합니다. |
| [`a7541e676`](https://github.com/junetech/rune/commit/a7541e67603ca8bd25c89a63b021d948b1a6048f) | Windows 보조 창이 받은 닫기 요청을 앱 창에 전달합니다. | 최소화한 창을 다른 프로그램에서 닫았을 때 앱이 종료되고 다시 열면 탭과 읽던 위치가 복원되는지 확인합니다. |
| [`7ce994a9e`](https://github.com/junetech/rune/commit/7ce994a9e599404ac91070f1566915fe27753656) | diff에서 마우스 단추를 누른 쪽을 기준으로 텍스트를 선택합니다. | 합쳐 보기와 나눠 보기에서 포인터를 반대쪽으로 옮겨도 선택이 유지되는지 확인합니다. 화면 밖의 줄까지 선택해 일반 복사와 참조 복사를 모두 확인합니다. |
| [`206b7f8c2`](https://github.com/junetech/rune/commit/206b7f8c2072c7df2d32daa0f28f6bf197ccc0e4) | [한글 줄 나눔 기준](https://github.com/anomalyco/rune/issues/12741)을 `CodeView`, `DiffView`, `MarkdownStyle`에서 지정할 수 있게 합니다. | 긴 Markdown 문서, 텍스트 파일, diff를 열고 줄 나눔 기준을 글자에서 어절로 바꿨다가 되돌립니다. 이미 보이는 줄과 스크롤해서 새로 표시한 줄에 모두 적용되는지 확인합니다. |

## 원본에서 가져온 변경

- 한글 어절 단위 줄바꿈은
  [PR #12666](https://github.com/anomalyco/rune/pull/12666)의
  `WordBreak::KeepHangul`을 사용합니다. 한자와 인라인 코드 뒤의 조사는
  [PR #12735](https://github.com/anomalyco/rune/pull/12735)의 규칙을 따릅니다.
  포크에서는 각 뷰어에 이 설정을 전달하고 설정이 바뀌면 줄을 다시 배치합니다.
- 두 가상 목록의 순서가 바뀔 때 쓰는 그리기 캐시는
  [PR #12350](https://github.com/anomalyco/rune/pull/12350)의 수정을 사용합니다.
- 입력란에 글자를 끌어 놓을 때 커서 위치를 계산하는 코드는
  [PR #12728](https://github.com/anomalyco/rune/pull/12728)의 수정을 사용합니다.
- BibTeX 구문 강조는 [PR #12028](https://github.com/anomalyco/rune/pull/12028)에
  포함됐습니다. 밝은 테마와 어두운 테마에서 `.bib`와 `.BIB`를 확인합니다.

## 원본에서도 재현된 테스트 실패

2026-12-27에 Windows 11 x64에서 원본 `b6ce000ee`와 위 네 변경을 적용한
빌드를 비교했습니다. 두 빌드에서 다음 네 테스트가 실패했습니다. 다음 갱신 때
같은 조건으로 다시 확인합니다.

| 테스트 | 확인한 결과 |
| --- | --- |
| `fast_clean_own_stops_at_virtual_lists_with_non_monotonic_slots` | 가상 목록을 추가하고 글자를 바꾼 뒤 그리기 캐시의 최적화 경로를 사용한다는 검사가 실패했습니다. |
| `wm_windowposchanged_and_create_guard_null_lparam` | 합성한 Win32 메시지를 보내는 테스트 도중 접근 위반으로 프로세스가 종료됐습니다. 이 테스트를 빼고 실행한 나머지 Win32 테스트 106개는 통과했습니다. |
| `live_gpu_warm_prepare_latches_terminal_on_validation_without_marking_shared_gpu_lost`, `warm_prepare_validation_error_latches_without_panicking_and_does_not_park` | GPU 버퍼의 용도를 비워 두면 오류가 기록돼야 하는데, 첫 테스트에서는 오류를 확인하지 못했고 두 번째 테스트에서는 대기 시간을 초과했습니다. |

## 원본 갱신 절차

### Rune 저장소

1. 작업 트리가 깨끗한지 확인합니다. `upstream`은 원본, `origin`은 포크입니다.
   현재 사용하는 커밋은 위 표의 보존 태그로 확인합니다. 원격 브랜치는 검증
   중인 태그보다 이전 커밋을 가리킬 수 있습니다.

   ```powershell
   git fetch upstream dev:refs/remotes/upstream/dev
   git fetch origin dev:refs/remotes/origin/dev nunjari:refs/remotes/origin/nunjari
   git fetch origin tag nunjari-206b7f8c2
   git log --oneline b6ce000ee..upstream/dev
   git log --reverse --oneline b6ce000ee..nunjari-206b7f8c2
   ```

2. `upstream/dev`에서 임시 브랜치를 만듭니다. 원본에서 해결된 변경은 위 표의
   조건으로 검증하고, 필요한 커밋만 순서대로 `git cherry-pick`으로 적용합니다.
   수정과 회귀 테스트가 같은 커밋에 있으면 테스트만 먼저 적용해 원본을
   확인합니다.
3. 관련 테스트를 실행합니다. 실패한 항목은 같은 원본 커밋을 별도 폴더에
   준비해 다시 실행합니다. 각 빌드의 `CARGO_TARGET_DIR`을 다르게 지정합니다.

   ```powershell
   cargo test --locked -p rune-unicode --test ucd_conformance
   cargo test --locked -p rune-window --features windows --lib wm_close_on_helper_window
   cargo test --locked -p rune-el --lib text_spec::storage
   cargo test --locked -p rune-kit-core --features math,code-editor --lib -- `
     diff:: math:: inline_code_and_hanja syntax_session_for_path_highlights_bib `
     cached_digest_populates_clones_and_invalidates_on_builders code_editor::source_tests
   cargo test --locked -p rune-kit --test integration diff::
   cargo test --locked -p rune --test runtime_scroll_sel_web selection::
   cargo test --locked -p rune --test runtime_paint keep::scan::clean_spans_tests
   cargo test --locked -p rune --test render_core -- prewarm::owner_tests --test-threads=1
   cargo test --locked -p rune-window --features windows --lib -- win32:: --test-threads=1
   ```

4. 검증한 커밋에 보존 태그를 붙이고 포크에 먼저 푸시합니다. 태그 이름은
   `nunjari-` 뒤에 커밋 해시의 앞 아홉 자를 붙입니다. 이미 푸시한 태그는
   옮기거나 지우지 않습니다. 두 저장소의 `dev`에는 강제 푸시하지 않습니다.

   ```powershell
   $tag = "nunjari-$(git rev-parse --short=9 HEAD)"
   git tag -a $tag -m "Preserve the Rune revision for Nunjari"
   git push origin "refs/tags/$tag"
   ```

### Nunjari 저장소

1. `Cargo.toml`에서 일반 의존성과 개발 의존성의 Rune `rev` 여섯 곳을 새 태그가
   가리키는 커밋의 전체 해시로 바꿉니다. 로컬 경로로 검증했다면 Git URL도
   복원합니다. `cargo tree`로 잠금 파일을 갱신하고 다른 의존성의 버전과
   체크섬이 그대로인지 확인합니다.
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
