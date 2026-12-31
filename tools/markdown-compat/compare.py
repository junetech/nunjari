"""Compare what the preview shows with the expected HTML of the published examples.

    python -I compare.py EXAMPLES.json NAME=SHOWN.jsonl ... [--csv OUT.csv] [--show WHAT ...]

EXAMPLES.json comes from examples.py and each SHOWN.jsonl from the test
`write_what_the_preview_shows` of one version. The expected structure is read from the published
HTML with Python's parser, never with the parser under test. `--show` prints the examples with
these numbers, verdicts or classes. README.md explains the rules.
"""

import csv
import json
import re
import sys
from hashlib import sha256
from html import escape
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote

HEADINGS = {f"h{n}" for n in range(1, 7)}
STYLES = {"em": "em", "strong": "strong", "del": "del", "code": "code", "math": "math"}
TABLE = {"table", "thead", "tbody", "tr", "th", "td"}
BLOCKS = {"p", "pre", "hr", "blockquote", "ul", "ol", "li"} | HEADINGS | TABLE
# Characters that Rune adds around inline code.
ADDED = "\u200b\u2066\u2069"
# Stands for a hidden comment, which still tells an HTML block from a paragraph.
HIDDEN = "\ue000"
# Raw HTML as CommonMark defines it: tags, comments, instructions, declarations and CDATA.
RAW = re.compile(
    r"""<[A-Za-z][A-Za-z0-9-]*(?:\s+[A-Za-z_:][\w.:-]*(?:\s*=\s*(?:[^\s"'=<>`]+|'[^']*'|"[^"]*"))?)*"""
    r"""\s*/?>|</[A-Za-z][A-Za-z0-9-]*\s*>|<!-->|<!--->|<!--.*?-->|<\?.*?\?>|<!\[CDATA\[.*?\]\]>"""
    r"""|<![A-Za-z].*?>""", re.S)


