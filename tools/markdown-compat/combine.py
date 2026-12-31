"""Generate Markdown documents, compare their previews and track changes between versions.

    python -I combine.py make short OUT.in
    python -I combine.py make math OUT.in
    python -I combine.py make tildes OUT.in
    python -I combine.py make long OUT.in SEED COUNT
    uv run --no-project --with cmarkgfm==2025.10.22 python -I combine.py check DOCS.in NAME=SHOWN.jsonl ...
    python -I combine.py changes DOCS.names BASE.found.json NEW.found.json OUT.csv

Unique Hangul syllables track text across blocks. `check` derives the expected structure from
cmark-gfm. `changes` compares saved results without running either parser.
"""

import csv
import itertools
import json
import random
import re
import sys
from collections import Counter
from html import escape
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).parent))  # not there with -I
import compare  # noqa: E402

SEPARATOR = "\x1e"
MARK = re.compile("[가-힣]")
# Each {} becomes a syllable of its own.
BLOCKS = {
    "text": "{}",
    "lines": "{}\n{}",
    "heading": "## {}",
    "rule": "***",
    "bullet": "- {}",
    "bullets": "- {}\n- {}",
    "one": "1. {}",
    "two": "2. {}",
    "nested": "- {}\n\n  1. {}\n     {}",
    "task": "- [x] {}",
    "quote": "> {}",
    "quoted list": "> - {}",
    "fence": "```\n{}\n\n> {}\n```",
    "tildes": "~~~\n>>> {}\n>>>\n~~~",
    "indented": "    {}",
    "table": "| {} | ~{}~ |\n| --- | --: |\n| {} | `{}` |",
    "comment": "<!-- {} -->",
    "long comment": "<!--\n{}\n\n- {}\n-->",
    "comment and text": "{} <!-- {} --> {}",
    "comment at start": "<!-- {} --> {}\n{}",
    "image": '<img src="a.png" alt="{}">',
    "image and text": '{} <img src="a.png" alt="{}"> {}',
    "image in list": '- <img src="a.png" alt="{}">',
    "markdown image": "![{}](a.png)",
    "picture": '<picture>\n<source srcset="b.png">\n<img src="a.png" alt="{}">\n</picture>',
    "details": "<details>\n<summary>{}</summary>\n\n{}\n\n</details>",
    "details without summary": "<details>\n\n- {}\n\n</details>",
    "div": "<div>\n{}\n</div>",
    "note": "[^a]: {}",
    "note with code": "[^a]:\n        >>> {}\n        >>>",
    "note with list": "[^a]: - {}\n    - {}",
    "other note": "[^b]: {}\n\n    {}",
    "tilde": "{} ~{}~ ~~{}~~ {}~{}",
    "styles": "**{}** *{}* `{}` [{}](b.md)",
    "references": "{}[^a] {}[^b]",
}
# Include paired and unmatched delimiters, plus literal dollar signs and brackets.
MATH = {
    "display": "$$\n{}\n$$",
    "display in brackets": "\\[\n{}\n\\]",
    "display on one line": "$${}$$",
    "inline": "{} ${}$ {}",
    "inline in brackets": "{} \\({}\\) {}",
    "open display": "$$\n{}",
    "open bracket": "\\[\n{}",
    "open inline": "{} ${}",
    "open inline bracket": "{} \\({}",
    "closing display": "{}\n$$",
    "closing bracket": "{}\n\\]",
    "escaped dollars": "\\${}\\$ {}",
    "prices": "{} $5 {} $6 {}",
    "signs in code": "`$` {} `$$` {} `\\[` {}",
    "signs in a fence": "```\n$$\n{}\n```",
}
NEAR_MATH = ("text", "bullet", "quote", "table", "comment", "long comment", "comment and text",
             "details", "note", "other note", "references", "fence")
# Combine these blocks in triples to check previously mishandled boundaries.
FEW = ("text", "bullet", "two", "quote", "indented", "comment", "image", "image in list", "table",
       "details", "note", "other note", "fence", "div")
# A name can suggest a cause. Inspect the actual difference before attributing it.
PARAGRAPH = (r"(?:bullet|bullets|one|two|nested|task|quote|quoted list|note|note with list|other note"
             r"|image in list)(?: \+ text| [+/] indented)*")
