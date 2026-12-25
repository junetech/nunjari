// Reflow paragraphs that the line-length-display-width rule flags.
// Move overflow text to the next line of the same paragraph. Write the file only if the rendered
// HTML matches after whitespace normalization.
//
// Usage: node .markdownlint/tools/reflow.mjs [--dry] [file ...]
// If you omit file paths, the script processes changed and untracked Markdown files. Use --dry to
// preview changes without writing files.
import { createRequire } from "node:module";
import { readFileSync, writeFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { REPO, RULES_DIR, changedMarkdown, lint, readLintConfig, sameRendering } from "./common.mjs";

const require = createRequire(import.meta.url);
const rule = require(join(RULES_DIR, "line-length-display-width.cjs"));
const { displayWidth } = require(join(RULES_DIR, "display-width.cjs"));
const ruleConfig = readLintConfig().config["line-length-display-width"];
const LIMIT = Number(ruleConfig.line_length || 80);

let captured;
const captureRule = {
  names: ["capture-tokens"],
  description: "Capture micromark tokens for reflow",
  tags: ["capture"],
  parser: "micromark",
  function: (params) => {
    captured = { tokens: params.parsers.micromark.tokens, lines: params.lines, frontMatter: params.frontMatterLines };
  },
};

const walk = (tokens, visit) => {
  for (const t of tokens) {
    visit(t);
    walk(t.children, visit);
  }
};

// Never split inside these.
const PROTECT = new Set(["codeText", "link", "image", "autolink", "literalAutolink", "htmlText", "mathText"]);
// A continuation line must not start with something that opens a new block.
const BLOCK_START =
  /^(?:[-*+](?:\s|$)|\d+[.)](?:\s|$)|#|>|<(?:[!?]|\/?[A-Za-z][A-Za-z0-9-]*(?:[\s/>]|$))|\||=+\s*$|-+\s*$|```|~~~|\[[^\]]*\]:)/;

const analyze = async (name, content) => {
  const result = await lint({
    strings: { [name]: content },
    config: { default: false, "line-length-display-width": ruleConfig, "capture-tokens": true },
    customRules: [rule, captureRule],
  });
  // params.lines masks HTML comment text, so take lines from the source itself.
  const frontMatter = captured.frontMatter || [];
  const lines = content.split("\n").slice(frontMatter.length);
  if (lines.length !== captured.lines.length) throw new Error(`${name}: line count mismatch`);
  // Error line numbers count the front matter; token line numbers do not.
  return { errors: result[name].map((e) => e.lineNumber - frontMatter.length), tokens: captured.tokens, lines, frontMatter };
};

// Split a line's content into units at spaces outside protected spans.
const toUnits = (content, offset, protectedCols) => {
  const units = [];
  let cur = "";
  for (let i = 0; i < content.length; i++) {
    const ch = content[i];
    if (ch === " " && !protectedCols.has(offset + i + 1)) {
      if (cur) units.push(cur);
      cur = "";
    } else {
      cur += ch;
    }
  }
  if (cur) units.push(cur);
  return units;
};

const fixParagraph = (lines, para, protectedByLine) => {
  const rows = [];
  for (let n = para.startLine; n <= para.endLine; n++) {
    const raw = lines[n - 1];
    const start = n === para.startLine ? para.startColumn - 1 : raw.match(/^(?:[ \t]*>)*[ \t]*/)[0].length;
    let content = raw.slice(start);
    let hard = "";
    const trailing = content.match(/( {2,})$/);
    if (trailing) {
      hard = trailing[1];
      content = content.slice(0, -hard.length);
    } else if (/\\$/.test(content)) {
      hard = "\\";
      content = content.slice(0, -1);
    }
    rows.push({ prefix: raw.slice(0, start), units: toUnits(content, start, protectedByLine.get(n) || new Set()), hard });
  }
  // Continuation keeps only blockquote markers; list markers and footnote labels become spaces.
  const contPrefix = rows[0].prefix.replace(/[^>\t]/g, " ");
  let changed = false;
  for (let i = 0; i < rows.length; i++) {
    const r = rows[i];
    if (displayWidth(r.prefix + r.units.join(" ") + r.hard) <= LIMIT || r.units.length < 2) continue;
    let k = 1;
    while (k < r.units.length && displayWidth(r.prefix + r.units.slice(0, k + 1).join(" ")) <= LIMIT) k++;
    // A line ending in a backslash becomes a hard break, so never split right after one.
    while (k > 0 && (BLOCK_START.test(r.units.slice(k).join(" ")) || r.units[k - 1].endsWith("\\"))) k--;
    if (k === 0) continue;
    const rest = r.units.slice(k);
    r.units = r.units.slice(0, k);
    changed = true;
    const next = rows[i + 1];
    if (next && !r.hard) {
      next.units = rest.concat(next.units);
    } else {
      rows.splice(i + 1, 0, { prefix: i === 0 ? contPrefix : r.prefix, units: rest, hard: r.hard });
      r.hard = "";
    }
  }
  return changed ? rows.map((r) => r.prefix + r.units.join(" ") + r.hard) : null;
};

const reflowFile = async (path) => {
  const original = readFileSync(path, "utf8");
  const eol = original.includes("\r\n") ? "\r\n" : "\n";
  let content = original.replace(/\r\n/g, "\n");
  const failed = new Set();
  let fixed = 0;
  let left = 0;
  for (let iter = 0; iter < 5000; iter++) {
    const { errors, tokens, lines, frontMatter } = await analyze(path, content);
    const paragraphs = [];
    const protectedByLine = new Map();
    walk(tokens, (t) => {
      if (t.type === "paragraph") paragraphs.push(t);
      if (PROTECT.has(t.type)) {
        for (let n = t.startLine; n <= t.endLine; n++) {
          if (!protectedByLine.has(n)) protectedByLine.set(n, new Set());
          const from = n === t.startLine ? t.startColumn : 1;
          const to = n === t.endLine ? t.endColumn - 1 : lines[n - 1].length;
          for (let c = from; c <= to; c++) protectedByLine.get(n).add(c);
        }
      }
    });
    const target = errors
      .map((ln) => paragraphs.find((p) => p.startLine <= ln && ln <= p.endLine))
      .find((p) => p && !failed.has(p.startLine));
    if (!target) {
      left = errors.length;
      break;
    }
    const out = fixParagraph(lines, target, protectedByLine);
    if (!out) {
      failed.add(target.startLine);
      continue;
    }
    fixed++;
    content = [...frontMatter, ...lines.slice(0, target.startLine - 1), ...out, ...lines.slice(target.endLine)].join("\n");
  }
  const result = content.replace(/\n/g, eol);
  if (result === original) return { fixed: 0, left, written: false };
  if (!sameRendering(original, result)) return { fixed, left, written: false, renderingChanged: true };
  if (!dry) writeFileSync(path, result);
  return { fixed, left, written: !dry };
};

const args = process.argv.slice(2);
const dry = args.includes("--dry");
const given = args.filter((a) => a !== "--dry");
const files = given.length ? given.map((f) => resolve(f)) : changedMarkdown().map((f) => join(REPO, f));
let problems = 0;
for (const file of files) {
  const r = await reflowFile(file);
  const name = relative(REPO, file).replace(/\\/g, "/");
  if (r.renderingChanged) {
    problems++;
    console.log(`${name}: Skipped the write because reflow would change the rendered output. Paragraphs processed: ${r.fixed}.`);
  } else if (r.fixed || r.left) {
    console.log(`${name}: paragraphs ${r.fixed}${dry ? " (dry run)" : ""}, still too long ${r.left}`);
  }
}
process.exitCode = problems ? 1 : 0;
