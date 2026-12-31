# Unreleased

## Breaking changes

- Rename `.nunjari.json` to `.nunjari.jsonc` at the Git repository root.
  Existing JSON content works unchanged. Update any local exclude entry for
  the file. Nunjari reads only the new name, including over SSH.

## Changed

- **View → Copy file visibility prompt** checks for `.nunjari.jsonc` each
  time you use it. It includes a commented template for a new file or asks
  the agent to preserve comments and unrelated rules in an existing file.
  See [#13](https://github.com/junetech/nunjari/issues/13).