CAUSES = [(name, re.compile(pattern)) for name, pattern in (
    ("code right after a footnote label", r"^footnote: indented\b"),
    ("footnote in a quote after a blank line", r"^quote: (.*\bother note|note.* / indented)"),
    ("block right after a table", r"\btable(?: \+ text)* \+ (image|indented|picture)( [+/]|$)"),
    ("HTML line after a paragraph in a container",
     rf"(^|[:+/] ){PARAGRAPH} \+ (image|picture)( [+/]|$)"),
    ("number after a paragraph in a container",
     rf"[:+/] (quote|quoted list|note|note with list|other note)"
     rf"( \+ (text|table)| [+/] indented)* \+ two"),
    ("formula after code or a comment in a tight item",
     r"^(list|numbers): (.*comment|fence|signs in a fence) \+ display"),
    ("formula after a formula in a tight item", r"^(list|numbers): display.* \+ display on one line"),
    ("formula on a line without the mark of the quote", r"\bquote \+ display"),
    ("tildes of another length in between", r"^tildes: "),
    ("formula in a footnote", r"^footnote: .*\b(display|bracket|fence)"),
)]
AROUND = {
    "document": ("", ""),
    "quote": ("> ", "> "),
    "list": ("- ", "  "),
    "numbers": ("2. ", "   "),
    "footnote": ("[^c]: ", "    "),
    "details": ("", ""),
}


class Marks:
    def __init__(self):
        self.count = 0

    def fill(self, text):
        while "{}" in text:
            # The step keeps neighbors apart, and it reaches all 11,172 syllables.
            text = text.replace("{}", chr(ord("가") + self.count * 29 % 11172), 1)
            self.count += 1
        return text


def wrap(text, around):
    first, rest = AROUND[around]
    if around == "details":
        return f"<details>\n\n{text}\n\n</details>"
    lines = text.split("\n")
    return "\n".join((first if n == 0 else rest if line else rest.rstrip()) + line
                     for n, line in enumerate(lines))


SIGNS = {"\n": "+", "\n\n": "/"}


def both(blocks, joints, around):
    """Return pairs of a name, such as `quote: bullet + image`, and a document.

    A `+` stands for the next line and a `/` for a blank line in between. Documents whose name
    ends in `without references` have no footnote syntax, which PR #5 handled in another way.
    """
    all_ = BLOCKS | MATH
    name = f"{around}: {blocks[0]}"
    name += "".join(f" {SIGNS[j]} {b}" for j, b in zip(joints, blocks[1:]))
    body = wrap("".join(all_[b] + j for b, j in zip(blocks, [*joints, ""])), around)
    front = "{}[^a] {}[^b]" + ("[^c]" if around == "footnote" else "")
    yield name, Marks().fill(f"{front}\n\n{body}\n\n{{}}\n")
    if "[^" not in body:
        yield f"{name} without references", Marks().fill(f"{{}}\n\n{body}\n\n{{}}\n")


def short():
    for around in AROUND:
        for block in BLOCKS:
            yield from both([block], [], around)
        for pair in itertools.product(BLOCKS, repeat=2):
            for joint in SIGNS:
                yield from both(pair, [joint], around)
    for three in itertools.product(FEW, repeat=3):
        for joints in itertools.product(SIGNS, repeat=2):
            yield from both(three, joints, "document")


def math():
    """Put math before, between and after other blocks."""
    for around in AROUND:
        for a in MATH:
            yield from both([a], [], around)
            for b in (*MATH, *NEAR_MATH):
                for joint in SIGNS:
                    yield from both([a, b], [joint], around)
                    if b not in MATH:
                        yield from both([b, a], [joint], around)
    for three in itertools.product(MATH, NEAR_MATH, MATH):
        for joints in itertools.product(SIGNS, repeat=2):
            yield from both(three, joints, "document")


def tildes():
    """Put one or two tildes between words and spaces in a line."""
    texts = {"".join(parts) for length in range(3, 8)
             for parts in itertools.product(("~", "~~", "{}", " "), repeat=length)}
    for text in sorted(texts, key=lambda t: (len(t), t)):
        is_plain = "~~~" not in text and "  " not in text and "{}{}" not in text
        if is_plain and text.strip() == text and text.count("{}") and text.count("~") > 1:
            yield f"tildes: {text}", Marks().fill(f"{{}} {text} {{}}\n")


