# Nunjari release and documentation tools

Run the commands below in PowerShell from the repository root. Follow the
[repository guidelines](../AGENTS.md) when editing documentation.

## `notices.py` — Generate and verify third-party notices

The script uses `cargo tree` to list dependencies of the Windows x64 executable
and Rune's formula module. It uses `cargo metadata` to locate the source
directories and reads license files and individual copyright notices there.
It also covers the Rust standard library and its dependencies, Rune's Unicode
data, and third-party works bundled with Rune and hayro.

Use Python 3 and the [pinned Rust toolchain](../rust-toolchain.toml). The
script reads the standard library notices from the toolchain's `rust-docs`
component.

Run `python tools/notices.py --check` to verify the current notices without
overwriting them. The check fails if the file is missing or differs from the
generated output.

After changing dependencies or the toolchain, regenerate the notices and
review the diff for changes to packages, copyright notices, and license terms.

```powershell
python tools/notices.py
git diff -- THIRD-PARTY-NOTICES.txt
python tools/notices.py --check
```

Do not edit the [generated notices](../THIRD-PARTY-NOTICES.txt) by hand.
Fix omissions in the generator or its inputs. Update the notices before
building a release because [`src/about.rs`](../src/about.rs) embeds them in
the executable at build time.

### `licenses/` — License texts used by the generator

| File | Purpose |
| --- | --- |
| [`accesskit.txt`](licenses/accesskit.txt) | MIT permission notice for AccessKit code used in Rune's accessibility module, `rune-a11y` |
| [`accesskit-chromium.txt`](licenses/accesskit-chromium.txt) | BSD 3-Clause notice for Chromium code incorporated into `rune-a11y` through AccessKit |
| [`ratex.txt`](licenses/ratex.txt) | MIT notice for the five RaTeX packages in Rune's formula module and a note on the separate license for KaTeX fonts |
| [`wasm-tools.txt`](licenses/wasm-tools.txt) | MIT permission notice for `wasmparser` |
| [`wasmi.txt`](licenses/wasmi.txt) | MIT notice for `wasmi`, `wasmi_collections`, `wasmi_core`, and `wasmi_ir` |

If a package omits the full license text, find it in the upstream repository
for that version. Save it in this directory and register it in `WITHOUT_TEXT`
in `notices.py`. Add works that do not appear in the package list, such as
AccessKit and Chromium, separately in `main()`.

## `check_release_paths.py` — Check the executable for local paths

Run this check with Python 3 on the PC that built the release. Adjust the
path if you used a different build output directory.

```powershell
python tools/check_release_paths.py .\target\release\nunj.exe
```

The script searches the executable for the user's home directory, the
repository root, the Cargo and rustup home directories, and the value of
`CARGO_TARGET_DIR` if set. It checks each path with both forward slashes and
backslashes in UTF-8 and UTF-16LE. Any match fails the check. The check
covers only these paths.

## `screenshot.mjs` — Clean up window borders in README screenshots

Use Node.js and ImageMagick 7 with `magick` on your `PATH`. Replace `diff.png`
and `pdf.png` with the paths to the original captures. Use distinct input
and output paths because the script overwrites the output files.

```powershell
node tools/screenshot.mjs diff.png assets/screenshots/copy-reference-diff.png
node tools/screenshot.mjs pdf.png assets/screenshots/copy-reference-pdf.png
```

The script reads and preserves the PNG dimensions. The border settings assume
Windows 11 at 150% display scaling. The script makes the outer two pixels on
the left and top transparent, along with one pixel on the right and bottom.
It rounds the corners with a 12-pixel radius.

If the capture method or display scaling changes, inspect the edges of the
input image and adjust `left`, `top`, `right`, `bottom`, and `radius` as needed.
Check the result against both light and dark backgrounds.
