"""Write THIRD-PARTY-NOTICES.txt: the licenses of everything that nunj.exe contains.

Run this from anywhere after Cargo.lock changes:

    python tools/notices.py

Use --check to compare the result with the checked-in file without writing it.

The package list comes from `cargo tree`. Read the license texts from the source directories
reported by `cargo metadata`, including local checkouts. If a package has no license text,
the script stops. Add the text to tools/licenses/ and list it in WITHOUT_TEXT.
"""

import argparse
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
REGISTRY_PACKAGE = re.compile(
    rb"registry[/\\](?:src[/\\])?[^/\\\x00\s]+[/\\]([\w-]+)-(\d+\.\d+\.\d+)[/\\]"
)
# Rust line comments, block comments, and nested "//" headers in pic-scale.
COPYRIGHT = re.compile(
    rb"^[ \t]*(?://[/!]?|/\*+|\*+)[ \t]*(?://[ \t]*)?"
    rb"((?:Modifications )?Copyright[ \t]+(?!(?:and permission|notice|holder|license)\b)[^\r\n]+)",
    re.I | re.M,
)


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


def math_notice(path, block):
    """The Sun and FreeBSD headers in libm require the permission text too."""
    lines = []
    for comment in block.decode().splitlines():
        part = re.match(r"\s*(?://|\*(?!/)) ?(.*)", comment)
        if not part or part[1].startswith("===="):
            break
        lines.append(part[1])
    text = tidy("\n".join(lines))
    if not text.endswith(("is preserved.", "SUCH DAMAGE.")):
        sys.exit(f"Check the permission notice in {path}")
    return text


def source_notices(folder):
    """Keep individual attributions even when the package license has no author line."""
    notices = set()
    for path in (folder / "src").rglob("*.rs"):
        data = path.read_bytes()
        for match in COPYRIGHT.finditer(data):
            line = match[1].decode().removesuffix("*/").strip()
            line = line.removesuffix(" See the COPYRIGHT")
            if "Sun Microsystems" in line or "David Schultz" in line:
                line = math_notice(path, data[match.start():])
            notices.add(line)
    return sorted(notices)


def unicode_notice(folder):
    """Read the notice from the pinned Rune tables, including their UCD version."""
    tables = folder / "src" / "tables"
    headers = set()
    for path in sorted(tables.glob("*.rs")):
        lines = []
        for line in read(path).splitlines():
            if not line.startswith("//"):
                break
            lines.append(line[2:].removeprefix(" "))
        header = "\n".join(lines[1:])  # omit the generator command
        if not (header.startswith("SPDX-License-Identifier: Unicode-3.0")
                and "Copyright ©" in header and "Unicode Character Database" in header
                and header.endswith("of the copyright holder.")):
            sys.exit(f"Check the Unicode license in {path}")
        headers.add(header)
    if len(headers) != 1:
        sys.exit(f"Expected one shared Unicode notice in {tables}")
    return headers.pop()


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
    if name == "brotli-decompressor":
        # src/context.rs is MIT. The package ships only Dropbox's BSD text.
        grant = read(ROOT / "LICENSE").split("\n\n", 2)[-1]
        if not grant.startswith("Permission is hereby granted"):
            sys.exit("Check the MIT grant for brotli-decompressor")
        texts.append("MIT License\n\n" + grant)
    extra = [s for s in source_notices(folder) if not any(s in t for t in texts)]
    if extra:
        texts.append("Additional source notices\n\n" + "\n".join(extra))
    return texts


def library_packages(folder):
    """Match both registry/src/<id>/ and Rust 1.101's /cargo/registry/<id>/."""
    linked = set()
    for library in folder.glob("*.rlib"):
        for name, version in REGISTRY_PACKAGE.findall(library.read_bytes()):
            package = name.decode()
            if package not in NOT_LINKED:
                linked.add((package, version.decode()))
    if not linked:
        sys.exit(f"No dependency paths found in {folder}. Check the Rust registry path format.")
    return sorted(linked)


def standard_library():
    """The Rust standard library and its packages, from the notices that Rust comes with."""
    root = Path(run("rustc", "--print", "sysroot").strip())
    docs = root / "share" / "doc" / "rust"
    version = run("rustc", "--version").split()[1]
    yield f"Rust standard library {version}", "MIT OR Apache-2.0", [
        read(docs / "licenses" / "MIT.txt")]
    yield "Unicode data in the Rust standard library", "Unicode-3.0", [
        read(docs / "licenses" / "Unicode-3.0.txt")]
    linked = library_packages(root / "lib" / "rustlib" / WINDOWS / "lib")
    page = (docs / "COPYRIGHT-library.html").read_text(encoding="utf-8")
    plain = html.unescape(re.sub(r"<[^>]+>", "", page))
    notices = {e.split("\n", 1)[0].strip(): e for e in plain.split("\N{PACKAGE} ")[1:]}
    for name, version in linked:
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
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--check", action="store_true", help="verify the notices without writing")
    args = parser.parse_args()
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
    entries.append(("Unicode data in rune-unicode and rune-font", "Unicode-3.0",
                    [unicode_notice(folders["rune-unicode"])]))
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
    output = "\n".join(lines) + "\n"
    if args.check:
        if not OUT.exists() or OUT.read_text(encoding="utf-8") != output:
            sys.exit(f"{OUT.name} is out of date. Run python tools/notices.py")
    else:
        OUT.write_text(output, encoding="utf-8", newline="\n")
    print(f"{count} packages, {len(entries) - count} other parts, {len(groups)} texts, "
          f"{OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main()
