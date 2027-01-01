"""Check the working tree and build a local Windows release candidate."""

import json
import os
import re
import shutil
import subprocess
import sys

from . import deps
from .common import (
    REPO,
    ROOT,
    TARGET,
    TEXTS,
    describe,
    digest,
    git,
    read_toml,
    require,
    run,
    save_json,
)

VERSION = r"\d+\.\d+\.\d+"
CRT = ["-C", "target-feature=+crt-static"]


def version():
    package = read_toml(ROOT / "Cargo.toml")["package"]
    value = package["version"]
    require(
        package["name"] == "nunjari" and re.fullmatch(VERSION, value),
        "Expected Nunjari with a three-part release version",
    )
    return value


def settings(manifest, config, environ):
    profile = manifest["profile"]["release"]
    require(
        profile["lto"] == "fat"
        and profile["codegen-units"] == 1
        and profile["trim-paths"] == "object",
        "Unexpected release profile",
    )
    target = config["target"]['cfg(all(windows, target_env = "msvc"))']
    require(target["rustflags"] == CRT, "Expected static CRT linkage")
    keys = {
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_BUILD_TARGET",
        "CARGO_BUILD_RUSTC",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_BUILD_DIR",
        "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS",
    }
    bad = sorted(k for k in environ if k in keys or k.startswith("CARGO_PROFILE_RELEASE_"))
    require(not bad, "Unset these variables before building: " + ", ".join(bad))


def tools():
    rust = run("rustc", "-vV")
    fields = dict(line.split(": ", 1) for line in rust.splitlines() if ": " in line)
    channel = read_toml(ROOT / "rust-toolchain.toml")["toolchain"]["channel"]
    require(
        fields["host"] == TARGET and channel == fields["release"] + "-" + TARGET,
        f"Expected the pinned Windows x64 MSVC toolchain ({channel})",
    )
    cargo = run("cargo", "--version")
    require(cargo.split()[1] == fields["release"], "Cargo and rustc versions differ")
    return {"rustc": rust.splitlines()[0], "cargo": cargo}


def remote(sha, tag):
    url = git("remote", "get-url", "origin").removesuffix(".git")
    require(
        url
        in (f"https://github.com/{REPO}", f"git@github.com:{REPO}", f"ssh://git@github.com/{REPO}"),
        "Expected origin to point to " + REPO,
    )
    refs = git("ls-remote", "origin", "refs/heads/main", "refs/tags/" + tag)
    targets = {name: oid for oid, name in (line.split() for line in refs.splitlines())}
    require(targets.get("refs/heads/main") == sha, "HEAD differs from origin/main")
    require("refs/tags/" + tag not in targets, f"Remote tag {tag} already exists")


def published(tag):
    release = json.loads(run("gh", "api", f"repos/{REPO}/releases/latest"))
    latest = release["tag_name"]
    require(re.fullmatch("v" + VERSION, latest), f"Unexpected latest release {latest}")
    require(
        tuple(map(int, tag[1:].split("."))) > tuple(map(int, latest[1:].split("."))),
        f"{tag} must be newer than {latest}",
    )
    size = next((a["size"] for a in release["assets"] if a["name"] == "nunj.exe"), None)
    return {"tag": latest, "size": size}


def check_notes(v):
    notes = (ROOT / "docs/release-notes.md").read_text(encoding="utf-8")
    heading = rf"^## (?:{re.escape(v)}|\[{re.escape(v)}\]\([^)]+\))\s*$"
    require(re.search(heading, notes, re.M), f"Missing section for {v}")


def clean(sha):
    require(git("branch", "--show-current") == "main", "Switch to main before building")
    require(git("rev-parse", "HEAD") == sha, "HEAD changed during the release")
    require(not git("status", "--porcelain", "--untracked-files=all"), "Uncommitted changes found")


