# Nunjari release and documentation tools

Run the commands below in PowerShell from the repository root. Follow the
[repository guidelines](../AGENTS.md) when editing documentation.

## `notices.py` — Generate and verify third-party notices

The script lists dependencies of the Windows x64 executable and Rune's formula
module with `cargo tree`. It uses `cargo metadata` to find each dependency's
source files, licenses, and copyright notices.
It also covers the Rust standard library and its dependencies, Rune's Unicode
data, and third-party works bundled with Rune and hayro.

Use Python 3 and the [pinned Rust toolchain](../rust-toolchain.toml). The
toolchain's `rust-docs` component supplies the standard library notices.

Run `python tools/notices.py --check` to compare the notices with the generated
output. The command leaves the file intact and fails if it is missing or
differs.

After changing dependencies or the toolchain, regenerate the notices and
review the diff for changes to packages, copyright notices, and license terms.

```powershell
python tools/notices.py
git diff -- THIRD-PARTY-NOTICES.txt
python tools/notices.py --check
```

Do not edit the [generated notices](../THIRD-PARTY-NOTICES.txt) by hand.
Fix omissions in the generator or its inputs. Update the notices before each
release build. [`src/about.rs`](../src/about.rs) embeds them in the executable.

### `licenses/` — License texts used by the generator

| File | Purpose |
| --- | --- |
| [`accesskit.txt`](licenses/accesskit.txt) | MIT permission notice for AccessKit code used in Rune's accessibility module, `rune-a11y` |
| [`accesskit-chromium.txt`](licenses/accesskit-chromium.txt) | BSD 3-Clause notice for Chromium code incorporated into `rune-a11y` through AccessKit |
| [`ratex.txt`](licenses/ratex.txt) | MIT notice for the five RaTeX packages in Rune's formula module and a note on the separate license for KaTeX fonts |
| [`wasm-tools.txt`](licenses/wasm-tools.txt) | MIT permission notice for `wasmparser` |
| [`wasmi.txt`](licenses/wasmi.txt) | MIT notice for `wasmi`, `wasmi_collections`, `wasmi_core`, and `wasmi_ir` |

If a package lacks the full license, get it from the matching upstream version.
Save it here and add an entry to `WITHOUT_TEXT` in `notices.py`. For works
outside the package list, such as AccessKit and Chromium, add entries in
`main()`.

## `check_release_paths.py` — Check the executable for local paths

On the build PC, run this command with Python 3. If you used a different
output directory, adjust the path.

```powershell
python tools/check_release_paths.py .\target\release\nunj.exe
```

The script searches the executable for the repository root and the home
directories of the user, Cargo, and rustup. If set, `CARGO_TARGET_DIR` is
also on the list. The script tests only these paths, in UTF-8 and UTF-16LE,
with both forward slashes and backslashes. Any match fails the check.

## `markdown-compat/` — Check Markdown compatibility

After changing the Markdown preview or updating Rune, compare the preview
with the GFM and CommonMark examples and with cmark-gfm. The
[README](markdown-compat/README.md) lists commands, source hashes and known
differences. Use `combine.py changes` to compare saved verdicts.

Keep the downloaded examples and the results outside the repository.

## `capture-gallery.mjs` — Compare headless screenshots

[Capture the screenshots](../AGENTS.md#창을-띄우지-않고-화면-캡처하기).
Then run `node tools/capture-gallery.mjs`. The script uses the folder you
pass as the first argument. If you omit it, the script uses `NUNJARI_SHOTS`
or defaults to `target/captures`.

Open `index.html` in that folder to compare matching PNGs from `dark` and
`light`. If the source PNGs are available, the script uses ImageMagick 7 and
Segoe UI to recreate both comparison images for the README. It also crops
`visibility-menu.png` to show the file and both menu levels in
[File visibility](../docs/file-visibility.md). Check the crops after any
layout change. Use a new output folder to avoid mixing captures from
different runs. The script leaves the images in the capture folder.

## `screenshot.mjs` — Clean up window borders in README screenshots

Use Node.js and ImageMagick 7 with `magick` on your `PATH`. Replace `diff.png`
and `pdf.png` with the paths to the original captures. Use different paths for
input and output. The script overwrites the output files.

```powershell
node tools/screenshot.mjs diff.png assets/screenshots/copy-reference-diff.png
node tools/screenshot.mjs pdf.png assets/screenshots/copy-reference-pdf.png
```

The script preserves the PNG dimensions and assumes Windows 11 at 150% scaling.
It makes the top two rows and left two columns of pixels transparent, along with
the bottom row and right column. It rounds the corners to a 12-pixel radius.

If the capture method or display scaling changes, inspect the edges of the
input image and adjust `left`, `top`, `right`, `bottom`, and `radius` as needed.
Check the result against both light and dark backgrounds.
