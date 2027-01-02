# Nunjari keyboard shortcuts

**Where you click matters.** In a document, `Ctrl+Shift+C` copies a reference
to the selection. In the file tree or the list of changes, it copies the
focused file's absolute path.

## Windows, tabs, and panes

| Shortcut | Action |
| --- | --- |
| `Ctrl+Shift+N` | Open a new window. |
| `Ctrl+O` | Choose one or more local files. |
| `Ctrl+P` | Find a file by name or paste its full path. |
| `Ctrl+W` | Close the active tab. |
| `Ctrl+Tab`, `Ctrl+Shift+Tab` | Switch to the next or previous tab in the active pane. |
| `Ctrl+\` | Split the window or join the panes. |
| `Ctrl+1`, `Ctrl+2` | Activate the left or right pane. |
| `F5` | Refresh the file list or Git changes. |
| `Ctrl+Q` | Quit and save the open windows for the next session. |

When you split a document, each pane keeps its own reading position.
Double-click the divider to give the panes equal width.

## Files and Changed

Focus a file in either list. Right-click it to see which actions are
available. You can still copy the path of a deleted file.

| Shortcut | Action |
| --- | --- |
| `Ctrl+Enter` | Open the file in the other pane. |
| `Alt+Enter` | Open a local file in its default app. |
| `Shift+Alt+R` | Reveal a local file in File Explorer. |
| `Ctrl+C` | Copy the path relative to the folder you opened. |
| `Ctrl+Shift+C` | Copy the absolute path. |

Over SSH, copied paths omit the host name. To save a copy on your PC,
right-click the file and choose **Download**.

### Find a file

Press `Ctrl+P`, type part of the name, and use `↑` or `↓` to select a result.
Press `Enter` to open it or `Esc` to cancel.

- A full local path works even outside the open folder. You can paste
  `"D:\Notes\Draft 1.md"` with the quotes.
- For SSH paths such as `/home/user/paper.tex` or `server:/home/user/paper.tex`,
  the file must appear in the open folder's list. The same restriction
  applies to Windows network shares.
- To search ignored files, click the funnel. See
  [File visibility](file-visibility.md).

## Reading and searching

| Shortcut | Action |
| --- | --- |
| `Ctrl+C` | Copy selected text. |
| `Ctrl+Shift+C` | Copy a [reference](../README.md#point-out-what-you-mean) with the path, location, and excerpt. |
| `Ctrl+F` | Find text in a source file or PDF. |
| `F3`, `Shift+F3` | Go to the next or previous match, even after closing the search bar. |
| `Enter`, `Shift+Enter` | Go to the next or previous match from the search field. |
| `Esc` | Close the search bar from the search field. |
| `Ctrl+G` | Focus the line number field. Type a line number and press `Enter`. |
| `Ctrl` + `+`, `Ctrl` + `-` | Enlarge or reduce the active view. |
| `Ctrl` + mouse wheel | Zoom the pane under the pointer. |
| `Ctrl+0` | Reset the font size, fit a PDF to the pane width, or fit an image in the pane. |

In a Markdown or SVG preview, `Ctrl+F`, `F3`, and `Ctrl+G` switch to the
source. Choose **Document** for Markdown or **Preview** for SVG to return
to the rendered view.

### PDF and TeX

- Press `Ctrl+A` to select all the text in a PDF. Use `Shift`-click to adjust
  the selection. Double-click a word or triple-click a paragraph to select it.
- With [SyncTeX](../samples/README.md), `Ctrl`-click the TeX source or the PDF
  to jump to the corresponding position in the other file.
  If the PDF and its `.synctex.gz` file are in different folders, start from
  the TeX source. If several PDFs match the line you clicked, choose one
  from the list.
- If Nunjari can't find a matching PDF in the open tabs, the source folder,
  or its parent folders, it checks the `% !TEX root` directive, latexmk and
  LaTeX Workshop settings, and TeX recorder files (`.fls`).
- With focus on the PDF, `Esc` first clears a SyncTeX highlight, then a
  selection, then the search bar. Each press clears one of these.

## Git diff

Click inside the diff to use its navigation keys. The file list has its
own [shortcuts](#files-and-changed).

| Shortcut | Action |
| --- | --- |
| `F7`, `Shift+F7` | Go to the next or previous change. These also work with Korean input active. |
| `j`, `k` | Jump to the next or previous group of changes. |
| `]`, `[` | Jump to the next or previous file in the diff. |
| `↑`, `↓` | Move the cursor one line. |
| `Page Up`, `Page Down` | Move the cursor one page. |
| `Home`, `End` | Move to the first or last line. |
| `Shift` + a vertical movement key | Extend the line selection. |
| `←`, `→` | Select the old or new side of a two-sided row in a side-by-side diff. |
| `Space` | Toggle selection of the line under the cursor. |
| `Esc` | Clear the line selection. |

## Dialogs

- In the font list, use `↑` or `↓` to preview a font. Press `Enter` to keep it
  or `Esc` to cancel.
- In **Open server folder**, press `Enter` in the path field to browse to the
  typed path. Choose **Open this folder** to open it in the file tree.
- When a Markdown link asks to open a browser or mail app, **Cancel** has
  focus first. Use `Tab` to choose a button and `Enter` to activate it.
  `Page Up` and `Page Down` scroll long addresses. Press `Esc` to dismiss
  the dialog.
