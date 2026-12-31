"""Read the published specification examples as pairs of Markdown input and expected HTML.

    python -I examples.py FOLDER

FOLDER holds the downloaded files that README.md lists. The script writes gfm.json and
commonmark.json there, and the inputs alone as gfm.in and commonmark.in, with U+001E between two
documents. It uses no network.
"""

import html
import json
import re
import sys
from pathlib import Path

EXAMPLE = re.compile(
    r'<div class="example" id="example-(\d+)">\s*<div class="examplenum">.*?</div>\s*'
    r'<div class="column">\s*<pre><code class="language-markdown">(.*?)</code></pre>\s*</div>\s*'
    r'<div class="column">\s*<pre><code class="language-html">(.*?)</code></pre>', re.S)
HEADING = re.compile(r'<h([1-6])[^>]*>(.*?)</h\1>', re.S)


def plain(text):
    """Decode the page's space markers, character references and tab arrows."""
    text = re.sub(r"</?span[^>]*>", "", text)
    assert "<" not in text, text
    return html.unescape(text).replace("\N{RIGHTWARDS ARROW}", "\t")


def gfm(page):
    headings = [(m.start(), html.unescape(re.sub(r"<[^>]+>", "", m[2])).strip())
                for m in HEADING.finditer(page)]
    found = []
    for m in EXAMPLE.finditer(page):
        section = [name for at, name in headings if at < m.start()][-1]
        section = re.sub(r"^(\d+(?:\.\d+)*)(?=[A-Za-z])", r"\1 ", section)
        found.append({"id": int(m[1]), "section": " ".join(section.split()),
                      "markdown": plain(m[2]), "html": plain(m[3])})
    if [e["id"] for e in found] != list(range(1, 678)):
        raise ValueError("Expected GFM 0.29-gfm examples 1 through 677 in order")
    return found


def commonmark(text):
    found = [{"id": e["example"], "section": e["section"], "markdown": e["markdown"],
              "html": e["html"]} for e in json.loads(text)]
    if [e["id"] for e in found] != list(range(1, 653)):
        raise ValueError("Expected CommonMark 0.31.2 examples 1 through 652 in order")
    return found


def text_examples(text):
    """Read the examples of a spec.txt file, for comparison with older copies."""
    found = re.findall(r"^`{32} example ?([^\n]*)\n(.*?)^\.\n(.*?)^`{32}$", text, re.S | re.M)
    return [{"id": n, "tag": tag.strip(), "markdown": a.replace("\N{RIGHTWARDS ARROW}", "\t"),
             "html": b.replace("\N{RIGHTWARDS ARROW}", "\t")}
            for n, (tag, a, b) in enumerate(found, 1)]


def main():
    folder = Path(sys.argv[1])
    for name, source, read in (("gfm", "gfm-0.29.html", gfm),
                               ("commonmark", "commonmark-0.31.2.json", commonmark)):
        examples = read((folder / source).read_text(encoding="utf-8"))
        (folder / f"{name}.json").write_text(
            json.dumps(examples, ensure_ascii=False, indent=1), encoding="utf-8", newline="\n")
        (folder / f"{name}.in").write_text(
            "\x1e".join(e["markdown"] for e in examples), encoding="utf-8", newline="")
        print(name, len(examples), "examples")


if __name__ == "__main__":
    main()
