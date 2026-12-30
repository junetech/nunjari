# Nunjari에서 쓰는 Rune 포크

Nunjari는 [Rune 원본](https://github.com/anomalyco/rune)의 `dev`를 수정한
[포크](https://github.com/junetech/rune)를 씁니다. 빌드할 때는
[Cargo.toml](../Cargo.toml)의 `rev`에 지정한 커밋을 가져옵니다. 포크의
`nunjari` 브랜치가 바뀌어도 이전 버전을 빌드할 수 있도록 해당 커밋에 보존 태그를
붙입니다.

## 현재 기준

| 구분 | 커밋 또는 태그 |
| --- | --- |
| 원본 기준 커밋 | [`0c0db417a7116d16287d5206efd3328509090cb4`](https://github.com/anomalyco/rune/commit/0c0db417a7116d16287d5206efd3328509090cb4) |
| Nunjari에서 사용하는 커밋 | [`47f7bc9e454aee289c41f1ad80254dcbd00020b8`](https://github.com/junetech/rune/commit/47f7bc9e454aee289c41f1ad80254dcbd00020b8) |
| 포크의 브랜치 | `feat/markdown-details-metadata` |
| 보존 태그 | [`nunjari-47f7bc9e4`](https://github.com/junetech/rune/tree/nunjari-47f7bc9e4) |
| 이전 보존 태그 | [`nunjari-6a0f40005`](https://github.com/junetech/rune/tree/nunjari-6a0f40005), [`nunjari-b80d674ef`](https://github.com/junetech/rune/tree/nunjari-b80d674ef), [`nunjari-0b0737ab1`](https://github.com/junetech/rune/tree/nunjari-0b0737ab1), [`nunjari-fc4f42d7c`](https://github.com/junetech/rune/tree/nunjari-fc4f42d7c), [`nunjari-314f9991f`](https://github.com/junetech/rune/tree/nunjari-314f9991f), [`nunjari-206b7f8c2`](https://github.com/junetech/rune/tree/nunjari-206b7f8c2) |

## 포크에 남겨 둔 변경

원본에 다음 변경을 순서대로 적용했습니다.

| 커밋 | 변경한 이유 | 원본으로 대체하기 전에 확인할 사항 |
| --- | --- | --- |
| [`1d7cd954a`](https://github.com/junetech/rune/commit/1d7cd954a025cbfcb0e53a53b5a521195b89ad9c) | Windows에서 수식 이미지를 CPU 메모리에도 보관해 [반복 요청](https://github.com/anomalyco/rune/issues/12023)을 막습니다. | 서로 다른 수식이 20개인 Markdown 문서와 250개인 문서를 각각 엽니다. 수식을 모두 표시한 뒤 이미지 요청이 멈추고 화면에 빈칸이 없는지 확인합니다. |
| [`17babedb7`](https://github.com/junetech/rune/commit/17babedb7d7f5e33431e9083a15bdd9acf4a6a73) | Windows 보조 창이 받은 닫기 요청을 앱 창에 전달합니다. | 최소화한 창을 다른 프로그램에서 닫았을 때 앱이 종료되고 다시 열면 탭과 읽던 위치가 복원되는지 확인합니다. |
| [`fc4f42d7c`](https://github.com/junetech/rune/commit/fc4f42d7c53a08f51d609e6325749438389eb9cd) | Markdown 표의 열 너비를 계산할 때 줄 나눔 기준을 적용하는지 확인합니다. 테스트만 추가했습니다. | 원본에서도 표의 열 너비를 테스트하면 이 커밋을 뺍니다. |
| [`0b0737ab1`](https://github.com/junetech/rune/commit/0b0737ab1cd52c5a7fcde6d9dc4f9b4e104b08be) | 문서 구조를 유지하면서 HTML 주석을 숨기고 취소선과 번호 목록을 처리합니다. | 아래 첫 세 옵션의 동작과 참조 복사의 줄 번호를 확인합니다. |
| [`b80d674ef`](https://github.com/junetech/rune/commit/b80d674efd92ffa5fd0eea08bdaac3aa8bdf43d4) | 문서를 파싱할 때 각주 번호와 복귀 링크를 연결합니다. | 같은 각주를 여러 번 참조해도 각 링크가 올바른 위치로 돌아가는지 확인합니다. 코드나 표로 끝나는 각주와 작성 중인 표도 검사합니다. |
| [`6a0f40005`](https://github.com/junetech/rune/commit/6a0f400056593edb12737eff4c256d723d1c74bb) | 문서를 블록으로 나눈 뒤 HTML 이미지를 처리해 앞뒤의 글과 원문 위치를 보존합니다. | 테마를 바꾸며 `<picture>`의 이미지가 바뀌는지 확인합니다. 인용문, 목록, 각주, 접이식 구역에서 이미지 뒤의 글과 참조 복사의 줄 번호도 확인합니다. |
| [`47f7bc9e4`](https://github.com/junetech/rune/commit/47f7bc9e454aee289c41f1ad80254dcbd00020b8) | Rune이 파싱한 접이식 구역의 번호, 위치, 제목과 원문 범위를 눈자리에서 읽을 수 있게 합니다. | 문서의 구역 순서를 바꿔도 접힘 상태가 유지되는지, 각주에서 돌아올 때 참조를 가린 구역만 펼쳐지는지 확인합니다. |

### Markdown 옵션

다섯 옵션은 기본으로 꺼져 있습니다. 눈자리에서는 모두 켭니다.

- `hide_html_comments`는 블록의 경계를 정한 뒤 주석을 숨깁니다. 주석으로 나뉜
  두 목록이 합쳐지거나 각주 뒤의 코드가 각주에 들어가면 안 됩니다.
  Rune은 주석을 숨긴 뒤 접이식 구역을 찾습니다. `markdown::html_comments`는
  HTML 블록 하나에 있는 주석의 바이트 범위를 반환합니다. 눈자리는 이제 이
  함수를 직접 호출하지 않습니다.
- `single_tilde`는 `~글~`과 `~~글~~`에 모두 취소선을 긋습니다. 할 일의
  `[~]` 안에 있는 물결표는 취소선의 시작이나 끝으로 해석하지 않습니다.
- `commonmark_list_interrupts`는 문단 중간에서 1로 시작하는 번호 목록만
  허용합니다. 빈 줄 다음에는 다른 번호로도 목록을 시작할 수 있습니다.
- `footnote_links`는 각주 번호를 해당 각주에 연결합니다. 각주 끝에는 참조한
  곳으로 돌아가는 링크를 하나씩 붙입니다. 각주가 코드나 표, 블록 수식 등으로
  끝나면 복귀 링크를 새 문단에 넣습니다.
- `html_images`는 블록의 경계를 정한 뒤 `<img>`와 `<picture>`를 이미지로
  표시합니다. 이미지 뒤의 글이 다른 인용문, 목록, 각주로 옮겨지면 안 됩니다.

### 각주 링크

눈자리에서는 `footnotes`와 `footnote_links`를 함께 켭니다.
`markdown::FootnoteLink::parse`로 링크 주소에서 각주 번호와 참조 순번을
읽습니다. 두 번호는 모두 1부터 셉니다. 예를 들어 첫 번째 각주 뒤의 `↩²`를
누르면 그 각주를 두 번째로 참조한 곳으로 돌아갑니다. Rune이 추가한 복귀
링크는 검색 결과에서 빠지며 원문의 어느 위치에도 대응하지 않습니다.

이미지가 아닌 `![^a]`에서 각주 `a`에 정의가 있으면 `!` 뒤에 각주 번호를
표시합니다. 링크나 이미지 설명, 수식 안의 각주 번호에는 링크를 걸지 않습니다.

Rune은 문서 마지막 줄이 `| 가 | 나 |`이면 구분행이 없어도 표로 표시합니다.
이 줄에 각주 링크가 있으면 구분행을 완성할 때까지 문단으로 표시합니다.
그래야 각주로 이동했다가 같은 참조로 돌아올 수 있습니다.

### 접이식 구역

Rune은 일반 인용문, 알림, `<details>`를 모두 `Block::Quote`로 표현합니다.
눈자리는 이 중 접이식 구역만 `markdown::details_sections`로 읽습니다.
이 함수는 화면을 그릴 때와 같은 파서 캐시를 씁니다. 접힘 상태는 눈자리가
탭마다 따로 관리합니다.

| 필드 | 내용 | 눈자리에서 쓰는 곳 |
| --- | --- | --- |
| `index` | `Markdown::details`의 콜백이 받는 구역 번호 | 구역을 펼치거나 접을 때 |
| `place` | 해당 구역까지의 경로를 나타내는 블록 번호와 목록 항목 번호 | 링크 대상을 가리는 구역을 찾을 때 |
| `summary` | 서식과 자동으로 붙인 각주 번호를 뺀 구역 제목 | 파일이 바뀐 뒤 같은 구역을 찾거나 제목의 각주 참조로 돌아갈 때 |
| `source` | `<details>`부터 `</details>`까지의 UTF-8 바이트 범위 | 제목이 같은 구역을 원문으로 구별할 때 |

번호는 같은 원문을 같은 옵션으로 파싱했을 때만 유효합니다. 표의 칸에 있는
`<details>`처럼 번호를 받고도 화면에 나오지 않는 구역이 있으므로 목록의
순서를 번호로 쓰지 않습니다. 닫는 태그가 없으면 `source`는 구역 안의 마지막
요소에서 끝납니다. 파서가 태그 위치를 정확히 찾지 못하면 해당 HTML 조각
전체를 범위에 포함합니다.

### HTML 이미지

Rune은 `Markdown::images`에 등록한 함수에 `<img>`의 `src`를 넘깁니다.
`<picture>` 안에 `srcset`을 지정한 `<source>`가 있으면 그 대신 내부 주소를
넘깁니다. 눈자리는 `markdown::HtmlPicture::parse`로 이 주소에서 각 후보의
`media`와 `srcset`, 기본 이미지의 `src`를 읽습니다. 그런 다음 테마에 맞는 첫
번째 후보를 고르고 경로를 확인한 뒤 파일을 읽습니다. 맞는 후보가 없으면
기본 이미지를 씁니다.

문서에 직접 쓴 이미지 주소가 내부 주소와 같은 형식이면 Rune은 첫 콜론을
`%3A`로 바꿉니다. 눈자리는 이를 내부 주소로 해석하지 않습니다. 경로를
복원하면 콜론이 들어 있으므로 파일로도 열지 않습니다.

`<p>`, `<div>`, `<a>`처럼 위치나 링크를 지정하는 태그가 이미지를 감싸면 여는
태그와 닫는 태그를 숨깁니다. 두 태그가 서로 다른 인용문, 목록 항목, 표의 칸,
각주에 있으면 숨기지 않습니다. 이미지나 숨긴 태그가 있는 HTML 블록에서는 줄 앞의
들여쓰기를 뺍니다.

문서 끝에 `| 가 <img src="a.png"> | 나 |`만 입력한 상태에서는 구분행을
완성할 때까지 표로 바꾸지 않습니다. 이때 미리 표를 만들면 이미지 앞의 글이
두 번 나타나기 때문입니다.

`details`와 `html_as_text`만 켜면 구역 밖에서 짝이 없는 `</details>`,
`<summary>`, `</summary>`와 같은 줄에 있는 글이 사라질 수 있습니다. 구역
안에서도 태그 옆의 글은 원문 위치를 잃을 수 있습니다. `html_images`를 함께
켜면 이미지가 없는 HTML 블록에서도 글과 줄바꿈, 원문 위치를 유지합니다.

## 원본에서 가져온 변경

- [PR #12861](https://github.com/anomalyco/rune/pull/12861)부터 diff에서
  포인터를 반대쪽으로 옮겨도 처음 누른 쪽의 선택이 유지됩니다. 이 변경이 이전
  포크의 `6ca048873`을 대체합니다. 단, 반대쪽으로 여러 줄을 드래그할 때
  Rune이 다음 프레임을 그리기 전에 모든 입력을 처리하면 첫 줄만 선택합니다.
  마우스 단추를 누른 뒤 한 프레임이라도 그리면 여러 줄을 선택합니다. 갱신할
  때는 합쳐 보기와 나눠 보기에서 포인터를 반대쪽으로 옮겨 봅니다. 화면 밖의
  줄까지 선택해 일반 복사와 참조 복사도 확인합니다.
- [PR #13111](https://github.com/anomalyco/rune/pull/13111)부터 긴 Markdown
  문서에서도 `<details>`를 접고 펼칠 수 있습니다. Rune은 이제 `<summary>`의
  내용을 `<details>`의 첫 문단으로 처리합니다.
- 한글 어절 단위 줄바꿈은
  [PR #12666](https://github.com/anomalyco/rune/pull/12666)의
  `WordBreak::KeepHangul`을 사용합니다. 한자와 인라인 코드 뒤의 조사는
  [PR #12735](https://github.com/anomalyco/rune/pull/12735)의 규칙을 따릅니다.
- [PR #12747](https://github.com/anomalyco/rune/pull/12747)에서 추가한
  `Markdown::word_break`, `CodeView::word_break`, `DiffView::word_break`로
  줄 나눔 기준을 전달합니다. 이 기능이 이전 포크의 `206b7f8c2`를 대체합니다.
  이전 포크는 Markdown 표의 열 너비를 글자 단위로 계산했습니다. 그래서 어절
  단위로 줄을 바꿔도 좁은 열에서는 단어가 한 글자씩 나뉘었습니다. 원본은 열
  너비를 계산할 때도 줄 나눔 기준을 적용합니다. 긴 Markdown 문서, 텍스트 파일,
  diff에서 기준을 바꿨다가 되돌립니다. 화면에 보이던 줄과 스크롤해 새로 나타난
  줄에 모두 적용되는지 확인합니다.
- [PR #12350](https://github.com/anomalyco/rune/pull/12350)에서 두 가상 목록의
  순서가 바뀔 때 쓰는 그리기 캐시를 수정했습니다.
- [PR #12728](https://github.com/anomalyco/rune/pull/12728)에서 입력란에 글자를
  끌어 놓을 때 커서 위치를 계산하는 코드를 수정했습니다.
- BibTeX 구문 강조는 [PR #12028](https://github.com/anomalyco/rune/pull/12028)에
  포함됐습니다. 밝은 테마와 어두운 테마에서 `.bib`와 `.BIB`를 확인합니다.

## Windows의 GPU 렌더링

[PR #12920](https://github.com/anomalyco/rune/pull/12920)부터 Windows에서 GPU로
렌더링하려면 `dx12-backend`를 켜야 합니다. Nunjari는
`default-features = false`로 Rune의 기본 feature를 끕니다. 그래서 `Cargo.toml`에
`dx12-backend`를 명시했습니다.

## 렌더링 최적화의 Cargo feature

[PR #12781](https://github.com/anomalyco/rune/pull/12781)부터 두 최적화를 따로
켤 수 있습니다. `eager-scroll-cull`은 화면 밖 행의 배치를 미루고,
`retained-region`은 바뀐 영역만 다시 만듭니다. `full-runtime`만으로는 둘 다
켜지지 않습니다. Nunjari에서는 `native-file-dialog`에 포함된 `desktop-shell`이
둘 다 켭니다. 원본의 의존 관계가 바뀌어도 두 최적화를 유지하려고
`Cargo.toml`에도 명시했습니다. 실제 빌드에서 켜진 feature는 다음 명령으로
확인합니다.

```powershell
cargo tree --locked -e normal --target x86_64-pc-windows-msvc `
  -f "{p} {f}" -i rune-runtime
```

## 포크와 원본의 테스트 결과

### 접이식 구역 정보 추가 전후

2026-12-31에 i5-7200U에서 `rune-kit-core` 라이브러리 테스트를 실행했습니다.
변경 전(`6a0f40005`)에는 1,944개, 구역 정보 테스트 10개를 추가한 뒤에는
1,954개가 통과했습니다. 다음 세 테스트는 변경 전후에 모두 실패했습니다.

- `streamed_value_appended_during_a_wrap_keeps_the_prefix_on_its_arc`
- `rolled_digits_keep_identical_baseline_at_fractional_scales`
- `large_170k_typing_enter_backspace_paste_undo_and_concurrent_editors`

눈자리에서 구역을 따로 찾던 이전 코드와 `details_sections`를 사용하는 코드의
결과를 비교했습니다. 구역과 각주를 넣어 만든 문서 6,000개와 태그를 무작위로
섞은 문서 6,000개에서 구역의 번호와 순서가 모두 같았습니다. 여기에는 구역이
각각 29,899개와 2,861개 있었습니다.

파일이 바뀐 뒤 어느 구역의 상태를 이어받는지도 비교했습니다. 구역을 추가,
삭제하거나 순서와 내용을 바꾼 문서 3,000쌍에서는 두 구현의 결과가 같았습니다.
무작위로 만든 문서 3,000쌍 중 15쌍에서는 결과가 달랐습니다. 모두 태그가
불완전해 이전 코드와 Rune이 구역 제목이나 원문 범위를 다르게 읽은 경우입니다.

### HTML 이미지 추가 전후

2026-12-31에 Windows 11 PC 두 대에서 `rune-kit-core` 라이브러리 테스트를
실행했습니다. i5-7200U에서는 1,945개가 통과했습니다. 짝이 없는 `</summary>`만
있는 줄에 빈 줄이 남던 문제를 고친 뒤 i9-12900K에서는 `code-editor` 기능을
켜고 한 스레드로 실행해 1,962개가 통과했습니다. 두 PC 모두 HTML 이미지 테스트
14개가 통과했고, 다음 두 테스트는 변경 전후에 모두 실패했습니다.

- `streamed_value_appended_during_a_wrap_keeps_the_prefix_on_its_arc`
- `rolled_digits_keep_identical_baseline_at_fractional_scales`

i5-7200U에서
`large_170k_typing_enter_backspace_paste_undo_and_concurrent_editors`는 변경
전에는 실패했고 이번에는 통과했습니다. i9-12900K의 `rune-kit` Markdown 통합
테스트에서는 `selection_geometry_and_drag_across_soft_break_lines`만
실패했습니다. 변경 전과 같은 위치에서 선택이 끝났습니다.

i5-7200U에서 눈자리와 Rune이 각각 HTML 이미지를 처리한 결과를 비교했습니다.
GFM과 확장 문법 예제 702개(LF와 CRLF), 두 저장소의 Markdown 파일 4,772개에서
블록 구조, 선택한 이미지 파일, 한글의 원문 줄 번호가 같았습니다. 이 가운데
이미지가 있는 문서는 예제 22개와 파일 5개였습니다. 이미지와 접이식 태그를
섞어 무작위로 만든 문서 24,000개에서도 이전에 보이던 한글이 모두 남았습니다.

`html_images`를 끄고 나머지 옵션을 일곱 가지로 조합해 이전 커밋
`b80d674ef`와 비교했습니다. 무작위 문서 20,012개, 위 예제 702개의 LF와 CRLF
사본, Markdown 파일 4,764개에서 블록 구조와 각 글자의 원문 위치가 같았습니다.

### 각주 링크 추가 전후

같은 Windows 11 PC에서 `rune-kit-core`의 라이브러리 테스트를 12개 스레드로
실행했습니다. `0b0737ab1`에서는 1,927개가 통과하고 13개가 실패했습니다.
`b80d674ef`에서는 1,939개가 통과하고 11개가 실패했습니다. 새로 추가한 각주
테스트 10개는 모두 통과했습니다.

두 버전에서 모두 실패한 11개를 한 스레드로 다시 실행했습니다. 두 버전 모두
코드 편집기 테스트 9개는 통과했고 숫자 표시와 표 애니메이션 테스트는
실패했습니다.

### HTML 주석, 취소선, 번호 목록 옵션 추가 전후

같은 Windows 11 PC에서 `rune-kit-core`의 Markdown 테스트를 실행했습니다.
옵션을 추가하기 전(`fc4f42d7c`)에는 589개, 추가한 뒤(`0b0737ab1`)에는
607개가 통과했습니다. 두 버전 모두 표에서 줄을 바꿀 때 글자의 위치를 검사하는
`streamed_value_appended_during_a_wrap_keeps_the_prefix_on_its_arc`만
실패했습니다. 새로 추가한 테스트 18개는 모두 통과했습니다.

### 원본 갱신 직후

2026-12-30에 Windows 11 x64에서 포크 `fc4f42d7c`를 테스트했습니다. 실패한
테스트는 같은 PC에서 원본 `0c0db417a`로 다시 실행하거나 원본 저장소의
[Windows CI](https://github.com/anomalyco/rune/actions/runs/52624455647)
결과와 대조했습니다. CI에서는 기준 커밋 직전의 `a0fe85fd8`을 테스트했습니다.
포크에 남긴 세 커밋 때문에 새로 실패한 테스트는 없었습니다. 수식과 보조 창의
회귀 테스트는 원본에서 실패했고 포크에서 통과했습니다.

| 범위 | 포크에서 통과 | 포크에서 실패 | 원본에서 확인한 결과 |
| --- | --- | --- | --- |
| `rune-kit-core`의 `--lib` 전체 | 1,903 | 6 | 아래 설명 참고 |
| `rune`의 `runtime_scroll_sel_web` 전체 | 1,087 | 3 | CI에서도 3개 모두 실패 |
| `rune`의 `runtime_paint` 전체 | 961 | 7 | 같은 PC에서 7개 모두 실패, CI의 실패 목록에는 없음 |
| `rune`의 `render_core` 중 `prewarm::owner_tests` | 7 | 2 | CI에서도 2개 모두 실패 |
| `rune-window`의 `win32::` | 106 | 1 | 같은 PC에서 실패 |

- `rune-kit-core`에 이전 포크의 diff 회귀 테스트 4개를 추가해 실행했습니다.
  그중 `diff_hover_keeps_multiline_selection_on_the_pressed_side`만
  실패했습니다. PR #12861을 적용한 뒤로는 한 프레임 안에 드래그를 마치면 첫 줄만
  선택하기 때문입니다.
- `rolled_digits_keep_identical_baseline_at_fractional_scales`와
  `streamed_value_appended_during_a_wrap_keeps_the_prefix_on_its_arc`는
  원본에서도 실패했습니다. 같은 PC와 CI에서 모두 확인했습니다.
- `rune-kit-core`에서 실패한 나머지 3개는 코드 편집기 캐시 테스트입니다. 하나씩
  실행하면 통과했습니다.
- `rune-window`의 `wm_windowposchanged_and_create_guard_null_lparam`을
  실행하던 중 접근 위반으로 프로세스가 종료됐습니다. 이 테스트를 빼고 다시
  실행하자 나머지 106개는 모두 통과했습니다.

이전 기준에서 실패한
`fast_clean_own_stops_at_virtual_lists_with_non_monotonic_slots`는 이번에
통과했습니다. 나머지 테스트의 실패 원인은 조사하지 않았습니다. 다음 갱신 때
같은 조건으로 다시 확인합니다.

## 원본 갱신 절차

### Rune 저장소

1. 작업 트리가 깨끗한지 확인합니다. `upstream`은 원본, `origin`은 포크입니다.
   현재 사용하는 커밋은 위 표의 보존 태그로 확인합니다. 원격 브랜치는 검증
   중인 태그보다 이전 커밋을 가리킬 수 있습니다.

   ```powershell
   git fetch upstream dev:refs/remotes/upstream/dev
   git fetch origin dev:refs/remotes/origin/dev nunjari:refs/remotes/origin/nunjari
   git fetch origin tag nunjari-b80d674ef
   git log --oneline 0c0db417a..upstream/dev
   git log --reverse --oneline 0c0db417a..nunjari-b80d674ef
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
   cargo test --locked -p rune-kit-core --features syntax,markdown,mermaid,math --lib -- `
     markdown::dialect_tests markdown::footnote_links_tests markdown::html_images_tests `
     markdown::details_sections_tests
   cargo test --locked -p rune-markdown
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

1. `Cargo.toml`의 일반 의존성과 개발 의존성에서 모든 Rune `rev`를 새 태그가
   가리키는 커밋의 전체 해시로 바꿉니다. 로컬 경로로 검증했다면 Git URL도
   복원합니다. `cargo tree`로 잠금 파일을 갱신하고 다른 의존성의 버전과 체크섬이
   그대로인지 확인합니다.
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
