// Build the local gallery and documentation images from headless screenshots.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(process.argv[2] || process.env.NUNJARI_SHOTS || "target/captures");
const themes = ["dark", "light"];
const comparisons = new Map([
  ["file-visibility", [
    ["default", "Default view", "390x450+0+0"],
    ["all", "Show all files", "390x450+0+0"],
    ["included", "With .nunjari.jsonc", "390x450+0+0"],
  ]],
  ["file-visibility-prompt", [
    ["prompt", "1. Copy from View", "328x464+1501+52"],
    ["request", "2. Paste the prompt and add your request", "720x464+395+114"],
  ]],
]);

function compare(theme, name, panels) {
  const dir = join(root, theme);
  const file = key => join(dir, key + ".png");
  if (!panels.every(([key]) => existsSync(file(key)))) return;
  const [bg, fg, gap] = theme === "dark"
    ? ["#212226", "#fafafa", "#313238"]
    : ["#ffffff", "#15161a", "#dfe2e6"];
  const args = ["-background", bg, "-fill", fg, "-font", "Segoe-UI", "-pointsize", "22"];
  for (const [key, title, crop] of panels) {
    // Crop coordinates use physical pixels at 150% scaling.
    args.push("(", file(key), "-crop", crop, "+repage", "-gravity", "north",
      "-splice", "0x68", "-gravity", "northwest", "-annotate", "+16+17", title,
      "-bordercolor", gap, "-border", "6x0", ")");
  }
  execFileSync("magick", [...args, "+append", file(name)]);
}

const shots = theme => readdirSync(join(root, theme))
  .filter(f => /^[a-z0-9-]+\.png$/.test(f)).sort();
for (const theme of themes) {
  for (const [name, panels] of comparisons) compare(theme, name, panels);
  const dir = join(root, theme);
  const menu = join(dir, "visibility-menu.png");
  if (existsSync(menu)) {
    // Keep the selected file, the main menu, and the full scope submenu together.
    execFileSync("magick", [menu, "-crop", "976x616+0+0", "+repage",
      join(dir, "file-visibility-menu.png")]);
  }
}
const files = shots("dark");
if (!files.length || files.join() !== shots("light").join()) {
  throw new Error("Expected matching sets of light and dark screenshots.");
}
const cards = files.map(f => `<figure><figcaption>${f.slice(0, -4)}</figcaption>
${themes.map(t => `<a href="${t}/${f}"><img loading="lazy" src="${t}/${f}" alt="${t} ${f}"></a>`).join("\n")}
</figure>`);
const page = `<!doctype html>
<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Nunjari screenshots</title>
<style>
body{margin:3vw;background:#18191e;color:#fafafa;font:16px system-ui}
figure{margin:2em 0;display:grid;grid-template-columns:1fr 1fr;gap:1em}
figcaption{grid-column:1/-1;color:#ffca95}img{display:block;width:100%}
@media(max-width:760px){figure{grid-template-columns:1fr}}
</style>
<h1>Nunjari · ${files.length} scenes</h1>
<p>Click a screenshot for the full PNG. Menus use Rune's in-window renderer.
SSH hosts and folders are examples.</p>
${cards.join("\n")}`;
const output = join(root, "index.html");
writeFileSync(output, page);
console.log(output);
