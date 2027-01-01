"""Prepare an editable GitHub release body from Nunjari's versioned Markdown."""

import re
from urllib.parse import urljoin

from . import candidate
from .common import REPO, git, read_json, require

WEB = f"https://github.com/{REPO}"
INTRO = "<!-- Describe the main change for users in one sentence. -->"


def check_body(text, item):
    section = re.split(r"^## Verify the download[ \t]*$", text.replace("\r\n", "\n"), flags=re.M)
    require(len(section) == 2, "Expected one Verify the download section")
    block = re.split(r"^## ", section[1], maxsplit=1, flags=re.M)[0]
    hashes = re.findall(r"\b[0-9a-fA-F]{64}\b", block)
    require(hashes == [item.checksum], "Release notes must show the SHA-256 of nunj.exe")
    opening = section[0].strip()
    require(
        INTRO not in text and opening and not opening.startswith("**Download `nunj.exe`"),
        "Write the opening paragraph before uploading",
    )


def sections(source, version):
    """Read ## versions and ### sections, treating fenced examples as literal text."""
    found = False
    fence = None
    groups = {"": []}
    current = ""
    for line in source.splitlines():
        literal = fence is not None
        if fence:
            if re.fullmatch(r" {0,3}" + fence + r"\s*", line):
                fence = None
        elif match := re.match(r"^ {0,3}(`{3,}|~{3,})", line):
            mark = match[1]
            fence = mark[0] + "{" + str(len(mark)) + ",}"
            literal = True
        elif line.startswith("## "):
            if found:
                break
            found = bool(
                re.fullmatch(
                    rf"## (?:{re.escape(version)}|\[{re.escape(version)}\]\([^)]+\))\s*", line
                )
            )
            continue
        elif found and line.startswith("### "):
            current = line[4:].strip()
            require(current not in groups, f"Duplicate release section: {current}")
            groups[current] = []
            continue
        if found:
            groups[current].append((line, literal))
    require(found and not fence, f"Missing or incomplete release notes for {version}")
    return groups


def format_lines(lines, tag):
    base = f"{WEB}/blob/{tag}/docs/release-notes.md"
    out = []
    join = False
    for line, literal in lines:
        if literal:
            out.append(line)
            join = False
            continue

        # Resolve inline links against the tagged notes, leaving code spans alone.
        def link(match):
            if match[1] is None:
                return match[0]
            url = urljoin(base, match[1])
            require(url.startswith("https://"), f"Unexpected release link: {url}")
            return f"]({url})"

        line = re.sub(r"`[^`]*`|\]\(([^)\s]+)\)", link, line)
        new = re.match(r"^\s*(?:[-*+] |\d+[.)] |#|>|[|])", line)
        if join and line.strip() and not new:
            out[-1] += " " + line.strip()
        else:
            out.append(line.rstrip())
        join = bool(line.strip()) and not line.startswith((">", "|", "#"))
    return "\n".join(out).strip()


def render(item, source, previous, signature):
    require(re.fullmatch("v" + candidate.VERSION, previous), "Invalid previous release tag")
    groups = {k: format_lines(v, item.tag) for k, v in sections(source, item.version).items()}
    intro = groups.pop("")
    if intro.startswith("Download `nunj.exe`"):
        intro = intro.partition("\n\n")[2]
    download = (
        "**Download `nunj.exe` for Windows x64 from Assets below.** No installer is required."
    )
    if signature == "NotSigned":
        download += " The executable is unsigned, so Windows may show a warning."
    body = [intro or INTRO, download + " See **Verify the download** below before running it."]
    limits = groups.pop("Known limitations", "")
    requirements = groups.pop("Requirements and known limitations", "")
    for name in ("Breaking changes", "Added", "Changed", "Fixed", *list(groups)):
        text = groups.pop(name, "")
        if text:
            body.extend(["## " + name, text])
    if not requirements:
        requirements = (
            "- Git diffs and filtering based on `.gitignore` require Git on the machine that hosts the repository.\n"
            "- Remote access requires Windows OpenSSH configured to connect without a prompt. "
            "Automatic refresh of remote Git diffs also requires Python 3 on the server."
        )
    body.extend(
        [
            "## Requirements and known limitations",
            (requirements + "\n" + limits).strip(),
            "## Verify the download",
            "In the download folder, run this command in PowerShell. Compare the result with the hash below "
            "or the one in `nunj.exe.sha256`. If the hashes differ, do not run the file.",
            "```powershell\n(Get-FileHash .\\nunj.exe -Algorithm SHA256).Hash.ToLowerInvariant()\n```",
            f"```text\n{item.checksum}\n```",
            f"[Full changelog]({WEB}/compare/{previous}...{item.tag}) · "
            f"[User guide]({WEB}/blob/{item.tag}/README.md#usage)",
        ]
    )
    return "\n\n".join(body) + "\n"


def prepare(path):
    item = candidate.load(path)
    source = git("show", f"{item.sha}:docs/release-notes.md")
    previous = read_json(path / "build.json")["previous"]["tag"]
    signature = read_json(path / "verification.json")["signature"]
    text = render(item, source, previous, signature)
    dest = path / item.filename
    require(not dest.exists(), f"Review the existing notes at {dest}. No files replaced.")
    with dest.open("x", encoding="utf-8", newline="\n") as stream:
        stream.write(text)
    print(f"Review the opening paragraph, requirements and links in {dest}.")
