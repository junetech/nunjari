# Show files ignored by Git in Nunjari

When you search by name, `Ctrl+P` uses the same file list as the tree.
In a Git repository, the list includes tracked files still on disk and
untracked files that Git does not ignore. Use `fileScanInclusions` to show
specific ignored files without changing Git tracking or diffs.

If you know a local file's full path, paste it into `Ctrl+P` to open it
without changing the filters. For SSH and Windows network shares, the file
must be in the open folder's list.

To browse ignored files temporarily, [show all files](#show-all-files).

## TeX output PDFs

In Git repositories, Nunjari can show output PDFs that Git ignores. For
example, if `.latexmkrc` sends the output of `main.tex` to `build`, you can
open `build/main.pdf` from the tree or find it with `Ctrl+P`. Other build
files stay hidden unless a separate rule includes them.

- A **TeX** mark beside a PDF means Nunjari added it automatically. Hover
  over the mark to see which file helped identify it.
- If `fileScanInclusions` also covers the PDF, the green funnel takes
  precedence. Files already listed by Git have neither mark.
- To turn off automatic inclusion, clear **View → Automatically show TeX
  output PDFs** or set `showTexOutputPdfs` to `false` in your personal
  `settings.json`. This leaves project rules and SyncTeX jumps intact.

Nunjari checks TeX root directives, latexmk and LaTeX Workshop settings,
recorder files (`.fls`) and SyncTeX maps. It never runs build commands.
A PDF can appear without a SyncTeX map, but jumping between the source and
PDF still requires one.

The search covers a limited number of folders and files under the open
folder, both locally and over SSH. After a build, press `F5` in **Files**
or reopen `Ctrl+P`. If the PDF is still missing, try a `Ctrl`-click on a
source line or add the PDF to `fileScanInclusions`.

## Show all files

Click the filter button above the file tree or in `Ctrl+P` to show all files
in the open folder. Click it again to reapply the filters. If `Ctrl+P` finds
no matches by name, **Search all files** keeps your query and turns off the
filters.

- Normally hidden files appear dimmed but open as usual. Nunjari compares
  filenames with the last list it read from Git. New files can appear dimmed
  until you refresh the list.
- The `.git` directory stays hidden, as does the `.git` file in a submodule
  or linked worktree.
- The tree reads each folder as you open it. `Ctrl+P` scans subfolders too.
  It warns you if the scan stops at 20,000 files or 5 seconds. The search
  always includes all files visible under your usual rules.
- The tree lists folder links but does not follow them. A link can point
  outside the open folder. To see its files, open the target folder directly.
- Switching views reuses the file lists. Click **Refresh** to reload them.
- Nunjari keeps your choice in memory until you open a folder or restart
  the app. Hiding a file leaves its tab open.

Outside a Git repository, the tree shows all files and has no filter button.
`Ctrl+P` skips subfolders whose names start with a dot.

## Copy a request from the file tree

1. Click the filled funnel in **Files** to show all files. A slash across
   the funnel means you are viewing the unfiltered list.
2. Right-click or press and hold a dimmed item. Open **Copy Visibility Prompt**
   and choose which files to include. On a touchscreen, tap the submenu.
3. Paste the completed prompt into your AI agent's chat and send it.
4. Once the agent has updated the file, click **Refresh** and switch back
   to the default view.

<!-- markdownlint-disable MD033 -->
<picture>
  <source media="(prefers-color-scheme: dark)"
          srcset="../assets/screenshots/file-visibility-menu-dark.png">
  <img src="../assets/screenshots/file-visibility-menu-light.png"
       alt="Copy Visibility Prompt with four scope options for paper.pdf">
</picture>
<!-- markdownlint-enable MD033 -->

Choose **This file** to include only the selected file. If it has an
extension, you can also include files with that extension in the same
folder, in that folder and its subfolders, or across the repository.

For a folder, choose whether to include files in its subfolders too.
Paths are relative to the repository root, including over SSH.

A green funnel with a plus sign marks entries added by the configuration
in both views. Hover over the icon to see the matching rule. A rule like
`build/**` marks the folder once. A rule like `build/**/*.pdf` marks each
included PDF. When both rules match, the folder indicator takes precedence.

Dismiss the hint above the tree with **×**. To bring it back, set
`showVisibilityHint` to `true` in your Nunjari settings.

## Where to edit

Run `git rev-parse --show-toplevel` to find the repository root. Edit
`.nunjari.jsonc` there, even if you opened a subfolder. For SSH projects, edit
the file on the server. Nunjari shows only files under the open folder.

Nunjari reads `.nunjari.jsonc` even if Git ignores it. It never writes to the
file. Commit it to share your rules. To keep them local, add `/.nunjari.jsonc`
to `.git/info/exclude` before creating the file.

### Migrating from `.nunjari.json`

Starting with 0.2.0, Nunjari reads only `.nunjari.jsonc`, including over SSH.

- If you have only `.nunjari.json`, rename it to `.nunjari.jsonc`. The existing
  JSON works unchanged.
- If you have both files, copy the rules you want to keep into
  `.nunjari.jsonc`. Keep any existing comments and unrelated rules.
- If you listed the old name in `.git/info/exclude`, change that entry to
  `/.nunjari.jsonc` before renaming the file.

Press `F5` or reopen `Ctrl+P` to check the result.

### Ask an agent to edit the rules

Choose **View → Copy file visibility prompt** to ask an agent for help.
Nunjari checks for the file when you choose the command. With an existing
file, the prompt asks the agent to preserve comments and unrelated rules.
Otherwise, it includes a commented template. Paste the prompt into the agent's
chat and enter your request under **My request**.

## Choose a pattern

This example shows one paper and the solver results for every run.

```jsonc
// Keep the paper and solver results visible.
{
  "fileScanInclusions": [
    "build/paper.pdf",
    "output/**/result.sol"
  ]
}
```

| What to show | Pattern |
| --- | --- |
| Only the paper in `build` | `build/paper.pdf` |
| PDFs in the repository root | `*.pdf` |
| PDFs directly in `build` | `build/*.pdf` |
| PDFs anywhere under `build` | `build/**/*.pdf` |
| `result.sol` exactly one directory below `output` | `output/*/result.sol` |
| `result.sol` directly in `output` or at any depth below it | `output/**/result.sol` |
| All solver logs under `output` | `output/**/*.log` |

Use `/` on Windows and Linux. A single `*` stays within a path component.
`**/` matches zero or more directories. You can show one file in an
ignored directory and keep the rest hidden. Prefer specific
paths to broad patterns such as `**/*.log`, especially over SSH.

## Edit an existing configuration

1. Read the file first. Keep unrelated rules and any `$schema` entry. To add
   files, append the narrowest pattern that covers the request. Skip it if
   an existing rule already covers those files.
2. Remove a pattern to undo its rule. Other matching rules still apply.
   Rule order does not matter.
3. Before removing a rule, see which other files it covers. For example,
   removing `output/run1/result.sol` has no effect if `output/**/result.sol`
   remains. If the user wants to keep only runs 2 and 3, replace the broad rule
   with those two paths. If future runs must still appear, explain the
   limitation before narrowing the rule.
4. Edit only `.nunjari.jsonc` unless the user asks for other changes. Leave
   `.gitignore`, the Git index and the user's `settings.json` alone.

**Rules can only add files to the list.** They cannot hide files that Git
already lists, including tracked files. A leading `!` does not exclude matches.
Adding an unsupported key such as `fileScanExclusions` invalidates the
configuration.

## Check the result

Run both commands from the repository root. The first shows which Git rule
ignores the file. The second lists the ignored files that match the example
patterns. Quote each pattern to prevent the shell from expanding it.

```sh
git check-ignore -v -- build/paper.pdf
git ls-files --others --ignored --exclude-standard -- ':(top,glob)build/paper.pdf' ':(top,glob)output/**/result.sol'
```

Use the `:(top,glob)` prefix only in the Git command. Refresh the file list or
reopen `Ctrl+P` to reload the configuration.

If Nunjari reports a configuration error, it skips the inclusion patterns.
Automatic TeX detection still works. Check
that the file is a regular UTF-8 JSONC file of at most 16 KiB, including
comments. Use `//` for line comments or `/* ... */` for block comments. Use an
array of nonempty strings. Each path must be relative to the repository root.
Avoid empty path components, `.`, `..`, `.git`, backslashes, colons and control
characters.
