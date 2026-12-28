<!-- markdownlint-configure-file { "MD033": { "allowed_elements": ["picture", "source", "img"] }, "line-length-display-width": false } -->

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/icons/dark/128.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/icons/light/128.png">
  <img alt="Nunjari icon" src="assets/icons/light/128.png">
</picture>

# Nunjari (눈자리)

A **lightweight, read-only viewer** for Windows x64.

Read code, Markdown, PDFs, images, and Git diffs on your PC or a Linux server over SSH.
Select a passage and press `Ctrl+Shift+C` to copy a reference you can paste into your AI agent's chat.

> *Nunjari* (눈자리) suggests the spot your eyes settle on.
> In Korean, *nun* means "eye" and *jari* means "place."

## Why?

AI writes fast. AI reads fast, too. **But I want to read.**

I let my AI agent make changes. I want a separate window where I can follow those changes and ask questions about what I see. Thus, Nunjari is **read-only by design**.

I also want to keep documents open all day without draining my battery.

![Copy reference for two selected lines in a Git diff beside the rendered README](assets/screenshots/copy-reference-diff.png)

## Features

### Point out what you mean

Select text and press `Ctrl+Shift+C`, or right-click the selection and choose **Copy reference**.

Paste it into your AI chat along with your question.

```text
Why did you choose 80 and 40?

src/reference.rs:22-23 in worktree (uncommitted changes)
Text: "const WHOLE: usize = 80; const PART: usize = 40;"
```

Nunjari copies the file path, the location of the selection, and a short excerpt to the clipboard.
In a diff, it also identifies which version of the file the lines came from.
Use `Ctrl+C` to copy just the text.

Nunjari creates the reference locally. It doesn't send it to an AI service.

### Follow changes

- Watch Git diffs update automatically as files change.
- Review staged and unstaged changes together or separately.
- Switch between unified and side-by-side diffs.
- Read code with syntax highlighting alongside another document.
- When a file changes, Nunjari reloads it and keeps your place.

### Stay light

Nunjari does almost nothing when idle.

> At most 0.016 seconds of CPU time and no measurable increase in GPU time over 60 seconds with five local files open.
>
> Ten runs: five with the window visible and five with it minimized. Windows 11, Intel Core i5-7200U.

### Work with your server

- Pick a server from your SSH config, then open a folder.
- Follow changes to remote files and Git diffs as you work.
- No need to install Nunjari on the server.

### Markdown, PDF & TeX

- Switch between Markdown source and a rendered view with tables and math.
- Select and search for text in PDFs. When you rebuild a PDF, Nunjari reloads it and keeps your place.
- `Ctrl`-click to jump between TeX and PDF with SyncTeX.
  - Compile your TeX document with `-synctex=1`.

![Copy reference for a paragraph in a PDF beside its TeX source](assets/screenshots/copy-reference-pdf.png)

For PDFs, **Copy reference** includes the page number and the coordinates of the selected text.

```text
Can you make this paragraph more concise?

samples/turned.pdf, page 1, upper, bbox=(0.1190,0.2877,0.8810,0.3497)
Text: "A small workshop makes eight pieces of" … "It is wide, so it is printed sideways."
```

### Images

- Open PNG, JPEG, WebP, BMP, GIF, SVG, ICO, CUR, and ICNS files. Animated images show their first frame.
- Switch between SVG source and a preview, or put them side by side.
- When a program regenerates a figure, Nunjari reloads it and keeps your zoom and position.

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

### Open files and folders

Double-click `nunj.exe` to open Nunjari. It restores your tabs from the previous session. Press `Ctrl+O` to open a file.

In PowerShell, use `nunj` if the folder containing `nunj.exe` is on your `PATH`. Otherwise, run `.\nunj.exe` from that folder or use the full path to the executable.

From the Nunjari repository root, try opening a file, the current folder, or a TeX source and its PDF.

