// Shared helpers for the Markdown tools in this folder.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

// Load dependencies dynamically so a missing install gives a clear message.
const load = async (name) => {
  try {
    return await import(name);
  } catch (error) {
    if (error.code !== "ERR_MODULE_NOT_FOUND") throw error;
    console.error(`Missing dependency "${name}". Run once from the repository root:\n` +
      "  npm ci --prefix .markdownlint/tools");
    process.exit(2);
  }
};
const { micromark } = await load("micromark");
const { gfm, gfmHtml } = await load("micromark-extension-gfm");
const { math, mathHtml } = await load("micromark-extension-math");
export const { lint } = await load("markdownlint/promise");

export const TOOLS_DIR = dirname(fileURLToPath(import.meta.url));
export const RULES_DIR = dirname(TOOLS_DIR);
export const REPO = dirname(RULES_DIR);

// Remove // and /* */ comments from JSONC, leaving string contents alone.
export const stripJsonComments = (text) => {
  let out = "";
  let inString = false;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (inString) {
      out += c;
      if (c === "\\") out += text[++i];
      else if (c === '"') inString = false;
    } else if (c === '"') {
      inString = true;
      out += c;
    } else if (c === "/" && text[i + 1] === "/") {
      while (i < text.length && text[i] !== "\n") i++;
      out += "\n";
    } else if (c === "/" && text[i + 1] === "*") {
      i = text.indexOf("*/", i + 2) + 1;
    } else {
      out += c;
    }
  }
  return out;
};

export const readLintConfig = () =>
  JSON.parse(stripJsonComments(readFileSync(join(REPO, ".markdownlint-cli2.jsonc"), "utf8")));

const FRONT_MATTER = /^---\r?\n[\s\S]*?\r?\n---\r?\n/;

// GitHub-like HTML: GFM plus $ / $$ math. Front matter is dropped.
export const renderHtml = (markdown) =>
  micromark(markdown.replace(FRONT_MATTER, ""), {
    allowDangerousHtml: true,
    extensions: [gfm(), math()],
    htmlExtensions: [gfmHtml(), mathHtml()],
  });

// Compare rendered HTML after normalizing whitespace so that line wrapping alone does not count as
// a change.
export const sameRendering = (a, b) =>
  renderHtml(a).replace(/\s+/g, " ") === renderHtml(b).replace(/\s+/g, " ");

export const git = (...args) =>
  execFileSync("git", ["-c", "core.quotepath=off", ...args], {
    cwd: REPO,
    encoding: "utf8",
    maxBuffer: 1 << 28,
    stdio: ["ignore", "pipe", "ignore"],
  });

// Markdown files changed against a revision, plus untracked ones.
export const changedMarkdown = (ref = "HEAD") => {
  const listed = git("diff", "--name-only", ref).split("\n")
    .concat(git("ls-files", "--others", "--exclude-standard").split("\n"));
  return [...new Set(listed)].filter((f) => f.endsWith(".md"));
};