def long(seed, count):
    """Nest random blocks in random containers. The same seed gives the same documents.

    The combinations that CAUSES names are left out, so that they do not hide other differences.
    An HTML block ends at a blank line. Without it, the end tag of a section can become text.
    """
    rng = random.Random(seed)

    def part(depth, in_quote):
        text = previous = ""
        for n in range(rng.randint(1, 4)):
            joint = rng.choice(("\n", "\n\n", "\n\n")) if n else ""
            if depth and rng.random() < 0.3:
                around = rng.choice([a for a in AROUND if a not in ("document", "footnote")])
                block, name = wrap(part(depth - 1, in_quote or around == "quote"), around), around
            else:
                name = rng.choice(list(BLOCKS))
                while in_quote and (name == "other note"
                                    or name == "indented" and "note" in previous):
                    name = rng.choice(list(BLOCKS))
                block = BLOCKS[name]
            is_apart = (name in ("image", "picture", "indented", "two", "numbers")
                        or previous in ("image", "picture", "div") or "details" in previous)
            text += ("\n\n" if n and is_apart else joint) + block
            previous = name
        return text
    for n in range(count):
        parts = [part(2, False) for _ in range(rng.randint(12, 40))]
        text = "{}[^a] {}[^b]\n\n" + "\n\n".join(parts) + "\n\n{}\n"
        yield f"{seed}.{n}", Marks().fill(text)


NOTE = re.compile(r'<sup class="footnote-ref"><a href="#fn-[^>]*>(\d+)</a></sup>')
BACK = re.compile(r' ?<a href="#fnref-[^>]*backref-idx="(\d+)(?:-(\d+))?"[^>]*>↩.*?</a>')
# The links back have a line of their own if the footnote does not end in a paragraph.
ALONE = re.compile(r'^((?: ?<a href="note">↩\S*</a> ?)+)$', re.M)
# The state of a task is not in the block values. The window test of task lists covers it.
# cmark-gfm leaves the brackets in quotes, although section 5.3 of the specification allows them.
BOX = re.compile(r'<input type="checkbox"[^>]*> ?|(?<=<li>)\[[ x]\] |(?<=<li>\n<p>)\[[ x]\] ')
PICTURE = re.compile(r"</?picture>\n?|<source [^>]*>\n?")
NOTES = ("#rune-footnote-", "#nunjari-footnote:", "#nunjari-reference:")
RAISED = str.maketrans("0123456789", "⁰¹²³⁴⁵⁶⁷⁸⁹")


# Rune documents its math in parser/math.rs. A line that only holds `$$` or `\\[` starts display
# math, and the formula ends at the closing line. A blank line, code or an HTML block before that
# line, or nothing between the two lines, leaves them as text. So does a table right before them.
OPENER = re.compile(r"^((?:[ >]|[-*] |\d\. |\[\^\w\]: )*)(\$\$|\\\[)$")
INLINE = re.compile(r"`[^`]*`|(?<!\\)(\$\$?)([가-힣])\1|\\\(([가-힣])\\\)")
TOKEN = re.compile("\ue001(\\d+)\ue001")
STOP = re.compile("$|<!--|</?(details|div)|```|~~~")


def with_tokens(source):
    """Save formulas as tokens because cmark-gfm does not parse math."""
    lines, out, found = source.splitlines(), [], []
    is_code = is_html = is_comment = False

    def token(kind, text):
        found.append((kind, text))
        return f"\ue001{len(found) - 1}\ue001"
    n = 0
    while n < len(lines):
        line, text = lines[n], lines[n].strip(" >")
        n += 1
        if not is_html and not is_comment and re.search(r"(```|~~~)$", line):
            is_code = not is_code
        is_comment = not is_code and (is_comment or "<!--" in line) and "-->" not in line
        is_html = text != "" and (is_html or re.match(r"</?(details|div)", text) is not None)
        if is_code or is_html or is_comment or text == "":
            out.append(line)
            continue
        opener = OPENER.match(line)
        if opener:
            closer = {"$$": "$$", "\\[": "\\]"}[opener[2]]
            rest = [x.strip(" >") for x in lines[n:]]
            stop = next((i for i, x in enumerate(rest) if STOP.match(x)), len(rest))
            is_row = len(out) > 0 and out[-1].endswith("|")
            if closer in rest[1:stop] and rest[0] != closer and not is_row:
                end = n + rest.index(closer)
                before = re.match("[ >]*", lines[end])[0]
                body = "\n".join(x.removeprefix(before) for x in lines[n:end])
                out.append(opener[1] + token("display", body))
                n = end + 1
                continue
        out.append(INLINE.sub(
            lambda m: m[0] if m[0][0] == "`" else
            token("line" if m[1] == "$$" else "inline", m[0]), line))
    return "\n".join(out) + "\n", found


