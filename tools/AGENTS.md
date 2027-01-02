# Nunjari release and documentation tools

Run the commands below in PowerShell from the repository root. Follow the
[repository guidelines](../AGENTS.md) when editing documentation.

## `release.py` — Prepare and verify a Windows release

Follow the [release procedure](../vault/releasing.md). You'll need Python
3.11 or later, Git, the pinned Rust toolchain, PowerShell 7 and the x64
MSVC build tools. Put `dumpbin.exe` on `PATH` or let the tool
find it through Visual Studio's `vswhere.exe`. After the merge, the tool
uses the GitHub CLI to look up the latest release. Fetch the tags first.

```powershell
git fetch origin --tags
python tools/release.py deps
python tools/release.py check --pre-merge
```

`deps` compares the working copy with the nearest reachable version tag.
To compare against a specific tag, pass `--since v0.1.0`, for example.
Cargo may download packages for both versions. Use `--output PATH` to
save the list of locked dependencies to a new file. Only packages used
in the Windows build have a `features` field. It combines features enabled
for the host and target and excludes those enabled only for tests. Review
changes to sources, features and licenses alongside the notices.

After merging the version PR, update `main` and check that the working
tree is clean. In PowerShell 7, `&&` stops the sequence if a command fails.

```powershell
python tools/release.py build && python tools/release.py verify && python tools/release.py status
```

- `build` runs the same checks as `check`, then runs Cargo with
  `--release --locked` for Windows x64. Pass `--checks PATH` to save a copy
  of the PR's Markdown test report. The tool neither interprets the report
  nor runs the app's tests.
- `verify` runs `nunj.exe --version`, so use it only on trusted builds.
  It checks the license and notices in `inputs/` against the recorded
  commit, allowing for differences in line endings. Both files must also
  appear byte for byte in the executable. It then prepares the four files
  in `assets/` or verifies the existing files without replacing them.
- `status` checks the saved hashes without running the executable.

All three commands accept `--root PATH` (default `~/nunjari-releases`).
Each candidate has its own folder. Keep the release cache separate from
development builds. If a build fails, read `build.log`. Use `build --new`
to create another candidate. Pass `--candidate PATH` to `verify` and
`status` to select a different commit or choose among multiple candidates.
Keep logs and reports private.

### Measure idle power

Run `python tools/release.py power --prepare` on the build PC after
`verify`. Copy the entire `power/` folder to the measurement PC and compare
the SHA-256 of `protocol.json` with the value printed by the command.
Use the signed-in user's local console with the display on. Close Nunjari
and Task Manager and wait for any builds to finish. Run these commands
from the copied folder.

```powershell
pwsh -NoProfile -File ./measure.ps1 -CheckOnly
pwsh -NoProfile -File ./measure.ps1
```

The first command checks the kit, session and CPU package counter without
starting Nunjari. It shows how long the PC has been running and how long
this session has been idle. It also estimates when you last used the
keyboard or mouse and samples system CPU usage for two seconds. Wait for
background activity to subside before measuring. The Windows input timer
wraps every 49.7 days, so longer idle periods can appear shorter.

The second command takes about 25 minutes. Leave the PC untouched and avoid
remote activity. The script uses separate settings and session folders and
closes only the processes it starts. It requires PowerShell 7, an interactive
Windows desktop and the `RAPL_Package0_PKG` counter.

### Import measurements and recover interrupted transfers

Copy `measurement.json` and `raw.csv` from each attempt to a separate
folder on the build PC. Import the attempts in order.

```powershell
python tools/release.py power --import ./attempt-000001/measurement.json
python tools/release.py status
```

The measurement PC numbers each attempt and records the hash of every
earlier `measurement.json`. The build PC checks the sequence, the kit and
the CSV before saving each attempt in `power-history/`. It keeps failed
measurements too. The JSON report stores power in watts as exact fractions.
The console rounds the values to three decimal places.

`power --import` exits with code 0 only for a `pass`. A successful
`status` command can still report `fail`. Check the verdict and any
pending transfers before uploading.

If a file is missing or incomplete, copy the pair again from the same
attempt on the measurement PC. If a later attempt arrived first, import
the missing attempts in order, then retry the later one. The tool uses
the hashes of earlier attempts to tell measurement sequences apart.
A `pending-*` marker blocks uploads until the missing attempt arrives,
even if the last imported result was `pass`. If the JSON is unreadable,
reimporting the previous result cannot clear the warning. Leave the
markers in place.

