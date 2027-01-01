# Check Markdown compatibility

Compare Nunjari's preview with the published GitHub Flavored Markdown (GFM)
and CommonMark examples. For generated documents, use cmark-gfm as a reference.
The scripts process documents locally. The default Rust tests need neither
the scripts nor the downloaded examples.

| File | Purpose |
| --- | --- |
| `examples.py` | Reads the published examples as pairs of input and expected HTML |
| `compare.py` | Compares the preview with the expected HTML of the examples |
| `judgements.json` | Explains the differences that no general rule covers |
| `combine.py` | Generates combinations, checks them against cmark-gfm and compares saved verdicts |

The ignored test `write_what_the_preview_shows` in
[`compat_tests.rs`](../../src/markdown/compat_tests.rs) exports two sets of
blocks for each document. One includes Nunjari's preprocessing. The other
uses Rune directly with the same Markdown options.

## Get the examples

Put these files in a new folder outside the repository. Do not commit them.

| Save as | Address | SHA-256 |
| --- | --- | --- |
| `gfm-0.29.html` | <https://github.github.com/gfm/> | `b153d814fdfc8624bb6da7449162c1cd707a637f7d1c1b636eb44b9cf63fa220` |
| `commonmark-0.31.2.json` | <https://spec.commonmark.org/0.31.2/spec.json> | `d431b29d97b6f73e69d547109cf5081578fac931e72afe95639ebe766c1b2a20` |

The GFM URL does not specify a version. The reference page says
`Version 0.29-gfm (2019-04-06)`. Verify both file hashes before comparing.
Run the commands from the repository root with Python 3.10 or later.

```powershell
python -I tools/markdown-compat/examples.py C:\examples
```

The script writes `gfm.json` with 677 examples and `commonmark.json` with 652.
It also writes the Markdown inputs to `gfm.in` and `commonmark.in`. It checks
the full sequence of example IDs for each edition.

## Compare the examples

Run the test that writes the blocks of the preview. Then compare them with the
expected HTML.

```powershell
$env:NUNJARI_COMPAT_IN = "C:\examples\gfm.in"
$env:NUNJARI_COMPAT_OUT = "C:\examples\gfm-new.jsonl"
cargo test --locked write_what_the_preview_shows -- --ignored
python -I tools/markdown-compat/compare.py C:\examples\gfm.json new=C:\examples\gfm-new.jsonl --csv C:\examples\gfm.csv
```

For CommonMark, replace `gfm` with `commonmark` throughout the commands.
To compare two versions, run the exporter in each worktree with the same
inputs and pass both output files as `old=... new=...`. Use a separate
`CARGO_TARGET_DIR` for each worktree to avoid reusing the wrong executable.
The CSV records each example's verdict, classification and any change.

### What a match means

The scripts compare text and reading order, paragraph boundaries, heading
levels, quote nesting, list start numbers and items, code, table cells and
alignment, emphasis, strikethrough, link destinations, and image alt text,
titles and URLs.

- A match means the compared structures agree after normalization.
- Runs of spaces and tabs collapse outside code. Code retains whitespace.
- Percent escapes in addresses are decoded on both sides.
- Two nested styles of the same kind count as one.
- Empty cells at the end of a row count even though Rune leaves them out.
- The exporter omits link titles, code languages, checkbox states and list
  tightness. The CSV flags link titles and code languages as unchecked.
  Run `cargo test --locked task_examples_show_their_boxes` to verify the
  checkboxes in GFM examples 279 and 280 before relying on their verdicts.

Each mismatch has a classification.

| Class | Meaning |
| --- | --- |
| `intended: ...` | A documented rule of the preview explains the whole difference |
| `unsupported: ...` | Rune documents that it does not support the syntax |
| `app or Rune error: ...` | The preview must change |
| `not explained` | No rule or recorded judgement explains the difference |

The script checks for raw HTML shown as text, images rendered as blocks and
bare email addresses left unlinked. For other cases, `judgements.json` maps
example IDs and fingerprints of the rendered blocks to reviewed verdicts.

Report GFM and CommonMark separately. For example, the preview supports GFM
tables and extended autolinks, which CommonMark does not define.

## Compare combinations

`combine.py` generates four sets of documents. Each Hangul syllable appears
once per document so the script can track its position and container.

| Set | Documents |
| --- | --- |
| `short` | All pairs of 35 blocks in 6 containers, and all triples of 14 blocks |
| `math` | Formulas with both delimiters or one of them, next to other blocks |
| `tildes` | Lines with one or two tildes between words and spaces |
| `long` | Random documents. A seed and a count select them |

```powershell
python -I tools/markdown-compat/combine.py make short C:\examples\short.in
$env:NUNJARI_COMPAT_IN = "C:\examples\short.in"
$env:NUNJARI_COMPAT_OUT = "C:\examples\short-new.jsonl"
$env:NUNJARI_COMPAT_PLACES = "1"
cargo test --locked write_what_the_preview_shows -- --ignored
uv run --no-project --with cmarkgfm==2025.10.22 python -I tools/markdown-compat/combine.py check C:\examples\short.in new=C:\examples\short-new.jsonl
```