def check(pre_merge=False, *, building=False):
    """Report independent problems together. Only build() consumes these results."""
    failures = []

    def inspect(label, task):
        try:
            result = task()
        except (OSError, ValueError, KeyError, subprocess.TimeoutExpired) as error:
            failures.append(label)
            print(f"[FAIL] {label}: {error}")
            return None
        print(f"[PASS] {label}")
        return result

    v = version()
    tag = "v" + v
    sha = git("rev-parse", "HEAD")
    print(f"Nunjari {v} ({sha})")
    if pre_merge:
        print("[WAIT] After merging, run check to verify main and the new version.")
        previous = inspect("Base tag", lambda: {"tag": deps.base_tag()})
    else:
        inspect("Local main", lambda: clean(sha))
        inspect("Remote main and tag", lambda: remote(sha, tag))
        inspect(
            "Local tag", lambda: require(not git("tag", "--list", tag), f"Local tag {tag} exists")
        )
        previous = inspect("Published version", lambda: published(tag))
        if building:
            require(not failures, "Cannot start a release build: " + ", ".join(failures))
    info = inspect("Toolchain", tools)
    inspect(
        "Build settings",
        lambda: settings(
            read_toml(ROOT / "Cargo.toml"), read_toml(ROOT / ".cargo/config.toml"), os.environ
        ),
    )
    inspect("Release notes", lambda: check_notes(v))
    data = inspect("Dependencies", lambda: deps.snapshot(ROOT))
    if data:
        data["rune_tag"] = inspect("Rune tag", lambda: deps.check_rune_tag(data))
        if previous:
            inspect("Dependency comparison", lambda: deps.report(data, previous["tag"]))
    if data:
        print("Checking third-party notices...", flush=True)
        inspect(
            "Notices",
            lambda: run(sys.executable, ROOT / "tools/notices.py", "--check", timeout=600),
        )
    else:
        print("[WAIT] Resolve the dependency errors before checking notices")
    require(not failures, "Failed checks: " + ", ".join(failures))
    return {
        "version": v,
        "sha": sha,
        "tree": git("rev-parse", sha + "^{tree}"),
        "short": git("rev-parse", "--short=8", sha),
        "previous": previous,
        "target": TARGET,
        "profile": "release",
        **info,
    }, data


def reserve(base, stem, new):
    for attempt in range(1, 10000):
        path = base / (stem if attempt == 1 else f"{stem}-{attempt}")
        try:
            path.mkdir(parents=True)
            return path
        except FileExistsError:
            require(new, f"{path} exists. Use --new for a separate candidate.")
    raise ValueError("Too many candidates for this commit")


def build(base, new, checks=None):
    record, data = check(building=True)
    sha = record["sha"]
    clean(sha)
    path = reserve(base, f"v{record['version']}-{record['short']}", new)
    print(f"Candidate: {path}", flush=True)
    save_json(path / "dependencies.json", data)
    # include_str! preserves line endings in the working tree.
    inputs = path / "inputs"
    inputs.mkdir()
    for name in TEXTS:
        shutil.copyfile(ROOT / name, inputs / name)
    record["texts"] = [describe(inputs / name) for name in TEXTS]
    if checks:
        shutil.copyfile(checks, path / "pr-checks.md")
        record["pr_checks"] = describe(path / "pr-checks.md")
    cache = base / "build-cache"
    record["dependencies_sha256"] = digest(path / "dependencies.json")
    record["target_dir"] = str(cache)
    # Use only the static CRT flags, even if the user's rustflags target a specific CPU.
    env = dict(os.environ, CARGO_TARGET_DIR=str(cache), CARGO_ENCODED_RUSTFLAGS="\x1f".join(CRT))
    command = ["cargo", "build", "--release", "--locked", "--bin", "nunj", "--target", TARGET]
    record["command"] = command
    record["rustflags"] = CRT
    log = path / "build.log"
    print(f"Building. See {log}", flush=True)
    with log.open("xb") as stream:
        result = subprocess.run(command, cwd=ROOT, env=env, stdout=stream, stderr=subprocess.STDOUT)
    require(result.returncode == 0, f"Build failed. See {log}")
    exe = path / "nunj.exe"
    shutil.copyfile(cache / TARGET / "release/nunj.exe", exe)
    clean(sha)
    require(digest(ROOT / "Cargo.lock") == data["lock_sha256"], "Cargo.lock changed")
    require(
        run(exe, "--version", timeout=15) == f"Nunjari {record['version']} ({record['short']})",
        "Built executable has the wrong version or commit",
    )
    record["executable"] = describe(exe)
    save_json(path / "build.json", record)
    print(f"[PASS] Build {record['executable']['sha256']}")
    return path