def with_math(html, found):
    """Put the formulas in the HTML, display math as code and inline math as an element."""
    def one(m):
        kind, text = found[int(m[1])]
        before, after = html[:m.start()], html[m.end():]
        is_loose = before.rfind("<p>") > max(before.rfind("</p>"), before.rfind("<li"))
        # Display math ends the paragraph before it, and the next line can start one.
        first = re.search("(<p>|\ue001(\\d+)\ue001\n)$", before)
        is_first = first is not None and (not first[2] or found[int(first[2])][0] == "display")
        if kind == "line" and is_loose and is_first and re.match("</p>| <a href=.#fnref", after):
            kind, text = "display", text.strip("$")
        text = escape(text)
        if kind != "display":
            return f"<math>{text}</math>"
        return f"</p><pre>{text}</pre><p>" if is_loose else f"<pre>{text}</pre>"
    return TOKEN.sub(one, html)


def github(source):
    """Return the HTML of cmark-gfm with the features of the preview in the form compare.py reads."""
    import cmarkgfm
    from cmarkgfm.cmark import Options
    text, found = with_tokens(source)
    html = cmarkgfm.github_flavored_markdown_to_html(
        text, Options.CMARK_OPT_UNSAFE | Options.CMARK_OPT_FOOTNOTES)
    html = with_math(html, found)
    # The comments here hold no tags. A tag means that the HTML block ended before the comment, and
    # the preview shows an unfinished comment.
    html = re.sub(r"<!--(?=(?:(?!-->).)*<)", "&lt;!--", html, flags=re.S)
    # cmark-gfm also links back to the references in a second definition, which it does not show.
    count = Counter(NOTE.findall(html))

    def back(m):
        is_shown = int(m[2] or 1) <= count[m[1]]
        return f' <a href="note">↩{(m[2] or "").translate(RAISED)}</a>' if is_shown else ""
    html = NOTE.sub(lambda m: f'<a href="note">{m[1].translate(RAISED)}</a>', BACK.sub(back, html))
    html = ALONE.sub(r"<p>\1</p>", html)
    html = html.replace('<section class="footnotes" data-footnotes>\n<ol>', "<hr><ol>")
    html = html.replace("</ol>\n</section>", "</ol>")
    html = BOX.sub("", PICTURE.sub("", html))
    # A section of `<details>` has the form of a quote, and its summary that of a paragraph.
    # The rest of the HTML block can follow the tag.
    html = html.replace("<details>", "<blockquote>" + compare.HIDDEN)
    html = html.replace("</details>", "</blockquote>" + compare.HIDDEN)
    return html.replace("<summary>", "<p>").replace("</summary>", "</p>")


def want(source):
    leaves, _ = compare.expected(github(source), source, lift_images=True)
    return leaves


def have(line):
    leaves = compare.with_all_cells(compare.shown(line["app"]))

    def plain(c):
        return (*c[:2], "note" if c[2].startswith(NOTES) else c[2])

    def value(kind, v):
        if kind == "img":
            # PR #5 numbered the HTML images. All generated images have the same address.
            src = "a.png" if v[2].startswith("nunjari-image:") else v[2]
            return [*v[:2], src.removeprefix("rune-picture:").split("|")[0]]
        return v if kind == "pre" else [plain(c) for c in v]
    return [(p, value(compare.kind_of(p), v)) for p, v in leaves]


def marks(leaves):
    """Return the syllables in order, each with its containers, kind and styles."""
    found = []
    for path, value in leaves:
        for c in value:
            text, *more = c if isinstance(c, tuple) else (c, "")
            found += [(m, path, *more) for m in MARK.findall(text)]
    return found


def without_spaces(leaves):
    """Join the paragraphs of each list item and leave out their spaces and line breaks."""
    return [(path, [c for c in value if c[0] not in " \n"])
            if "/li#" in path and compare.kind_of(path) == "p" else (path, value)
            for path, value in compare.joined(leaves)]


def without_indent(leaves):
    return [(p, re.sub("^ +", "", v, flags=re.M) if isinstance(v, str) else v) for p, v in leaves]


UNCHECKED = "as expected, but some spaces are unchecked"