The top-level `power-result.json` is a copy of the latest saved report.
If the import stopped while saving this copy, repeat the same command.
You can also import `measurement.json` from the latest attempt folder
under `power-history/`. The tool rechecks the history and restores the
copy only if it is missing or still contains the preceding report.
Retrying an import never adds a duplicate attempt.

Keep the original kit and use the same versions of `measure.ps1` and
`PowerProbe.cs` when checking its results. If an older importer recorded
a transfer error as an attempt, keep that folder intact. Copy the original
candidate to a separate folder without the imported history or top-level
power report and import the complete sequence from the measurement PC.
If the measurement stopped before saving `measurement.json`, keep the
partial files and start over with a fresh copy of the kit.

### Interpret the diagnostics

Both `-CheckOnly` and `measurement.json` report system-wide CPU usage in
`system_cpu.one_cpu_percent`. One fully busy logical processor counts as
100% and two count as 200%. For each segment, the import command calculates
usage from the number of logical processors and the busy and total CPU times
recorded in 100 ns ticks.

Check `reader_stops` to see how each run ended. The import command warns
if CPU usage averaged at least 20% of one logical processor in any segment,
if Nunjari did not exit normally or if either record is missing. These warnings
do not affect the power verdict or upload eligibility. For reports saved
under the earlier 12% threshold, `status` verifies the original warnings
and displays the current ones without changing the saved report.

A slow CIM query can extend a 180-second segment to about 185 seconds.
Use the actual elapsed time (`time1 - time0` in milliseconds) in `raw.csv`.
Keep the full segment. The tool warns when a segment exceeds 190 seconds.
On one PC, nine of 35 segments lasted about 185 seconds. Windows logged
Background Intelligent Transfer Service (BITS) activity near the end of
all nine. The cause of the delay and its effect on measured power are unknown.

Check the cause of `fail`, `remeasure` or `invalid` before repeating.
To repeat, keep the same kit and run `measure.ps1` with `-Reason` and a
short explanation. Keep personal details out of the explanation.

Use `power --replay PATH` to recalculate historical `raw.csv` or long-run
`points.csv` data without saving an upload decision. To rehearse with a
v0.2.0 archive, pass `--candidate PATH` to both `power` and `status`.
The path must contain the original `build.json` and `assets/`. The status
command labels the archive `[REHEARSAL]`, checks all four assets and
recalculates the latest imported result, if any. Neither replay nor
rehearsal authorizes an upload.

### Prepare a draft

Run `python tools/release.py draft --prepare` after `verify`. This reads
the version section of `docs/release-notes.md` at the build commit. Use
`## 1.2.3` or a linked version heading, then an opening paragraph and
`###` headings for the changes. Use inline links for local documents.
The tool joins wrapped lines in paragraphs and list items, keeps fenced
examples intact and links to the tagged files.

Edit `release-notes-v<version>.md` in the candidate folder. If the section
has no introduction, replace the opening comment. Review the requirements,
limitations, links and checksum. Preparing a draft never overwrites edits.

### Upload a draft

Only `python tools/release.py draft --upload` writes to GitHub. Run it
only when authorized, after reviewing the notes and importing a passing
idle power result. Keep the measurement history with the candidate.
The tool checks the readings, PDF and executable hashes before writing.
It creates an unpublished draft and records the release ID in `draft.json`.

After an interruption, run the same command from the same candidate folder
with `--candidate PATH`. It checks existing files, uploads only missing
ones and downloads all four to verify their hashes. It stops if a file
differs or a draft for the tag exists without a matching local record.
If someone edited the draft on GitHub, review and reconcile those changes
locally first. No command publishes a release.

### Verify a public download

After publishing manually, run `python tools/release.py download`.
The tool checks the public tag, release page, notes and four files without
using GitHub credentials. Successful runs save the files, `report.md` and
`download.json` in separate timestamped folders under `downloads/`.
Use `--candidate PATH` to check an older release, including a v0.2.0 folder
with its original `build.json` and `assets/`.

Run the release tool tests with `python -m unittest discover -s tools/tests`.
They use temporary files and mock remote responses.

## `notices.py` — Generate and verify third-party notices

The script lists dependencies of the Windows x64 executable and Rune's formula
module with `cargo tree`. It uses `cargo metadata` to find each dependency's
source files, licenses, and copyright notices.
It also covers the Rust standard library and its dependencies, Rune's Unicode
data, and third-party works bundled with Rune and hayro.

Use Python 3 and the [pinned Rust toolchain](../rust-toolchain.toml).
In this toolchain, `rustc` installs `COPYRIGHT-library.html`,
`licenses/MIT.txt` and `licenses/Unicode-3.0.txt` under `share/doc/rust/`
in the sysroot. You can skip the `rust-docs` component.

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
