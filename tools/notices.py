"""Write THIRD-PARTY-NOTICES.txt: the licenses of everything that nunj.exe contains.

Run this from anywhere after Cargo.lock changes:

    python tools/notices.py

The package list comes from `cargo tree`. Read the license texts from the source directories
reported by `cargo metadata`, including local checkouts. If a package has no license text,
the script stops. Add the text to tools/licenses/ and list it in WITHOUT_TEXT.
"""

import html
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TEXTS = ROOT / "tools" / "licenses"
OUT = ROOT / "THIRD-PARTY-NOTICES.txt"
WINDOWS = "x86_64-pc-windows-msvc"

# Packages without a license text of their own, and the texts from their repositories.
WITHOUT_TEXT = {
    "alloc-stdlib": "alloc-no-stdlib",  # the same repository, whose text that package contains
    "ratex-font": "ratex.txt",
    "ratex-layout": "ratex.txt",
    "ratex-lexer": "ratex.txt",
    "ratex-parser": "ratex.txt",
    "ratex-types": "ratex.txt",
    "wasmi": "wasmi.txt",
    "wasmi_collections": "wasmi.txt",
    "wasmi_core": "wasmi.txt",
    "wasmi_ir": "wasmi.txt",
    "wasmparser": "wasm-tools.txt",
}
# Packages of the Rust standard library that only its test and macro libraries use.
NOT_LINKED = {"getopts", "rustc-literal-escaper"}
IS_TEXT = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense|ofl)", re.I)
NOT_TEXT = {".rs", ".py", ".toml", ".html", ".json", ".yml", ".sh"}
RULE = "=" * 80


def run(*command):
    done = subprocess.run(command, capture_output=True, encoding="utf-8", cwd=ROOT)
    if done.returncode:
        sys.exit(done.stderr)
    return done.stdout


def packages(manifest, target):
    """The packages that the program built from `manifest` contains, without build tools."""
    where = ["--locked", "--manifest-path", str(manifest)]
    tree = run("cargo", "tree", *where, "--target", target, "--edges", "normal,no-proc-macro",
               "--prefix", "none", "--format", "{p}")
    names = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    known = json.loads(run("cargo", "metadata", *where, "--format-version", "1"))["packages"]
    found = [p for p in known if (p["name"], "v" + p["version"]) in names]
    assert len(found) == len(names), "cargo tree and cargo metadata differ"
    # Path dependencies also have a null source. Exclude just the root package.
    dependencies = (p for p in found if Path(p["manifest_path"]) != manifest)
    return sorted(dependencies, key=lambda p: (p["name"], p["version"]))


def tidy(text):
    return "\n".join(line.rstrip() for line in text.splitlines()).strip("\n")


def read(path):
    return tidy(path.read_bytes().decode("utf-8-sig"))


def texts_in(folder):
    """The license files in a package. The folders of tests and other packages do not count."""
    for path in sorted(folder.iterdir()):
        if path.is_dir():
            if path.name not in ("tests", "target", ".git") and not (path / "Cargo.toml").exists():
                yield from texts_in(path)
        elif IS_TEXT.search(path.name) and path.suffix.lower() not in NOT_TEXT:
            yield path


def texts_of(package, rune):
    """The license texts of a package. Of "MIT OR Apache-2.0", the MIT text is enough."""
    name, folder = package["name"], Path(package["manifest_path"]).parent
    paths = list(texts_in(folder))
    license = package["license"] or ""
    if any("MIT" in p.name.upper() for p in paths) and re.search(r"\bOR\b", license):
        paths = [p for p in paths if "APACHE" not in p.name.upper()]
    texts = [read(p) for p in paths]
    if rune in folder.parents:
        texts.insert(0, read(rune / "LICENSE"))
    elif not texts and name in WITHOUT_TEXT:
        if WITHOUT_TEXT[name].endswith(".txt"):
            texts = [read(TEXTS / WITHOUT_TEXT[name])]
        else:
            other = next(folder.parent.glob(WITHOUT_TEXT[name] + "-*"))
            texts = [read(p) for p in texts_in(other)]
    if not texts:
        sys.exit(f"{name} {package['version']} ({license}) has no license text")
    return texts


