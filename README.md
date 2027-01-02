<!-- markdownlint-configure-file { "MD033": { "allowed_elements": ["picture", "source", "img"] }, "line-length-display-width": false } -->

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/icons/dark/128.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/icons/light/128.png">
  <img alt="Nunjari icon" src="assets/icons/light/128.png">
</picture>

# Nunjari (눈자리)

A **lean, read-only viewer** for Windows x64.

View code, Markdown, PDFs, images, and Git diffs on your PC or a Linux server over SSH. Select a passage and press `Ctrl+Shift+C` to copy a reference you can paste into your AI agent's chat.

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

Nunjari copies the file path, the location of your selection, and a short excerpt to the clipboard. In a diff, the reference also tells you which version the lines came from. Use `Ctrl+C` to copy just the text.

Nunjari creates the reference locally. It doesn't send it to an AI service.

### Follow changes

- See the repository, branch, and file status in **Changed**. The diff updates as you work.
- Review staged and unstaged changes together or separately. Nunjari remembers whether you prefer unified or side-by-side diffs.
- Read code with syntax highlighting alongside another document. When a file changes, Nunjari reloads it and keeps your place.

### Stay light

Keep your documents open while you work. Nunjari does almost nothing when idle.

> With a PDF open, Nunjari used less than 0.1 seconds of CPU time in each three-minute test, whether the window was visible or minimized.
>
> [Nunjari 0.2.0 test results](vault/release-history.md#v020-유휴-전력) on a Windows 11 PC with an Intel Core i5-7200U.

### Work with your server

- Pick a server from your SSH config, then open a folder.
- Follow changes to remote files and Git diffs as you work.
- No need to install Nunjari on the server.

### Markdown, PDF & TeX

- Switch between Markdown source and a preview with tables, math, images, and collapsible sections.
- Follow heading links and footnotes. Click ↩ to return to the reference.
- Check a web or email address before opening it from the preview. You can also copy the address or cancel.
- Select and search for text in PDFs. When you rebuild a PDF, Nunjari reloads it and keeps your place.
- `Ctrl`-click to jump between TeX and PDF with SyncTeX.
  - Compile with `-synctex=1`. If the PDF and its `.synctex.gz` file are in different folders, [start from the TeX source](docs/keyboard-shortcuts.md#pdf-and-tex).

![Copy reference for a paragraph in a PDF beside its TeX source](assets/screenshots/copy-reference-pdf.png)

For PDFs, **Copy reference** includes the page number and coordinates of the selected text.

```text
Can you make this paragraph more concise?

samples/turned.pdf, page 1, upper, bbox=(0.1190,0.2877,0.8810,0.3497)
Text: "A small workshop makes eight pieces of" … "It is wide, so it is printed sideways."
```

### Images

- Open PNG, APNG, JPEG, WebP, BMP, GIF, SVG, SVGZ, ICO, CUR, and PNG-based ICNS files.
- For animated images, Nunjari shows only the first frame.
- Switch between SVG source and preview, or view them side by side.
- When you regenerate a figure, Nunjari reloads it at the same zoom level and position.

## Installation

### Download

Download `nunj.exe` from **Assets** on the [latest release](https://github.com/junetech/nunjari/releases/latest) page. No installer is required.

The executable is unsigned. Microsoft Edge may warn that `nunj.exe` is not commonly downloaded.

Before running `nunj.exe`, follow **Verify the download** in the release notes to compare SHA-256 hashes. If the hashes differ, do not run the file.

**Upgrading from 0.1.0?** If you use `.nunjari.json`, [move your rules to `.nunjari.jsonc`](docs/file-visibility.md#migrating-from-nunjarijson). See the [release notes](docs/release-notes.md) for other changes.

### Build from source

Install these tools before you build.

- [Git for Windows](https://git-scm.com/install/windows) to clone the repository. Skip this step if `git` already works in PowerShell.
- [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the *Desktop development with C++* workload. Keep the MSVC compiler and Windows SDK selected.
- [Rust via rustup](https://rustup.rs/). [rust-toolchain.toml](rust-toolchain.toml) specifies the Rust version.

Open a new PowerShell window and run these commands to build and install `nunj.exe`.

```powershell
git clone https://github.com/junetech/nunjari.git
cd nunjari
cargo install --path . --locked
```

## Usage

### Open files and folders

Double-click `nunj.exe` to open Nunjari. If Nunjari is already running, a new window opens.

Use **Open** in the upper-right corner to choose a file, a local folder, or a server folder. Press `Ctrl+O` to go straight to the file picker.

Press `Ctrl+P` to search the open folder by name. You can also paste a full path such as `D:\Notes\Draft 1.md` and press `Enter`, even with no folder open. If you use **Copy as path** in File Explorer, you can leave the quotes in place.

If the folder containing `nunj.exe` is on your `PATH`, run `nunj` in PowerShell. Otherwise, run `.\nunj.exe` from that folder or use the full path.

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
3. Click a modified file in the list to jump to its changes. Press `F7` to go to the next change or `Shift+F7` to go back.
4. Select a few lines and press `Ctrl+Shift+C`.
5. Paste the reference into your AI agent's chat with your question.

The letters in **Changed** show the file status. `M` means modified, `A` added, `D` deleted, `R` renamed, `C` copied, and `U` untracked. An exclamation mark (`!`) indicates a conflict.

To keep the diff in view, right-click a file in **Files** or **Changed** and choose **Open to the Side**. To read the same document in both panes, open it and press `Ctrl+\`.

### Open files over SSH

Choose **Open → Open server folder**, select a server, and browse to the folder you want. Click **Open this folder** to show its files.

Windows OpenSSH must be able to connect to the Linux server without prompting for input. In the commands below, replace `server` with a host alias from `~/.ssh/config`.

```powershell
nunj server:/home/user/project/
nunj server:/home/user/project/paper.pdf
```

Git diffs require Git on the machine that hosts the repository. To refresh remote diffs automatically, Nunjari needs Python 3 on the server.

To save a local copy, right-click a remote file and choose **Download**.

### Work with multiple windows

Press `Ctrl+Shift+N` or middle-click the taskbar icon to open a new window. To move a tab, right-click it and choose **Move to a new window**.

Files opened from File Explorer or the command line appear in the most recently used window.

If you quit with `Ctrl+Q`, Nunjari reopens each window that had a tab or folder open. If you close them one at a time, only the last window reopens.

### Keyboard shortcuts

See the [shortcut guide](docs/keyboard-shortcuts.md) for tab and pane controls, file actions, search, and diff navigation.

| Action | Shortcut |
| --- | --- |
| Open a file | `Ctrl+O` |
| Open a new window | `Ctrl+Shift+N` |
| Close all windows and exit | `Ctrl+Q` |
| Find a file by name or full path | `Ctrl+P` |
| Find text in a PDF or source file | `Ctrl+F` |
| Go to a source line | `Ctrl+G` |
| Refresh the file list or Git changes | `F5` |
| Copy text | `Ctrl+C` |
| Copy a reference | `Ctrl+Shift+C` |
| Split or join panes | `Ctrl+\` |
| Zoom | `Ctrl` + mouse wheel |
| Reset zoom | `Ctrl+0` |
| Jump between TeX and PDF | `Ctrl` + click |

### File actions

Right-click a file in **Files** or **Changed** to see the available actions. When a file in either list has focus, `Ctrl+C` and `Ctrl+Shift+C` copy paths. Click the document to copy text or a reference again.

| Action | Shortcut | Availability |
| --- | --- | --- |
| Open to the Side | `Ctrl+Enter` | Local and SSH |
| Open with Default App | `Alt+Enter` | Local only |
| Reveal in File Manager | `Shift+Alt+R` | Local only |
| Download | | SSH only |
| Copy Relative Path | `Ctrl+C` | Local and SSH |
| Copy Absolute Path | `Ctrl+Shift+C` | Local and SSH |

Relative paths start at the folder you opened. Over SSH, Nunjari copies the path on the server without the host name. For deleted files, you can still copy either path.

## Settings

Open the **View** menu to change the theme and fonts or switch between English and Korean.

Choose **View → Open settings file** to edit your preferences. By default, Nunjari stores them in `~/.config/nunjari/settings.json` and writes a JSON schema alongside it for validation and autocompletion.

### Show files ignored by Git

A filled funnel above the file tree and in `Ctrl+P` means the filter is on. Click it to show all files. Normally hidden items appear dimmed. Click the slashed funnel to reapply the filter.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/file-visibility.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/screenshots/file-visibility-light.png">
  <img alt="The build folder is hidden by default. Turning off the filter shows paper.aux, paper.log, and paper.pdf. With a .nunjari.jsonc rule, only paper.pdf appears in build." src="assets/screenshots/file-visibility-light.png">
</picture>

In TeX projects, a gold or purple **TeX** mark identifies [output PDFs that Nunjari shows automatically](docs/file-visibility.md#tex-output-pdfs). Turn this off in **View → Automatically show TeX output PDFs**.

To keep specific files visible, add patterns to `.nunjari.jsonc` at the repository root. See [File visibility](docs/file-visibility.md) for examples.

Right-click or press and hold a dimmed item in **Files**, then choose **Copy Visibility Prompt**. For example, select **This file** for `build/paper.pdf` to keep just that PDF visible. Paste the request into your AI agent's chat and send it. [See the menu and scope options](docs/file-visibility.md#copy-a-request-from-the-file-tree).

In both views, a green funnel with a plus sign marks items added by your rules. Hover over it to see the matching pattern.

To describe your own request instead, choose **View → Copy file visibility prompt**. If the file is missing, the prompt includes a commented template. Otherwise, it asks the agent to preserve existing comments and unrelated rules. Paste the prompt into your AI agent's chat and add your request under **My request**, as shown below.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/screenshots/file-visibility-prompt-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/screenshots/file-visibility-prompt-light.png">
  <img alt="Copy file visibility prompt in the View menu and the copied instructions with a request to show only build/paper.pdf from the build folder." src="assets/screenshots/file-visibility-prompt-light.png">
</picture>

> Show `build/paper.pdf` in the default file list. Keep the other files in `build` hidden.

After your agent updates the file, click **Refresh** or reopen `Ctrl+P`.

## License

Nunjari is available under the [MIT License](LICENSE).

The [test data](https://github.com/junetech/nunjari/blob/v0.2.0/src/app.rs#L4301-L4316) includes three sentences quoted verbatim from [정동경's 2025 article](https://doi.org/10.25024/ksq.48.3.202509.166). Nunjari's MIT license does not cover these sentences. [CC BY-ND 4.0](https://creativecommons.org/licenses/by-nd/4.0/) allows you to share those sentences unchanged with attribution.

See [third-party notices](THIRD-PARTY-NOTICES.txt) for dependency licenses and [sample font licenses](samples/README.md) for fonts embedded in the PDFs.