The pinned `cmarkgfm` package includes cmark-gfm 0.29.0.gfm.13. Its HTML
matched 645 of the 677 published GFM examples in the initial comparison.

The script adapts cmark-gfm output to the preview's rules for comments,
images, `<details>`, unsupported HTML and math. Because cmark-gfm has no math
syntax, the comparison models Rune's documented rules. It does not check
the appearance of formulas on GitHub.

The output reports panics separately. The combination check can join adjacent
paragraphs at the same container path when comparing text. It cannot verify
every paragraph boundary. `some spaces are unchecked` flags cases where list
spacing remains ambiguous. Set `NUNJARI_COMPAT_PLACES` before exporting to
check source lines for selectable Hangul markers.

In `long`, an HTML block can include the next block. The script does not model
every such case. Inspect the source before attributing the difference to Rune.

### Compare two sets of saved results

Pass the same ordered input to both versions. Use `check` with both JSONL
files to produce `.found.json` files. Then compare them without running either
parser again.

```powershell
python -I tools/markdown-compat/combine.py changes C:\examples\short.names C:\examples\short-old.found.json C:\examples\short-new.found.json C:\examples\changes.csv
```

The CSV lists each zero-based document ID and both verdicts with reasons.
Count `mismatch -> match` as an improvement and `match -> mismatch` as a
regression. Report transitions involving `unknown` separately. An unknown
verdict means either a panic or unchecked spacing. The CSV distinguishes them.

To reproduce the long inputs, use `make long` with the output path followed
by a seed and count. The original run used 1,500 documents per seed with
seeds `20261231`, `1`, `2` and `3`.

### Known differences

The names below describe likely causes inferred from the input combinations.
The last two columns count the mismatches in `short`, `math` and `tildes`
with Rune `47f7bc9e4` and with Rune `d84548ad4`.

The following differences remain.

| Name | Short example | Preview | `47f7bc9e4` | `d84548ad4` |
| --- | --- | --- | --- | --- |
| HTML line after a paragraph in a container | `- a`, then `<img ...>` | The image stays in the item, as the CommonMark text says, but cmark-gfm ends the item | 632 | 632 |
| footnote in a quote after a blank line | `> [^a]: b`, `>`, `>     c` | `c` stays in the footnote. cmark-gfm ends the footnote only in a quote | 197 | 197 |
| code right after a footnote label | `[^a]:`, then five spaces and text | Code instead of a paragraph | 71 | 71 |
| formula on a line without the mark of the quote | `> a`, then `$$` lines | The formula stays text | 136 | 136 |
| formula after a formula in a tight item | `$$` lines, then `$$a$$` | Display math, as outside a list. The script expects inline math here | 8 | 8 |
| tildes of another length in between | `~a~~ ~~b~` | The middle is struck through | 10 | 10 |

Rune `d84548ad4` fixes the cases below. The third column describes the
preview with Rune `47f7bc9e4`.

| Name | Short example | Earlier preview | `47f7bc9e4` | `d84548ad4` |
| --- | --- | --- | --- | --- |
| number after a paragraph in a container | `> a`, then `2. b` | The number stayed in the quote, but cmark-gfm starts a list. After a second definition of a footnote, the text was not shown | 253 | 0 |
| block right after a table | A table, then `<img ...>` or four spaces | The line became a row | 225 | 8 |
| formula after code or a comment in a tight item | `- <!-- a -->`, then `$$` lines | The formula stayed text | 32 | 0 |
| formula in a footnote | `$$` lines in a footnote | The formula kept its indent. Right after a line of text, it stayed text | 207 | 0 |

In the eight remaining cases labeled `block right after a table`, neither
parser finds a table. The apparent table continues a paragraph, and the
parsers disagree about where the following HTML line belongs.

The default test run includes the tests for the fixed differences. It skips
three known failures involving mixed tilde lengths, an image inside an
image description and a line feed written as a character reference.
See [#25](https://github.com/junetech/nunjari/issues/25) for these cases
and the empty heading example.
Run the following command to reproduce them.

```powershell
cargo test --locked compat_tests::known:: -- --ignored
```

### Follow-up checks for 0.2.0

The
[comparison results](../../vault/rune-fork.md#표-블록-수식-메일-링크-처리-추가-전후)
use the same Rune revision as Nunjari 0.2.0. The counts above describe complete
documents. A different sequence of edits can change the preview even when the
final source is identical.

- [#23](https://github.com/junetech/nunjari/issues/23) compares opening a
  complete document with appending the end of an equation and saving.
- [#24](https://github.com/junetech/nunjari/issues/24) checks whether images
  and text survive after footnote definitions and other blocks.
- [#26](https://github.com/junetech/nunjari/issues/26) covers inline math
  with backticks. Check both the preview and the original source ranges.
- [#27](https://github.com/junetech/nunjari/issues/27) tracks the final
  comparison, including performance, memory use, and idle activity.
