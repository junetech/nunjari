# Nunjari에서 쓰는 Rune 포크

Nunjari는 [Rune 원본](https://github.com/anomalyco/rune)의 `dev`에 필요한 변경을
추가한 [포크](https://github.com/junetech/rune)를 사용합니다. 빌드할 때는
[Cargo.toml](../Cargo.toml)의 `rev`에 지정한 커밋을 가져옵니다. 포크의
`nunjari` 브랜치를 옮겨도 기존 빌드에 필요한 커밋은 보존 태그로 남겨 둡니다.

## 현재 기준

| 구분 | 커밋 또는 태그 |
| --- | --- |
| 원본 기준 커밋 | [`46d482a99c575cacd11a435662526dd2b35d618f`](https://github.com/anomalyco/rune/commit/46d482a99c575cacd11a435662526dd2b35d618f) |
| Nunjari에서 사용하는 커밋 | [`314f9991fd1dfb5cb5f97343d990bfb1ab3cab70`](https://github.com/junetech/rune/commit/314f9991fd1dfb5cb5f97343d990bfb1ab3cab70) |
| 포크의 브랜치 | `refresh/nunjari-46d482a99` |
| 보존 태그 | [`nunjari-314f9991f`](https://github.com/junetech/rune/tree/nunjari-314f9991f) |
| 이전 보존 태그 | [`nunjari-206b7f8c2`](https://github.com/junetech/rune/tree/nunjari-206b7f8c2) |

## 포크에 남겨 둔 변경

아래 네 커밋을 위에서부터 차례로 적용했습니다. 앞의 세 커밋은 이전 포크의
변경을 그대로 옮긴 것입니다.

| 커밋 | 변경한 이유 | 원본으로 대체하기 전에 확인할 사항 |
| --- | --- | --- |
| [`a4f625f1b`](https://github.com/junetech/rune/commit/a4f625f1be3d26841a22456beb5e391595a4e0ed) | Windows에서 수식 이미지를 CPU 메모리에도 보관해 [반복 요청](https://github.com/anomalyco/rune/issues/12023)을 막습니다. | 서로 다른 수식 20개와 250개가 있는 Markdown을 각각 띄웁니다. 수식 표시가 끝나면 이미지 재요청이 멈추고 화면에 빈칸이 없는지 확인합니다. |
| [`49eb94846`](https://github.com/junetech/rune/commit/49eb9484660c2a1179d492fd8d2aca7b36a01520) | Windows 보조 창이 받은 닫기 요청을 앱 창에 전달합니다. | 최소화한 창을 다른 프로그램에서 닫았을 때 앱이 종료되고 다시 열면 탭과 읽던 위치가 복원되는지 확인합니다. |
| [`6ca048873`](https://github.com/junetech/rune/commit/6ca048873d475742eedd716467ff0c9609b233b5) | diff에서 마우스 단추를 누른 쪽을 기준으로 텍스트를 선택합니다. | 합쳐 보기와 나눠 보기에서 포인터를 반대쪽으로 옮겨도 선택이 유지되는지 확인합니다. 화면 밖의 줄까지 선택해 일반 복사와 참조 복사를 모두 확인합니다. |
| [`314f9991f`](https://github.com/junetech/rune/commit/314f9991fd1dfb5cb5f97343d990bfb1ab3cab70) | Markdown 표의 열 너비가 줄 나눔 기준을 따르는지 확인하는 테스트입니다. 제품 코드는 바꾸지 않습니다. | 원본의 테스트가 표의 열 너비도 확인하면 뺍니다. |

## 원본에서 가져온 변경

- 한글 어절 단위 줄바꿈은
  [PR #12666](https://github.com/anomalyco/rune/pull/12666)의
  `WordBreak::KeepHangul`을 사용합니다. 한자와 인라인 코드 뒤의 조사는
  [PR #12735](https://github.com/anomalyco/rune/pull/12735)의 규칙을 따릅니다.
- 줄 나눔 기준은 [PR #12747](https://github.com/anomalyco/rune/pull/12747)에서
  추가된 `Markdown::word_break`, `CodeView::word_break`,
  `DiffView::word_break`로 전달합니다. 이전 포크의 `206b7f8c2`는 이 기능으로
  대체했습니다. 이전 포크에서는 Markdown 표의 열 너비를 글자 단위로 계산해,
  어절 모드의 좁은 열에서 단어가 한 글자씩 나뉘었습니다. 원본은 열 너비를
  계산할 때도 줄 나눔 기준을 적용합니다. 긴 Markdown 문서, 텍스트 파일,
  diff에서 기준을 바꿨다가 되돌려 이미 보이는 줄과 스크롤해서 새로 표시한 줄에
  모두 적용되는지 확인합니다.
- 두 가상 목록의 순서가 바뀔 때 쓰는 그리기 캐시는
  [PR #12350](https://github.com/anomalyco/rune/pull/12350)의 수정을 사용합니다.
- 입력란에 글자를 끌어 놓을 때 커서 위치를 계산하는 코드는
  [PR #12728](https://github.com/anomalyco/rune/pull/12728)의 수정을 사용합니다.
- BibTeX 구문 강조는 [PR #12028](https://github.com/anomalyco/rune/pull/12028)에
  포함됐습니다. 밝은 테마와 어두운 테마에서 `.bib`와 `.BIB`를 확인합니다.

## 렌더링 최적화의 Cargo feature

[PR #12781](https://github.com/anomalyco/rune/pull/12781)부터 화면 밖 행의
배치를 미루는 최적화와 바뀐 영역만 다시 만드는 최적화가 각각
`eager-scroll-cull`과 `retained-region` feature로 나뉘었습니다. `full-runtime`은
둘을 켜지 않습니다. Nunjari에서는 `native-file-dialog`에 포함된
`desktop-shell`이 둘을 켭니다. 원본에서 이 관계가 바뀌어도 최적화가 유지되도록
`Cargo.toml`에도 두 feature를 적었습니다. 실제 빌드에서 켜진 feature는 다음
명령으로 확인합니다.

```powershell
cargo tree --locked -e normal --target x86_64-pc-windows-msvc `
  -f "{p} {f}" -i rune-runtime
```

## 원본에서도 재현된 테스트 실패

2026-12-28에 Windows 11 x64에서 원본 `46d482a99`와 포크 `314f9991f`를
비교했습니다. 원본에는 포크의 회귀 테스트만 추가했습니다. 포크에서만 실패한
테스트는 없었습니다. 회귀 테스트 가운데 수식 1개, 보조 창 1개, diff 4개는
원본에서 실패하고 포크에서 통과했습니다. 표의 열 너비 테스트 2개는 두 빌드에서
모두 통과했습니다.

아래 갱신 절차의 검사에서는 다음 네 테스트가 두 빌드에서 모두 실패했습니다.
이전 기준인 `b6ce000ee`에서도 실패한 테스트입니다. 다음 갱신 때 같은 조건으로
다시 확인합니다.

| 테스트 | 확인한 결과 |
| --- | --- |
| `fast_clean_own_stops_at_virtual_lists_with_non_monotonic_slots` | 가상 목록을 추가하고 글자를 바꾼 뒤 그리기 캐시의 최적화 경로를 사용한다는 검사가 실패했습니다. |
| `wm_windowposchanged_and_create_guard_null_lparam` | 합성한 Win32 메시지를 보내는 테스트 도중 접근 위반으로 프로세스가 종료됐습니다. 이 테스트를 빼면 포크에서는 나머지 Win32 테스트 106개가 통과했습니다. |
| `live_gpu_warm_prepare_latches_terminal_on_validation_without_marking_shared_gpu_lost`, `warm_prepare_validation_error_latches_without_panicking_and_does_not_park` | GPU 버퍼의 용도를 비워 두면 오류가 기록돼야 하는데, 첫 테스트에서는 오류를 확인하지 못했고 두 번째 테스트에서는 대기 시간을 초과했습니다. |

검사 범위를 테스트 파일 전체로 넓히면 다음 실패도 두 빌드에서 똑같이
나타났습니다. 위의 가상 목록 테스트는 `runtime_paint`의 수에 포함됩니다.

| 범위 | 포크에서 통과 | 두 빌드에서 실패 |
| --- | --- | --- |
| `rune-kit-core`의 `--lib` 전체 | 1,833 | 7 |
| `rune`의 `runtime_scroll_sel_web` 전체 | 1,039 | 8 |
| `rune`의 `runtime_paint` 전체 | 917 | 24 |

이 39개와 GPU 준비 단계의 테스트 2개 가운데 38개는 원본 저장소의
[Windows CI](https://github.com/anomalyco/rune/actions/runs/52120573774)에서도
실패했습니다. 이 CI는 새 기준보다 앞선 원본 커밋 `9041fe224`를 검사했습니다.
나머지 3개는 `rune-kit-core`의 코드 편집기 캐시 테스트이고, 하나씩 실행하면
통과했습니다. 각 실패의 원인은 조사하지 않았습니다.

## 원본 갱신 절차

### Rune 저장소

1. 작업 트리가 깨끗한지 확인합니다. `upstream`은 원본, `origin`은 포크입니다.
   현재 사용하는 커밋은 위 표의 보존 태그로 확인합니다. 원격 브랜치는 검증
   중인 태그보다 이전 커밋을 가리킬 수 있습니다.

   ```powershell
   git fetch upstream dev:refs/remotes/upstream/dev
   git fetch origin dev:refs/remotes/origin/dev nunjari:refs/remotes/origin/nunjari
   git fetch origin tag nunjari-314f9991f
   git log --oneline 46d482a99..upstream/dev
   git log --reverse --oneline 46d482a99..nunjari-314f9991f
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
     cached_digest_populates_clones_and_invalidates_on_builders code_editor::source_tests `
     word_break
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
