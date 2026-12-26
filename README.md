<!-- markdownlint-configure-file { "MD033": { "allowed_elements": ["picture", "source", "img"] }, "line-length-display-width": false } -->

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/icons/dark/128.png">
  <source media="(prefers-color-scheme: light)" srcset="assets/icons/light/128.png">
  <img alt="Nunjari icon" src="assets/icons/light/128.png">
</picture>

# Nunjari (눈자리)

A **read-only viewer** for Windows. Read code, Markdown, PDFs, and Git diffs on your PC or a Linux server over SSH.

> *Nunjari* (눈자리) suggests the spot your eyes settle on.
> In Korean, *nun* means "eye" and *jari* means "place."

## Why?

AI writes fast. AI reads fast, too. **But I want to read.**

I also want to keep documents open all day without draining my battery.

Nunjari is **read-only by design**.

## Features

### Read what AI wrote

- Follow uncommitted Git changes as you work.
- Select text and copy a reference to share with your AI agent.
- Read code with syntax highlighting.
- Open two files side by side.
- When a file changes, Nunjari reloads it and keeps your place.

### Stay light

Nunjari does almost nothing when idle.

> 0.03 seconds of CPU time and no measurable increase in GPU time over 60 seconds with five local files open.
>
> Windows 11, Intel Core i5-7200U.

### Work with your server

- Pick a server from your SSH config, then open a folder.
- No need to install Nunjari on the server.

### Markdown, PDF & TeX

- Switch between Markdown source and its rendered view.
- Select and search for text in PDFs.
- `Ctrl`-click to jump between TeX and PDF with SyncTeX.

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

## License

[MIT](LICENSE)

See [third-party notices](THIRD-PARTY-NOTICES.txt) for dependency licenses.
