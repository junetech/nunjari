// Check whether edited Markdown files render the same way as in the specified Git revision.
// Rendering is GitHub-like (GFM + $ / $$ math) with whitespace collapsed,
// so reflowed line breaks do not count as a change.
//
// Usage: node .markdownlint/tools/render-diff.mjs [--ref REV] [file ...]
// REV defaults to HEAD. If you omit file paths, the script compares tracked Markdown files that
// differ from REV.
// Exit code 1 if any file renders differently.
import { readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { REPO, git, sameRendering } from "./common.mjs";

const args = process.argv.slice(2);
const refAt = args.indexOf("--ref");
const ref = refAt >= 0 ? args[refAt + 1] : "HEAD";
const given = args.filter((_, i) => refAt < 0 || (i !== refAt && i !== refAt + 1));
const files = given.length
  ? given.map((f) => relative(REPO, resolve(f)).replace(/\\/g, "/"))
  : git("diff", "--name-only", ref).split("\n").filter((f) => f.endsWith(".md"));

let differs = 0;
let checked = 0;
for (const f of files) {
  let before;
  try {
    before = git("show", `${ref}:${f}`);
  } catch {
    continue; // new file or deleted in the working tree
  }
  let after;
  try {
    after = readFileSync(join(REPO, f), "utf8");
  } catch {
    continue;
  }
  checked++;
  if (!sameRendering(before, after)) {
    differs++;
    console.log(`rendering differs: ${f}`);
  }
}
console.log(`Compared ${checked} Markdown files with ${ref}. Files with rendering differences: ${differs}.`);
process.exitCode = differs ? 1 : 0;
