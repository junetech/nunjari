# Nunjari release notes

## Unreleased

### Added

- Nunjari can now find [TeX output PDFs](file-visibility.md#tex-output-pdfs)
  that Git ignores and show them in the file tree and `Ctrl+P`. Hover over
  the **TeX** mark to see why a PDF appears. You can turn this off in **View**.

### Changed

- When you `Ctrl`-click a line in a TeX file, Nunjari now checks project
  settings and build records to find the PDF, even if it has a different name
  or is in another folder. This works locally and over SSH.

## [0.2.1](https://github.com/junetech/nunjari/releases/tag/v0.2.1)

Nunjari 0.2.1 fixes missing pixels in PDF images and opens large JPEGs
faster. You can keep your settings and file visibility rules from 0.2.0.

### Changed

- Nunjari can use less memory after you search a long PDF. It no longer
  caches the decompressed contents of every page it searches.
  [#32](https://github.com/junetech/nunjari/pull/32)
- Large JPEGs open faster when scaled down to fit the window.
  [#33](https://github.com/junetech/nunjari/pull/33)
- When you scroll through long text or source files, Nunjari reuses
  lines it has already drawn to reduce CPU work.
  [#33](https://github.com/junetech/nunjari/pull/33)

### Fixed

- Zooming out in a PDF could make an image skip a row or column of pixels.
  Nunjari now draws every row and column of the scaled image.
  [#32](https://github.com/junetech/nunjari/pull/32)

### Requirements and known limitations

- Tested on Windows 11 x64. Windows 10 is untested.
- Git diffs and filtering based on `.gitignore` require Git on the machine
  that hosts the repository.
- Remote access requires Windows OpenSSH configured to connect without a
  prompt. Automatic refresh of remote Git diffs also requires Python 3 on
  the server.
- Nunjari shows only the first frame of animated images. Some SVG elements
  may look different or be missing.
- In Markdown, an equation immediately after an HTML tag can appear as
  plain text. Try adding a blank line after the tag.
  [#23](https://github.com/junetech/nunjari/issues/23)
- An image after a duplicate footnote definition can disappear from the
  Markdown preview. [#24](https://github.com/junetech/nunjari/issues/24)

## [0.2.0](https://github.com/junetech/nunjari/releases/tag/v0.2.0)

Download `nunj.exe` for Windows x64 from **Assets** on the release page.
See **Verify the download** there for the SHA-256 checksum.

### Breaking changes

- Rename `.nunjari.json` to `.nunjari.jsonc` at the Git repository root.
  Existing JSON content works unchanged. Update any local exclude entry for
  the file. Nunjari reads only the new name, including over SSH. If both
  files exist,
  [merge the rules you need](file-visibility.md#migrating-from-nunjarijson).

### Added

- Paste a full local path into `Ctrl+P`, even with no folder open. You can
  keep the quotes from **Copy as path** in File Explorer.
- Right-click a file in **Files** or **Changed** to copy its path or open
  it in the other pane. You can also open a local file in its default app,
  reveal it in File Explorer, or download a remote file over SSH.
  See [file shortcuts](keyboard-shortcuts.md#files-and-changed).
- Right-click or press and hold a dimmed file or folder in **Files**.
  Choose **Copy Visibility Prompt** and select a scope to copy a complete
  request for your agent. Hover over a green funnel to see which rule
  includes an item. See [#15](https://github.com/junetech/nunjari/issues/15).
- Follow links to headings and footnotes in Markdown. Click ↩ to return to
  the reference. The preview also supports HTML images, including pictures
  with different sources for light and dark themes.

### Changed

- **Changed** shows the repository, branch, and color-coded file status.
  Nunjari remembers your choice of unified or side-by-side diffs.
- **Open**, the split or join button, and **View** are now in the upper-right
  corner of the window.
- Markdown headings scale with the body text. When you click a web or email
  link in the preview, you can check the address, copy it, or cancel before
  opening your browser or mail app.
- **View → Copy file visibility prompt** checks for `.nunjari.jsonc` each
  time you use it. It includes a commented template for a new file or asks
  the agent to preserve comments and unrelated rules in an existing file.
  See [#13](https://github.com/junetech/nunjari/issues/13).

### Fixed

- Closing a PDF tab stops its rendering thread. Closing the last watched
  file on a server stops that server's SSH file watcher.
- The Markdown preview keeps text that could disappear after footnotes or
  HTML comments. Block equations after comments in list items now render
  as math. Copying a reference from a long table includes its source lines.

### Known limitations

- An equation immediately after an HTML tag can appear as plain text. Try
  adding a blank line after the tag. See
  [#23](https://github.com/junetech/nunjari/issues/23).
- An image after a duplicate footnote definition can disappear from the
  preview. See [#24](https://github.com/junetech/nunjari/issues/24).

## [0.1.0](https://github.com/junetech/nunjari/releases/tag/v0.1.0)

The first public release supports text, code, Markdown, PDFs, images, and
Git diffs on Windows x64. Open local files or connect to a Linux server
over SSH. Select a passage and press `Ctrl+Shift+C` to copy a reference.