def standard_library():
    """The Rust standard library and its packages, from the notices that Rust comes with."""
    root = Path(run("rustc", "--print", "sysroot").strip())
    docs = root / "share" / "doc" / "rust"
    version = run("rustc", "--version").split()[1]
    yield f"Rust standard library {version}", "MIT OR Apache-2.0", [
        read(docs / "licenses" / "MIT.txt")]
    yield "Unicode data in the Rust standard library", "Unicode-3.0", [
        read(docs / "licenses" / "Unicode-3.0.txt")]
    # The compiled libraries hold the source paths of their packages: ".../hashbrown-0.17.1/src".
    linked = set()
    for library in (root / "lib" / "rustlib" / WINDOWS / "lib").glob("*.rlib"):
        found = re.findall(rb"registry[/\\]src[/\\][^/\\]+[/\\]([\w-]+)-(\d+\.\d+\.\d+)[/\\]",
                           library.read_bytes())
        linked |= {(name.decode(), version.decode()) for name, version in found}
    page = (docs / "COPYRIGHT-library.html").read_text(encoding="utf-8")
    plain = html.unescape(re.sub(r"<[^>]+>", "", page))
    notices = {e.split("\n", 1)[0].strip(): e for e in plain.split("\N{PACKAGE} ")[1:]}
    for name, version in sorted(linked):
        if name in NOT_LINKED:
            continue
        entry = notices[f"{name}-{version}"]
        license = re.search(r"License: (.*)", entry).group(1).strip()
        parts = re.split(r"\n[ \t]+([\w.-]*(?:LICEN[CS]E|COPYING|NOTICE)[\w.-]*)[ \t]*\n", entry)
        files = dict(zip(parts[1::2], parts[2::2]))
        if any("MIT" in f.upper() for f in files):
            files = {f: t for f, t in files.items() if "APACHE" not in f.upper()}
        if not files:
            sys.exit(f"{name} {version} in the Rust standard library has no license text")
        yield f"{name} {version} (in the Rust standard library)", license, [
            tidy(text) for text in files.values()]


def main():
    own = packages(ROOT / "Cargo.toml", WINDOWS)
    folders = {p["name"]: Path(p["manifest_path"]).parent for p in own}
    rune, hayro = folders["rune"].parents[1], folders["hayro"].parent
    formulas = packages(rune / "tools" / "ratex-math-wasm" / "Cargo.toml", "wasm32-unknown-unknown")
    entries = []  # (title, license, texts)
    for p in own:
        revision = re.search(r"#([0-9a-f]{8})", p["source"] or "")
        title = f"{p['name']} {p['version']}" + (f" ({revision.group(1)})" if revision else "")
        entries.append((title, p["license"], texts_of(p, rune)))
    count = len(entries)
    for p in formulas:
        title = f"{p['name']} {p['version']} (in Rune's formula module)"
        entries.append((title, p["license"], texts_of(p, rune)))
    entries += standard_library()
    entries.append(("Other works in hayro", "see the text", [read(hayro / "NOTICE.md")]))
    entries.append(("Other works in Rune", "see the text", [read(rune / "THIRD_PARTY_NOTICES.md")]))
    entries.append(("AccessKit, in rune-a11y", "MIT OR Apache-2.0", [read(TEXTS / "accesskit.txt")]))
    entries.append(("Chromium, in rune-a11y", "BSD-3-Clause", [read(TEXTS / "accesskit-chromium.txt")]))

    groups = {}  # the text without its line breaks -> (text, titles)
    for title, _, texts in entries:
        for text in texts:
            titles = groups.setdefault(" ".join(text.split()), (text, []))[1]
            if title not in titles:
                titles.append(title)
    lines = [
        "Third-party notices",
        "",
        "nunj.exe is built from the works below. Their license texts follow the list.",
        "tools/notices.py wrote this file from Cargo.lock. Do not edit it by hand.",
        "",
        f"Packages ({count})",
        "",
        *(f"- {title}: {license}" for title, license, _ in entries[:count]),
        "",
        "Other parts",
        "",
        *(f"- {title}: {license}" for title, license, _ in entries[count:]),
    ]
    for text, titles in groups.values():
        lines += ["", RULE, *(f"- {title}" for title in titles), RULE, "", text]
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"{count} packages, {len(entries) - count} other parts, {len(groups)} texts, "
          f"{OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main()
