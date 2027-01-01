"""Check published files over HTTPS without GitHub credentials or a cookie jar."""

from datetime import datetime, timezone
import json
import re
import tempfile
from pathlib import Path
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

from . import candidate, notes
from .common import REPO, describe, require, save_json

API = f"https://api.github.com/repos/{REPO}"


class PublicRedirects(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        target = urlsplit(newurl)
        require(
            target.scheme == "https"
            and target.netloc
            in {
                "github.com",
                "api.github.com",
                "release-assets.githubusercontent.com",
                "objects.githubusercontent.com",
            },
            "Unexpected GitHub download redirect",
        )
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def fetch(url, limit, destination=None):
    # Do not use the CLI, user credentials or a process-wide URL opener here.
    request = Request(url, headers={"User-Agent": "Nunjari-release-check"})
    with build_opener(PublicRedirects()).open(request, timeout=60) as response:
        require(response.status == 200, f"Unexpected HTTP status {response.status}")
        if destination is None:
            data = response.read(limit + 1)
            require(0 < len(data) <= limit, "Unexpected GitHub response size")
            return data
        with destination.open("xb") as output:
            while chunk := response.read(min(1024 * 1024, limit - output.tell() + 1)):
                require(output.tell() + len(chunk) <= limit, f"Oversized file: {destination.name}")
                output.write(chunk)
            require(output.tell() == limit, f"Incomplete download: {destination.name}")


def metadata(endpoint):
    return json.loads(fetch(f"{API}/{endpoint}", 2 * 1024 * 1024))


def tag_commit(tag):
    obj = metadata("git/ref/tags/" + tag)["object"]
    seen = set()
    while obj["type"] == "tag":
        sha = obj["sha"]
        require(re.fullmatch("[0-9a-f]{40}", sha) and sha not in seen, "Invalid annotated tag")
        seen.add(sha)
        obj = metadata("git/tags/" + sha)["object"]
    require(obj["type"] == "commit", "Release tag does not point to a commit")
    return obj["sha"]


def download(path):
    item = candidate.load(path, archived=True)
    require(tag_commit(item.tag) == item.sha, "Published tag points to another commit")
    release = metadata("releases/tags/" + item.tag)
    require(
        release["draft"] is False
        and release["tag_name"] == item.tag
        and release["name"] == item.title
        and not release["prerelease"],
        "Expected a public, stable release with the recorded name and tag",
    )
    notes.check_body(release["body"], item)
    page = f"{notes.WEB}/releases/tag/{item.tag}"
    require(release["html_url"] == page, "Unexpected release URL")
    fetch(page, 8 * 1024 * 1024)
    assets = release["assets"]
    require(
        len(assets) == len(item.files) and {a["name"] for a in assets} == set(item.files),
        "Unexpected public assets",
    )
    for asset in assets:
        name = asset["name"]
        expected = item.files[name]
        url = f"{notes.WEB}/releases/download/{item.tag}/{name}"
        require(
            asset["state"] == "uploaded"
            and asset["browser_download_url"] == url
            and asset["size"] == expected["length"],
            f"Unexpected public asset: {name}",
        )
        if asset.get("digest"):
            require(
                asset["digest"] == "sha256:" + expected["sha256"], f"GitHub digest mismatch: {name}"
            )

    # Expose a report only after every download has passed. Keep previous runs.
    root = path / "downloads"
    root.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        stage = Path(tmp) / "verified"
        stage.mkdir()
        for asset in assets:
            dest = stage / asset["name"]
            fetch(asset["browser_download_url"], asset["size"], dest)
            require(describe(dest) == item.files[dest.name], f"SHA-256 mismatch: {dest.name}")
            print(f"[PASS] {dest.name} {item.files[dest.name]['sha256']}")
        candidate.check_checksum((stage / "nunj.exe.sha256").read_bytes(), item.checksum)
        when = datetime.now(timezone.utc)
        report = [
            f"# [{item.title}]({page})",
            "",
            f"- Published on {release['published_at']}",
            f"- Verified anonymously at {when.isoformat()}",
            f"- Tag `{item.tag}` points to `{item.sha}`.",
            "- The executable, checksum file and release notes agree.",
            "",
            "| File | Bytes | SHA-256 |",
            "| --- | --- | --- |",
        ]
        for name, info in item.files.items():
            report.append(f"| `{name}` | {info['length']} | `{info['sha256']}` |")
        (stage / "report.md").write_text("\n".join(report) + "\n", encoding="utf-8", newline="\n")
        save_json(
            stage / "download.json",
            {
                "tag": item.tag,
                "sha": item.sha,
                "url": page,
                "published": release["published_at"],
                "verified": when.isoformat(),
                "assets": list(item.files.values()),
            },
        )
        dest = root / when.strftime("%Y%m%dT%H%M%S.%fZ")
        stage.rename(dest)
    print(f"[PASS] {page}\nReport: {dest / 'report.md'}")
