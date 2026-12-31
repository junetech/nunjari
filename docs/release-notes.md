# Unreleased

## Breaking changes

- Rename `.nunjari.json` to `.nunjari.jsonc` at the Git repository root.
  Existing JSON content works unchanged. Update any local exclude entry for
  the file. Nunjari reads only the new name, including over SSH.

## Added

- Right-click or press and hold a dimmed file or folder in **Files**.
  Choose **Copy Visibility Prompt** and select a scope to copy a complete
  request for your agent. Hover over a green funnel to see which rule
  includes an item. See [#15](https://github.com/junetech/nunjari/issues/15).

## Changed

- **View → Copy file visibility prompt** checks for `.nunjari.jsonc` each
  time you use it. It includes a commented template for a new file or asks
  the agent to preserve comments and unrelated rules in an existing file.
  See [#13](https://github.com/junetech/nunjari/issues/13).