class Expected(HTMLParser):
    """Extract text runs and their container paths from the reference HTML."""

    CDATA_CONTENT_ELEMENTS = ()

    def __init__(self, keep_breaks=False, lift_images=False):
        super().__init__(convert_charrefs=True)
        self.keep_breaks, self.lift_images = keep_breaks, lift_images
        self.path, self.styles, self.links = [], [], []
        self.leaves, self.leaf = [], None
        self.count = 0
        self.filled = []  # for each open container, whether it holds anything
        self.table = None
        self.in_item = False  # right after <li>, where the paragraph of a tight list starts
        self.unchecked = set()

    def close_leaf(self):
        self.leaf = None

    def open_leaf(self, kind, block=True):
        self.leaf = {"path": "".join(self.path) + kind, "chars": [], "block": block}
        self.leaves.append(self.leaf)
        self.filled = [True] * len(self.filled)

    def open(self, kind):
        self.close_leaf()
        self.count += 1
        self.filled = [True] * len(self.filled) + [False]
        self.path.append(f"{kind}#{self.count}/")

    def shut(self):
        self.close_leaf()
        if not self.path:
            return
        if not self.filled[-1]:
            self.leaves.append({"path": "".join(self.path) + "empty", "chars": [], "block": True})
        self.path.pop()
        self.filled.pop()

    def write(self, text, hard=False):
        if self.leaf is None:
            if not text.strip():
                self.in_item = False
                return
            is_html = text.lstrip()[0] in "<" + HIDDEN
            is_tight = self.in_item and not text.startswith("\n")
            self.open_leaf("p", block=is_tight or not is_html)
        style = " ".join(sorted(set(self.styles) | ({"link"} if self.links else set())))
        link = self.links[-1] if self.links else ""
        for c in text:
            if c == "\n" and not hard and not self.is_pre():
                # The preview keeps the line breaks of an HTML block.
                c = "\n" if self.keep_breaks and not self.leaf["block"] else " "
            self.leaf["chars"].append([c, style, link])

    def is_pre(self):
        return self.leaf["path"].endswith("pre")

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag != "img":
            self.in_item = False
        if tag in ("p", "pre") or tag in HEADINGS:
            self.open_leaf(tag)
        elif tag == "hr":
            self.open_leaf("hr")
            self.close_leaf()
        elif tag == "blockquote":
            self.open("quote")
        elif tag in ("ul", "ol"):
            self.open(tag if tag == "ul" else "ol" + attrs.get("start", "1"))
        elif tag == "li":
            self.open("li")
            self.in_item = True
        elif tag == "table":
            self.open("table")
            self.table = [-1, -1]
        elif tag == "tr" and self.table:
            self.table[1] = -1
        elif tag in ("th", "td") and self.table:
            if tag == "td" and self.table[1] < 0:
                self.table[0] += 1
            self.table[1] += 1
            row = "h" if tag == "th" else str(self.table[0])
            align = attrs.get("align", "left")
            self.open_leaf(f"{row}/{self.table[1]}" + ("" if align == "left" else f":{align}"))
        elif tag in STYLES:
            if tag == "code" and self.leaf and self.is_pre():
                if attrs.get("class"):
                    self.unchecked.add("code language")
            else:
                self.styles.append(STYLES[tag])
        elif tag == "a" and "href" in attrs:
            if "title" in attrs:
                self.unchecked.add("link title")
            self.links.append(attrs["href"] or "")
        elif tag == "img":
            self.image(attrs)
        elif tag == "br":
            self.write("\n", hard=True)
        elif tag == "input":
            self.write("[x]" if "checked" in attrs else "[ ]")

    def image(self, attrs):
        alt, src = attrs.get("alt") or "", attrs.get("src") or ""
        # Inside a link, emphasis or a table the preview shows the description instead of the image.
        if not self.lift_images or self.styles or self.links or self.table:
            if self.leaf is None:
                self.open_leaf("p", block=False)
            style = " ".join(sorted(set(self.styles) | ({"link"} if self.links else set())))
            here = self.links[-1] if self.links else ""
            mark = "text" if self.lift_images else f"image {src}"
            if mark == "text":
                self.leaf["chars"] += [[c, style, here] for c in alt]
            else:
                self.leaf["chars"].append([f"<{mark}|{alt}|{attrs.get('title') or ''}>", style,
                                           here])
            return
        kind = self.leaf["path"].rsplit("/", 1)[-1] if self.leaf else "p"
        # An image that starts an HTML block leaves the rest of the block behind it.
        is_block = self.leaf["block"] if self.leaf else self.in_item
        self.close_leaf()
        self.open_leaf("img")
        self.leaf["image"] = [alt, attrs.get("title") or "", src]
        self.open_leaf(kind, is_block)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)

    def handle_endtag(self, tag):
        if tag in ("blockquote", "ul", "ol", "li", "table"):
            self.shut()
            if tag == "table":
                self.table = None
        elif tag in BLOCKS:
            self.close_leaf()
        elif tag in STYLES:
            if not (tag == "code" and self.leaf and self.is_pre()) and tag in self.styles:
                del self.styles[len(self.styles) - 1 - self.styles[::-1].index(tag)]
        elif tag == "a" and self.links:
            self.links.pop()

    def handle_data(self, data):
        self.write(data)


def with_html_as_text(page, source):
    """Escape the raw HTML that came from the source. The preview shows it as text.

    It hides comments, and it supports line breaks and images.
    """
    if page.strip() == source.strip():
        return escape(page)

    def shown(m):
        tag = m[0]
        if tag.startswith("<!--"):
            return HIDDEN
        is_ours = tag in source and not re.match(r"<(br|img)\b", tag, re.I)
        return escape(tag) if is_ours else tag
    # An unfinished comment stays visible. A comment that fills its line hides the line.
    page = RAW.sub(shown, page).replace("<!--", "&lt;!--")
    return re.sub(rf"(?<=\n)([{HIDDEN} ]*{HIDDEN}) *\n", r"\1", page)


def expected(html, source=None, lift_images=False):
    page = Expected(source is not None, lift_images)
    page.feed(html if source is None else with_html_as_text(html, source))
    page.close()
    leaves, dropped = [], []
    for leaf in page.leaves:
        if "image" in leaf:
            leaves.append((leaf["path"], leaf["image"]))
        elif leaf["path"].endswith("pre"):
            text = "".join(c[0] for c in leaf["chars"])
            leaves.append((leaf["path"], text.removesuffix("\n")))
        else:
            chars = tidy(leaf["chars"])
            # A paragraph that only held images or comments leaves no text.
            if chars or source is None and not lift_images or kind_of(leaf["path"]) != "p":
                leaves.append((leaf["path"], chars))
            else:
                dropped.append((len(leaves), leaf["path"].rsplit("/", 1)[0] + "/"))
    # A container that only held a comment is empty.
    paths = [p for p, _ in leaves] + [p for _, p in dropped]
    for at, path in reversed(dropped):
        if path != "p/" and not any(p != path and p.startswith(path) for p in paths):
            leaves.insert(at, (path + "empty", []))
            paths.append(path + "empty")
    return leaves, page