```powershell
nunj README.md
nunj .
nunj samples/paper.tex samples/paper.pdf
```

Run `nunj --version` to check the version without opening a window.

### Review Git changes

1. In a Git repository with uncommitted changes, run `nunj .`.
2. Click **Changed** above the file tree to open the diff.
3. Click a modified file in the list to jump to its changes.
4. Select a few lines and press `Ctrl+Shift+C`.
5. Paste the reference into your AI agent's chat with your question.

To read a document alongside the diff, open the document with `Ctrl+P`.
With the document in view, click **Split** to show it in both panes.
Click the **Changes** tab in the left pane to return to the diff.

### Open files over SSH

Replace `server` with a host alias from `~/.ssh/config`.
Windows OpenSSH must be able to connect to the Linux server without prompting for input.

```powershell
nunj server:/home/user/project/
nunj server:/home/user/project/paper.pdf
```

Git diffs require Git on the machine where the repository is stored.
Automatic refresh of remote Git diffs requires Python 3 on the server.

### Work with several windows

Press `Ctrl+Shift+N` to open a new window.
To move a tab to its own window, right-click the tab and
choose **Move to a new window**.

If you exit with `Ctrl+Q`, the next start restores all windows.
If you close the windows one by one, it restores only the last one.

### Keyboard shortcuts

| Action | Shortcut |
| --- | --- |
| Open a file | `Ctrl+O` |
| Open a new window | `Ctrl+Shift+N` |
| Close all windows and exit | `Ctrl+Q` |
| Find a file by name | `Ctrl+P` |
| Find text | `Ctrl+F` |
| Refresh the file list or the changes | `F5` |
| Copy text | `Ctrl+C` |
| Copy a reference | `Ctrl+Shift+C` |
| Split or join panes | `Ctrl+\` |
| Zoom | `Ctrl` + mouse wheel |
| Reset zoom | `Ctrl+0` |
| Jump between TeX and PDF | `Ctrl` + click |

## Settings

Open the **View** menu to change the theme and fonts or switch between English and Korean.

You can also edit `~/.config/nunjari/settings.json`. Nunjari provides a JSON schema for validation and autocompletion.

### Show files ignored by Git

Use the filter button above the file tree or in `Ctrl+P` to show ignored files.
Their names appear dimmer. Press the button again to hide them.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/file-visibility.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/screenshots/file-visibility-light.png">
  <img alt="The build folder is hidden by default. Turning off the filter shows paper.aux, paper.log, and paper.pdf. With a .nunjari.json rule, only paper.pdf appears in build." src="assets/screenshots/file-visibility-light.png">
</picture>

To keep specific files visible, add patterns to `.nunjari.json` at the
repository root. See [File visibility](docs/file-visibility.md) for examples.

Choose **View → Copy file visibility prompt** to copy instructions for
configuring `.nunjari.json`. Paste them into your AI agent's chat and add
your own request under **My request**, as shown in the blue box below.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/file-visibility-prompt-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/screenshots/file-visibility-prompt-light.png">
  <img alt="Copy file visibility prompt in the View menu and the copied instructions with a request to show only build/paper.pdf from the build folder." src="assets/screenshots/file-visibility-prompt-light.png">
</picture>

> Show `build/paper.pdf` in the default file list. Keep the other files in
> `build` hidden.

After your agent updates the file, click **Refresh** or reopen `Ctrl+P`.

## License

Nunjari is available under the [MIT License](LICENSE).

Nunjari's MIT license does not cover the three sentences in the [test data](src/app.rs#L3934-L3949) quoted verbatim from [정동경's 2025 article](https://doi.org/10.25024/ksq.48.3.202509.166).
[CC BY-ND 4.0](https://creativecommons.org/licenses/by-nd/4.0/) allows you to share those sentences unchanged with attribution.

See [third-party notices](THIRD-PARTY-NOTICES.txt) for dependency licenses and [sample font licenses](samples/README.md) for fonts embedded in the PDFs.