def check(source, line):
    """Return '' if the preview shows the document as expected, or the kind of the difference."""
    if "panic" in line:
        return "panic"
    expected, shown = want(source), have(line)
    if [p for p, _ in expected] == [p for p, _ in shown] and expected == shown:
        found = ""
    else:
        a, b = marks(expected), marks(shown)
        names = [m[0] for m in a], [m[0] for m in b]
        if set(names[0]) - set(names[1]):
            return "text lost"
        if set(names[1]) - set(names[0]):
            return "hidden text shown"
        if len(names[1]) != len(set(names[1])):
            return "text twice"
        if names[0] != names[1]:
            return "other order"
        if [m[1] for m in a] != [m[1] for m in b]:
            return "other container"
        if a != b:
            return "other style"
        found = "other characters"
        if without_indent(expected) == without_indent(shown):
            found = "other indent in a formula"
    if compare.joined(expected) == compare.joined(shown):
        found = ""
    elif without_spaces(expected) == without_spaces(shown):
        # HTML does not tell where the text of a tight item ends and the next block starts.
        found = UNCHECKED
    # References have line numbers. The description of an image cannot be selected.
    data = source.encode()
    alone = {m[0] for m in marks(expected) if compare.kind_of(m[1]) == "img"}
    for mark, start in line["places"]:
        at = data.find(mark.encode())
        if mark not in alone and (start is None or b"\n" in data[min(start, at):max(start, at)]):
            return "other line in the source"
    return found


def changes(names_file, base_file, new_file, output):
    """Compare the same ordered inputs. The saved files list only nonmatching document IDs."""
    names = Path(names_file).read_text(encoding="utf-8").splitlines()
    if not names:
        raise ValueError("The document list is empty")

    def read_results(file):
        rows = [("match", "")] * len(names)
        for reason, ids in json.loads(Path(file).read_text(encoding="utf-8")).items():
            verdict = "unknown" if reason in (UNCHECKED, "panic") else "mismatch"
            for n in ids:
                if type(n) is not int or not 0 <= n < len(names) or rows[n][0] != "match":
                    raise ValueError(f"{file}: invalid or duplicate document ID {n!r}")
                rows[n] = (verdict, reason)
        return rows

    base, new = read_results(base_file), read_results(new_file)
    counts = Counter()
    with open(output, "w", encoding="utf-8", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(["id", "case", "base", "base reason", "new", "new reason"])
        for n, (old, current) in enumerate(zip(base, new)):
            counts[old[0], current[0]] += 1
            writer.writerow([n, names[n], *old, *current])
    for (old, current), count in sorted(counts.items()):
        print(f"{old} -> {current}: {count}")


def main():
    if sys.argv[1] == "changes":
        changes(*sys.argv[2:])
        return
    if sys.argv[1] == "make":
        kind, out = sys.argv[2:4]
        docs = {"short": short, "math": math, "tildes": tildes, "long": long}[kind](*map(int, sys.argv[4:]))
        names, docs = zip(*docs)
        Path(out).write_text(SEPARATOR.join(docs), encoding="utf-8", newline="")
        Path(out).with_suffix(".names").write_text("\n".join(names), encoding="utf-8")
        print(kind, len(docs), "documents")
        return
    if sys.argv[1] != "check" or len(sys.argv) < 4:
        raise SystemExit(__doc__)
    docs = Path(sys.argv[2]).read_bytes().decode().split(SEPARATOR)  # preserve line endings
    names = Path(sys.argv[2]).with_suffix(".names").read_text(encoding="utf-8").split("\n")
    if len(names) != len(docs):
        raise ValueError("Each document needs one case name")
    names = [name.removesuffix(" without references") for name in names]
    for name, file in (a.split("=", 1) for a in sys.argv[3:]):
        lines = [json.loads(x) for x in Path(file).read_text(encoding="utf-8").split("\n")]
        if len(lines) != len(docs):
            raise ValueError("Each document needs one JSON line")
        found, causes = {}, Counter()
        for n, (doc, line) in enumerate(zip(docs, lines)):
            kind = check(doc, line)
            if kind not in ("", "panic", UNCHECKED):
                cause = [c for c, pattern in CAUSES if pattern.search(names[n])]
                causes[f"{kind}: {cause[0] if cause else 'no known cause in the name'}"] += 1
            found.setdefault(kind, []).append(n)
        panics = len(found.get("panic", []))
        print(f"== {name}: {len(docs)} documents, {len(docs) - panics} without a panic, "
              f"{len(found.get('', []))} as expected, {len(found.get(UNCHECKED, []))} {UNCHECKED}")
        for cause, count in sorted(causes.items()):
            print(f"{count:6} {cause}")
        Path(file).with_suffix(".found.json").write_text(
            json.dumps({k: v for k, v in found.items() if k}, ensure_ascii=False), encoding="utf-8")


if __name__ == "__main__":
    main()
