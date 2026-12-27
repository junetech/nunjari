<!-- markdownlint-configure-file { "MD033": { "allowed_elements": ["picture", "source", "img"] }, "line-length-display-width": false } -->

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/icons/dark/128.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/icons/light/128.png">
  <img alt="Nunjari icon" src="assets/icons/light/128.png">
</picture>

# Nunjari (눈자리)

A **lightweight, read-only viewer** for Windows. Read code, Markdown, PDFs, and Git diffs on your PC or a Linux server over SSH.

> *Nunjari* (눈자리) suggests the spot your eyes settle on.
> In Korean, *nun* means "eye" and *jari* means "place."

## Why?

AI writes fast. AI reads fast, too. **But I want to read.**

I also want to keep documents open all day without draining my battery.

Nunjari is **read-only by design**.

![Copy reference for two selected lines in a Git diff beside the rendered README](assets/screenshots/copy-reference-diff.png)

## Features

### Read what AI writes

- Follow uncommitted Git changes as you work.
- Read code with syntax highlighting.
- Open two files side by side.
- When a file changes, Nunjari reloads it and keeps your place.

### Point out what you mean

Select text and press `Ctrl+Shift+C`, or right-click the selection and choose **Copy reference**.

Nunjari copies the file path, the location of your selection, and a short excerpt. Use `Ctrl+C` to copy just the text.

Paste the reference into your AI agent's chat along with your question.

```text
Why did you choose 80 and 40?

src/reference.rs:22-23 in worktree (uncommitted changes)
Text: "const WHOLE: usize = 80; const PART: usize = 40;"
```

### Stay light

Nunjari does almost nothing when idle.

> At most 0.016 seconds of CPU time and no measurable increase in GPU time over 60 seconds with five local files open.
>
> Ten runs: five with the window visible and five with it minimized. Windows 11, Intel Core i5-7200U.

### Work with your server

- Pick a server from your SSH config, then open a folder.
- No need to install Nunjari on the server.

### Markdown, PDF & TeX

- Switch between Markdown source and its rendered view.
- Select and search for text in PDFs.
- `Ctrl`-click to jump between TeX and PDF with SyncTeX.

![Copy reference for a paragraph in a PDF beside its TeX source](assets/screenshots/copy-reference-pdf.png)

For PDFs, **Copy reference** includes the page number and the coordinates of the selected text.

```text
Can you make this paragraph more concise?

samples/turned.pdf, page 1, upper, bbox=(0.1190,0.2877,0.8810,0.3497)
Text: "A small workshop makes eight pieces of" … "It is wide, so it is printed sideways."
```

### Navigation and preferences

- Find files with `Ctrl+P`. Hold `Ctrl` and scroll to zoom.
- Nunjari restores your tabs when you reopen it.
- Choose a theme, customize fonts, and switch between English and Korean.

## Installation

<!-- ### Download

Download `nunj.exe` from the
[latest release](https://github.com/junetech/nunjari/releases/latest)
and run it. No installer required. -->

### Build from source

Before you build, install the following tools.

- [Git for Windows](https://git-scm.com/install/windows) to clone the repository. If you can already run `git` in PowerShell, skip this step.
- [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the *Desktop development with C++* workload. Keep the MSVC compiler and Windows SDK selected.
- [Rust via rustup](https://rustup.rs/). The required Rust version is specified in [rust-toolchain.toml](rust-toolchain.toml).

Open a new PowerShell window and run these commands to build and install `nunj.exe`.

```powershell
git clone https://github.com/junetech/nunjari.git
cd nunjari
cargo install --path . --locked
```

## Usage

Run `nunj --version` to check the installed version without opening a window.

Open a file, a folder, or several files at once.

```powershell
nunj README.md
nunj .
nunj samples/paper.tex samples/paper.pdf
```

Open files on a Linux server over SSH.

```powershell
nunj server:/home/user/project/
nunj server:/home/user/project/paper.pdf
```

Replace `server` with a host alias from `~/.ssh/config`. Windows OpenSSH must be able to connect without prompting for input.

To view Git diffs, install Git on the machine where the repository is stored. Automatic refresh of remote Git diffs requires Python 3 on the server.

## Settings

Open the **View** menu to change the theme, fonts, and language.

You can also edit `~/.config/nunjari/settings.json`. Nunjari provides a JSON schema for validation and autocompletion.

### Show files ignored by Git

Press the filter button above the file tree or in `Ctrl+P` to show all files, such as build output and logs. The names of files that are usually hidden are dimmer. Press the button again to go back. Nunjari does not save this choice, so a folder always opens with the filter on.

To always see an ignored PDF or a solver's output, add patterns to `.nunjari.json` at the repository root. For SSH projects, edit the file on the server.

```json
{
  "fileScanInclusions": [
    "build/paper.pdf",
    "output/**/result.sol"
  ]
}
```

This shows `build/paper.pdf` and every `result.sol` under `output`, even if Git ignores both directories. Refresh the file list or reopen `Ctrl+P` to apply changes.

See [File visibility](docs/file-visibility.md) for pattern examples and ways to check which files a rule adds. To have an AI agent edit the file, try this prompt.

> In the repository root, add `output/**/*.log` to `fileScanInclusions` in `.nunjari.json`. Create the file if needed. Keep existing rules and leave `.gitignore` unchanged.

## License

Nunjari is available under the [MIT License](LICENSE).

Nunjari's MIT license does not cover the three sentences in the
[test data](src/app.rs#L3788) quoted verbatim from
[정동경's 2025 article](https://doi.org/10.25024/ksq.48.3.202509.166).
[CC BY-ND 4.0](https://creativecommons.org/licenses/by-nd/4.0/) allows you
to share those sentences unchanged with attribution.

See [third-party notices](THIRD-PARTY-NOTICES.txt) for dependency licenses
and [sample font licenses](samples/README.md) for fonts embedded in the PDFs.