def kind_of(path):
    return path.rsplit("/", 1)[-1]


def shown(leaves):
    out = []
    for path, runs in leaves:
        kind = kind_of(path)
        if kind == "img":
            out.append((path, runs[0]))
        elif kind == "pre":
            out.append((path, "".join(r[0] for r in runs)))
        else:
            chars = [[c, r[1], r[2]] for r in runs for c in r[0]
                     if "pad" not in r[1].split() and c not in ADDED]
            out.append((path, tidy(chars)))
    return out


def tidy(chars):
    """Apply the white space rules of HTML. Keep the spaces inside inline code."""
    out = []
    for c, style, link in chars:
        if c == HIDDEN:
            continue
        is_code = "code" in style.split()
        if c in " \t" and not is_code:
            if out and out[-1][0] in " \n" and "code" not in out[-1][1].split():
                continue
            c = " "
        if c == "\n":
            while out and out[-1][0] == " " and "code" not in out[-1][1].split():
                out.pop()
        out.append((c, style, unquote(link)))
    while out and out[-1][0] in " \n" and "code" not in out[-1][1].split():
        out.pop()
    while out and out[0][0] in " \n" and "code" not in out[0][1].split():
        out.pop(0)
    return out


def with_all_cells(leaves):
    """Rune drops empty cells at the end of a row and draws the space of their column."""
    out, columns, table, seen = [], {}, None, []

    def fill():
        row = {p.rsplit("/", 2)[1] for p in seen}
        for r in row:
            have = {int(kind_of(p).split(":")[0]) for p in seen if p.rsplit("/", 2)[1] == r}
            for n in sorted(set(columns) - have):
                out.append((f"{table}/{r}/{n}{columns[n]}", []))
    for path, value in leaves:
        parts = path.rsplit("/", 2)
        is_cell = len(parts) == 3 and re.search(r"table#\d+$", parts[0]) is not None
        if seen and (not is_cell or path.rsplit("/", 1)[0] != seen[-1].rsplit("/", 1)[0]):
            fill()
            seen = []
        if is_cell:
            table, (n, *align) = parts[0], kind_of(path).split(":")
            if parts[1] == "h":
                columns = columns if int(n) else {}
                columns[int(n)] = "".join(":" + a for a in align)
            seen.append(path)
        out.append((path, value))
    if seen:
        fill()
    return out


def joined(leaves):
    """Join neighboring paragraphs. HTML does not show where one HTML block ends."""
    out = []
    for path, value in leaves:
        if out and kind_of(path) == "p" and out[-1][0] == path:
            out[-1] = (path, tidy([list(c) for c in out[-1][1] + [("\n", "", "")] + value]))
        else:
            out.append((path, value))
    return out


def without_mail(leaves):
    """Bare mail addresses stay text in Rune."""
    def plain(c):
        if isinstance(c, tuple) and c[2].startswith(("mailto:", "xmpp:")):
            return (c[0], " ".join(s for s in c[1].split() if s != "link"), "")
        return c
    return [(p, [plain(c) for c in t] if isinstance(t, list) else t) for p, t in leaves]


def judge(example, line, notes):
    """Classify the preview and Rune separately and record unchecked properties."""
    want, page = expected(example["html"])
    unchecked = set(page.unchecked)
    if "panic" in line:
        return {key: ("unknown", "panic") for key in ("app", "rune")}, unchecked
    verdicts = {}
    for key in ("app", "rune"):
        have = with_all_cells(shown(line[key]))
        name = "" if have == want else kind(example, have)
        if name.endswith("*"):
            name = name[:-1]
            unchecked.add("border between HTML blocks")
        note = notes.get(str(example["id"]))
        if have == want:
            verdicts[key] = ("match", "")
        elif not name and note and digest(have) in note["shown"]:
            verdicts[key] = (note["verdict"], note["class"])
        else:
            verdicts[key] = ("mismatch", name or "not explained")
    return verdicts, unchecked


