# Show files ignored by Git in Nunjari

Nunjari uses the same list for the file tree and `Ctrl+P`. In a Git repository,
it shows tracked files that still exist and untracked files that Git does not
ignore. Use `fileScanInclusions` to add ignored files to that list. The rules
do not change Git tracking or diffs.

To look at other ignored files without changing any configuration, [show all
files](#show-all-files).

## Show all files

The filter button above the file tree and the one in `Ctrl+P` do the same.
Press either to show every file in the open folder, and press it again to apply
the rules. If nothing matches in `Ctrl+P`, **Search all files** also shows all
files and keeps your query.

- Files that the rules hide have dimmer names. They open like any other file.
  Nunjari compares names with the last list it read from Git, so a new file can
  be dim until you refresh the list.
- Git's own data in `.git` stays hidden. So does the `.git` file of a submodule
  or an added worktree.
- The tree reads a folder when you open it. Only `Ctrl+P` looks into every
  folder. It stops after 20,000 files or 5 seconds and says so. Files that the
  rules show are always searched.
- A link to a folder appears in the tree but does not open as a folder, because
  it can lead out of the folder you opened. To see its files, open its target
  as a folder.
- Switching back and forth uses the lists that were already read. Use
  **Refresh** to read them again.
- The choice lasts until you open a folder or restart Nunjari. No file stores
  it, and tabs stay open when the rules hide their files.

A folder outside a Git repository has no filter button, because its file tree
already shows everything. There, `Ctrl+P` skips subfolders whose names start
with a dot.

## Where to edit

Run `git rev-parse --show-toplevel` in the project. Edit `.nunjari.json` in
that directory, even if you opened a subfolder. For an SSH project, use the
checkout on the server. Nunjari only displays files under the open folder.

Nunjari reads this file but never writes it. You can share it by committing it.
For a personal configuration, add `/.nunjari.json` to
`.git/info/exclude` before creating the file. Nunjari reads `.nunjari.json`
even when Git ignores it.

## Choose a pattern

This example shows one paper and the solver results for every run.

```json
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
`**/` matches zero or more directories. You can include a file in an
ignored directory without including its siblings. Prefer specific
paths to broad patterns such as `**/*.log`, especially over SSH.

## Edit an existing configuration

1. Read the file first. Keep unrelated rules and any `$schema` entry. To add
   files, append the narrowest pattern that covers the request. Skip it if
   an existing rule already covers those files.
2. To undo an inclusion, remove its pattern. Any other matching pattern still
   applies. Order does not matter.
3. To hide one file, check what else would disappear. For example, removing
   `output/run1/result.sol` has no effect if `output/**/result.sol` remains.
   If the user wants to keep only runs 2 and 3, replace the broad rule with
   those two paths. If future runs must still appear, explain the limitation
   before narrowing the rule.
4. Edit only `.nunjari.json` unless the user asks for other changes. Leave
   `.gitignore`, the Git index and the user's `settings.json` alone.

**Rules only add files.** They cannot hide a tracked file or a file that Git
already lists. A leading `!` does not subtract matches. Adding an unsupported
key such as `fileScanExclusions` invalidates the configuration.

## Check the result

Run these commands from the repository root. The first identifies the Git
rule that ignores a file. The second lists the ignored files that the example
would add. Quote each pattern so the shell passes it through unchanged.

```sh
git check-ignore -v -- build/paper.pdf
git ls-files --others --ignored --exclude-standard -- ':(top,glob)build/paper.pdf' ':(top,glob)output/**/result.sol'
```

Use the `:(top,glob)` prefix only in the Git command. Refresh the file list or
reopen `Ctrl+P` to reload the configuration.

If Nunjari reports a configuration error, it uses the default list. Check
that the file is a regular UTF-8 JSON file of at most 16 KiB. Use an array
of nonempty strings and paths relative to the repository root. Avoid empty
path components, `.`, `..`, `.git`, backslashes, colons and control characters.
