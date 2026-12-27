// Remove desktop colors around a Windows 11 window captured at 150% scaling.
// Requires Node.js and ImageMagick 7 (magick on PATH). Run once per screenshot:
// node tools/screenshot.mjs input.png assets/screenshots/copy-reference-diff.png
// node tools/screenshot.mjs input.png assets/screenshots/copy-reference-pdf.png
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

const [source, destination] = process.argv.slice(2);
if (process.argv.length !== 4 || ![source, destination].every(p => /\.png$/i.test(p)) ||
    resolve(source).toLowerCase() === resolve(destination).toLowerCase()) {
  throw new Error("Usage: node tools/screenshot.mjs input.png output.png (distinct paths)");
}

// These insets describe the captured frame, not the size of the window.
const left = 2, top = 2, right = 1, bottom = 1, radius = 12;
const samples = 64;
const input = readFileSync(source);
const size = execFileSync("magick", ["identify", "-format", "%w %h", "PNG:-"], { input });
const [width, height] = size.toString().split(" ").map(Number);
const lastX = width - 1 - right, lastY = height - 1 - bottom;
if (lastX - left < 2 * radius || lastY - top < 2 * radius) {
  throw new Error("Window is too small for the configured corners");
}

function magick(data, ...args) {
  return execFileSync("magick", args, { input: data, maxBuffer: width * height * 5 + 65536 });
}

function decode(png) {
  const pixels = magick(png, "PNG:-", "-depth", "8", "RGBA:-");
  if (pixels.length !== width * height * 4) throw new Error("Expected a single PNG frame");
  return pixels;
}

// Sample the area inside a quarter circle at the centers of a 64 by 64 grid.
function coverage(dx, dy) {
  if (dx < 0 || dy < 0) return 0;
  if (dx >= radius || dy >= radius) return 255;
  let hits = 0;
  for (let row = 0; row < samples; row++) {
    const y = radius - dy - (row + 0.5) / samples;
    for (let col = 0; col < samples; col++) {
      const x = radius - dx - (col + 0.5) / samples;
      if (x * x + y * y <= radius * radius) hits++;
    }
  }
  return Math.round(255 * hits / (samples * samples));
}

const original = decode(input);
const pixels = Buffer.from(original);
for (let y = 0; y < height; y++) {
  const dy = Math.min(y - top, lastY - y);
  for (let x = 0; x < width; x++) {
    const dx = Math.min(x - left, lastX - x);
    const alpha = coverage(dx, dy);
    const i = 4 * (y * width + x);
    if (!alpha) {
      pixels.fill(0, i, i + 4);
    } else if (dx < radius && dy < radius) {
      // Sample the flat window color just beyond the curve on the same side.
      const sx = x < width / 2 ? left + radius + 4 : lastX - radius - 4;
      const sy = y < height / 2 ? top : lastY;
      const rgb = original.readUIntBE(4 * (sy * width + sx), 3);
      if (alpha === 255 && original.readUIntBE(i, 3) !== rgb) {
        throw new Error(`Unexpected corner color at (${x}, ${y}). Check the frame insets.`);
      }
      pixels.writeUIntBE(rgb, i, 3);
      pixels[i + 3] = alpha;
    }
  }
}

const output = magick(pixels, "-size", `${width}x${height}`, "-depth", "8", "RGBA:-",
  "-strip", "-define", "png:compression-level=9", "PNG32:-");
if (!decode(output).equals(pixels)) throw new Error("PNG round trip changed pixels");
writeFileSync(destination, output);
console.log(`${destination} (${width} x ${height})`);