def digest(leaves):
    """Fingerprint a specific result so a manual judgement cannot mask a changed preview."""
    return sha256(json.dumps(leaves, ensure_ascii=False).encode()).hexdigest()[:12]


def kind(example, have):
    """Name a difference that a documented rule of the preview fully explains, or ''."""
    source = example["markdown"]
    for name, options in (("intended: image block", {"lift_images": True}),
                          ("intended: html as text", {"source": source}),
                          ("intended: html as text", {"source": source, "lift_images": True})):
        want = expected(example["html"], **options)[0]
        if want == have:
            return name
        if "source" in options and joined(want) == joined(have):
            return name + "*"
    if without_mail(expected(example["html"])[0]) == have:
        return "unsupported: bare mail address"
    return ""


def runs(value):
    if isinstance(value, str):
        return repr(value)
    out = []
    for c in value:
        if isinstance(c, str):
            out.append(c)
        elif out and out[-1][1:] == [c[1], c[2]]:
            out[-1][0] += c[0]
        else:
            out.append([c[0], c[1], c[2]])
    return out


def read(examples, lines):
    examples = json.loads(Path(examples).read_text(encoding="utf-8"))
    lines = Path(lines).read_text(encoding="utf-8").split("\n")
    if not examples or len(examples) != len(lines):
        raise ValueError("Each example needs one JSON line")
    return examples, [json.loads(line) for line in lines]


def main():
    arguments, options = [], {"--csv": [], "--show": []}
    target = arguments
    for argument in sys.argv[1:]:
        target = options.get(argument, target)
        if argument not in options:
            target.append(argument)
    if len(arguments) < 2:
        raise SystemExit(__doc__)
    name = Path(arguments[0]).stem
    notes = json.loads((Path(__file__).parent / "judgements.json").read_text(encoding="utf-8"))
    notes = notes[name]
    versions = dict(a.split("=", 1) for a in arguments[1:])
    judged = {}
    for version, file in versions.items():
        examples, lines = read(arguments[0], file)
        judged[version] = [(judge(e, line, notes), line) for e, line in zip(examples, lines)]
        count = {}
        for example, ((verdicts, _), line) in zip(examples, judged[version]):
            count.setdefault(": ".join(x for x in verdicts["app"] if x), []).append(example["id"])
            if {str(example["id"]), *verdicts["app"]} & set(options["--show"]):
                show(version, example, verdicts["app"], line)
        print(f"== {name}, {version}: {len(examples)} examples")
        for kind_, ids in sorted(count.items()):
            print(f"{kind_}: {len(ids)}", "" if kind_ == "match" else ids)
        assert sum(map(len, count.values())) == len(examples)
        alone = [v["rune"][0] for (v, _), _ in judged[version]]
        print("Rune alone:", {v: alone.count(v) for v in sorted(set(alone))})
    if options["--csv"]:
        write(options["--csv"][0], name, examples, judged, notes)


def write(file, name, examples, judged, notes):
    with open(file, "w", encoding="utf-8", newline="") as f:
        out = csv.writer(f, lineterminator="\n")
        out.writerow(["spec", "id", "section",
                      *(f"{v} {part}" for v in judged for part in ("verdict", "class", "Rune alone")),
                      "change", "unchecked", "note"])
        for n, example in enumerate(examples):
            rows = [judged[v][n][0] for v in judged]
            verdicts = [r[0]["app"][0] for r in rows]
            change = "" if len(set(verdicts)) == 1 else f"{verdicts[0]} -> {verdicts[-1]}"
            entry = notes.get(str(example["id"]), {})
            note = entry.get("note", "") if any(
                r[0]["app"][1] == entry.get("class") for r in rows
            ) else ""
            out.writerow([name, example["id"], example["section"],
                          *(x for r in rows for x in (*r[0]["app"], r[0]["rune"][0])),
                          change, "; ".join(sorted(set().union(*(r[1] for r in rows)))), note])


def show(version, example, verdict, line):
    have = with_all_cells(shown(line.get("app", [])))
    print(f"--- {version} {example['id']} [{example['section']}] {verdict} {digest(have)}")
    print(repr(example["markdown"]))
    for path, value in have:
        print("  shown ", path, runs(value))
    for path, value in expected(example["html"])[0]:
        print("  expect", path, runs(value))


if __name__ == "__main__":
    main()
