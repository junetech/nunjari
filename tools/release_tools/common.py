"""Shared paths and I/O for the release commands."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[2]
TARGET = "x86_64-pc-windows-msvc"
REPO = "junetech/nunjari"
TEXTS = ("LICENSE", "THIRD-PARTY-NOTICES.txt")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def run(*args, env=None, timeout=180):
    result = subprocess.run(args, cwd=ROOT, env=env, capture_output=True, timeout=timeout)
    if result.returncode:
        detail = (result.stderr or result.stdout).decode("utf-8", "replace").strip()
        raise ValueError(f"{args[0]} exited with {result.returncode}: {detail}")
    return result.stdout.decode("utf-8").strip()


def git(*args):
    return run("git", *args)


def read_toml(path):
    with path.open("rb") as stream:
        return tomllib.load(stream)


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


def save_json(path, data):
    # Readers must see either the old report or a complete new one.
    tmp = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
    try:
        with tmp:
            tmp.write((json.dumps(data, indent=2, ensure_ascii=False) + "\n").encode())
        os.replace(tmp.name, path)
    except BaseException:
        Path(tmp.name).unlink(missing_ok=True)
        raise


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def describe(path):
    return {"name": path.name, "length": path.stat().st_size, "sha256": digest(path)}
