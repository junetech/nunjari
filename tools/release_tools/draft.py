"""Create or resume an unpublished release. Never delete a remote file or publish a tag."""

import hashlib
import json
import os
import subprocess

from . import candidate, notes, power
from .common import REPO, ROOT, read_json, require, save_json

RELEASES = f"repos/{REPO}/releases"


def api(endpoint, *, method="GET", payload=None, binary=False, pages=False):
    """Use gh for authenticated requests. Never put the body or a token on the command line."""
    command = ["gh", "api", "--hostname", "github.com", "--method", method, endpoint]
    if pages:
        command.extend(["--paginate", "--slurp"])
    if binary:
        command.extend(["-H", "Accept: application/octet-stream"])
    if payload is not None:
        if isinstance(payload, bytes):
            content_type = "application/octet-stream"
        else:
            content_type = "application/json"
            payload = json.dumps(payload, ensure_ascii=False).encode()
        command.extend(["--input", "-", "-H", "Content-Type: " + content_type])
        command.extend(["-H", f"Content-Length: {len(payload)}"])
    response = subprocess.run(
        command,
        cwd=ROOT,
        input=payload,
        capture_output=True,
        timeout=300,
        env=dict(os.environ, GH_PROMPT_DISABLED="1"),
    )
    if response.returncode:
        raise ValueError(
            f"GitHub {method} failed: {response.stderr.decode('utf-8', 'replace').strip()}"
        )
    return response.stdout if binary else json.loads(response.stdout)


def body_hash(text):
    return hashlib.sha256(text.replace("\r\n", "\n").rstrip("\n").encode()).hexdigest()


def check_remote(item):
    commit = api(f"repos/{REPO}/commits/{item.sha}")
    require(commit["sha"] == item.sha, "Commit missing from the remote repository")
    refs = api(f"repos/{REPO}/git/matching-refs/tags/{item.tag}")
    require(
        not any(ref["ref"] == "refs/tags/" + item.tag for ref in refs),
        f"Tag {item.tag} already exists",
    )


def check_draft(remote, item, release_id):
    require(
        remote["id"] == release_id
        and remote["draft"] is True
        and remote["prerelease"] is False
        and remote["tag_name"] == item.tag
        and remote["target_commitish"] == item.sha
        and remote["name"] == item.title,
        "Expected the recorded, unpublished draft for this commit",
    )
    require(
        remote["upload_url"].split("{", 1)[0]
        == f"https://uploads.github.com/{RELEASES}/{release_id}/assets",
        "Unexpected GitHub upload URL",
    )


def remote_files(remote, item):
    found = set()
    for asset in remote["assets"]:
        name = asset["name"]
        require(name in item.files and name not in found, f"Unexpected draft asset: {name}")
        expected = item.files[name]
        require(
            asset["state"] == "uploaded" and asset["size"] == expected["length"],
            f"Existing asset is incomplete or has a different size: {name}",
        )
        if asset.get("digest"):
            require(asset["digest"] == "sha256:" + expected["sha256"], f"Digest mismatch: {name}")
        data = api(f"{RELEASES}/assets/{int(asset['id'])}", binary=True)
        require(
            hashlib.sha256(data).hexdigest() == expected["sha256"],
            f"Downloaded draft asset differs: {name}",
        )
        found.add(name)
    return found


def upload(path):
    item = candidate.load(path)
    body = (path / item.filename).read_text(encoding="utf-8")
    notes.check_body(body, item)
    power.require_pass(path, item)
    state_file = path / "draft.json"
    state = read_json(state_file) if state_file.exists() else None
    check_remote(item)

    def before_write():
        # Refuse changed local inputs even when resuming a partially uploaded draft.
        require(candidate.load(path) == item, "Release inputs changed")
        require((path / item.filename).read_text(encoding="utf-8") == body, "Release notes changed")
        power.require_pass(path, item)

    if state is None:
        pages = api(RELEASES + "?per_page=100", pages=True)
        require(
            not any(r["tag_name"] == item.tag for page in pages for r in page),
            "A release or draft already exists. Check GitHub and the original candidate folder.",
        )
        before_write()
        remote = api(
            RELEASES,
            method="POST",
            payload={
                "draft": True,
                "prerelease": False,
                "name": item.title,
                "tag_name": item.tag,
                "target_commitish": item.sha,
                "body": body,
            },
        )
        state = {
            "id": int(remote["id"]),
            "sha": item.sha,
            "tag": item.tag,
            "body_sha256": body_hash(body),
        }
        check_draft(remote, item, state["id"])
        save_json(state_file, state)

    require(
        state["sha"] == item.sha and state["tag"] == item.tag, "Draft belongs to a different build"
    )
    release_id = int(state["id"])
    endpoint = f"{RELEASES}/{release_id}"

    def refresh():
        remote = api(endpoint)
        check_draft(remote, item, release_id)
        return remote

    remote = refresh()
    remote_hash = body_hash(remote["body"] or "")
    desired = body_hash(body)
    require(
        remote_hash in (state["body_sha256"], desired),
        "The draft was edited on GitHub. Reconcile the local notes before retrying.",
    )
    existing = remote_files(remote, item)
    if remote_hash != desired:
        before_write()
        require(
            body_hash(refresh()["body"] or "") == remote_hash,
            "Draft changed while checking its files",
        )
        # Patch the body only. Never change the release's publication state.
        remote = api(endpoint, method="PATCH", payload={"body": body})
        check_draft(remote, item, release_id)
        require(body_hash(remote["body"]) == desired, "GitHub returned different notes")
    if state["body_sha256"] != desired:
        state["body_sha256"] = desired
        save_json(state_file, state)

    for name, expected in item.files.items():
        if name in existing:
            continue
        remote = refresh()
        require(body_hash(remote["body"]) == desired, "Draft changed during upload")
        before_write()
        data = (path / "assets" / name).read_bytes()
        require(hashlib.sha256(data).hexdigest() == expected["sha256"], f"Asset changed: {name}")
        url = remote["upload_url"].split("{", 1)[0]
        api(f"{url}?name={name}", method="POST", payload=data)
        print(f"[UPLOADED] {name}")

    remote = refresh()
    require(body_hash(remote["body"]) == desired, "Draft body changed")
    require(remote_files(remote, item) == set(item.files), "Missing draft assets")
    check_remote(item)
    print(f"[PASS] Review the unpublished draft: {remote['html_url']}")
