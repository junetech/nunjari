"""Verify the exact executable that was built and assemble the four public files."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from .common import ROOT, TARGET, TEXTS, describe, digest, git, read_json, require, run, save_json

ASSETS = ("nunj.exe", "nunj.exe.sha256", *TEXTS)


def check_architecture(exe):
    with exe.open("rb") as f:
        header = f.read(64)
        require(len(header) == 64 and header[:2] == b"MZ", "Expected a PE executable")
        f.seek(int.from_bytes(header[60:64], "little"))
        pe = f.read(26)
    require(
        pe[:6] == b"PE\0\0\x64\x86" and pe[24:] == b"\x0b\x02", "Expected an AMD64 PE32+ executable"
    )


def dumpbin():
    found = shutil.which("dumpbin.exe")
    if found:
        return found
    locator = (
        Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    )
    matches = run(
        locator,
        "-utf8",
        "-latest",
        "-products",
        "*",
        "-find",
        r"VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe",
    )
    require(matches, "Install the MSVC x64 tools or put dumpbin.exe on PATH")
    return matches.splitlines()[0]


def imports(output):
    names = sorted(set(re.findall(r"(?im)^\s*([\w.-]+\.dll)\s*$", output.lower())))
    require(names, "Could not read the import table")
    runtime = [
        n
        for n in names
        if n.startswith(
            ("vcruntime", "msvcp", "msvcr", "concrt", "vcomp", "ucrtbase", "api-ms-win-crt-")
        )
    ]
    require(not runtime, f"Dynamic runtime imports: {runtime}")
    return names


def properties(exe, version):
    script = """
    $ErrorActionPreference = 'Stop'
    $file = Get-Item -LiteralPath $env:NUNJARI_VERIFY_EXE
    $info = $file.VersionInfo | Select-Object CompanyName,ProductName,FileDescription,
        InternalName,OriginalFilename,FileVersion,ProductVersion,LegalCopyright
    $sig = Get-AuthenticodeSignature -LiteralPath $file.FullName
    @{version=$info; signature=$sig.Status.ToString()} | ConvertTo-Json -Compress
    """
    result = json.loads(
        run(
            "pwsh",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            script,
            env=dict(os.environ, NUNJARI_VERIFY_EXE=str(exe)),
        )
    )
    expected = {
        "CompanyName": "JuneTech",
        "ProductName": "Nunjari",
        "FileDescription": "Nunjari",
        "InternalName": "nunj",
        "OriginalFilename": "nunj.exe",
        "FileVersion": version,
        "ProductVersion": version,
        "LegalCopyright": "Copyright © 2026 JuneTech",
    }
    for key, value in expected.items():
        require(result["version"][key] == value, f"Unexpected Windows property {key}")
    require(result["signature"] in ("Valid", "NotSigned"), f"Signature: {result['signature']}")
    return result


def check_build(path):
    record = read_json(path / "build.json")
    sha = record["sha"]
    require(
        re.fullmatch("[0-9a-f]{40}", sha)
        and sha.startswith(record["short"])
        and len(record["short"]) >= 8
        and git("rev-parse", sha + "^{tree}") == record["tree"],
        "Invalid build commit or tree",
    )
    require(record["target"] == TARGET and record["profile"] == "release", "Wrong build profile")
    require(
        digest(path / "dependencies.json") == record["dependencies_sha256"],
        "Dependency inventory changed",
    )
    require(describe(path / "nunj.exe") == record["executable"], "nunj.exe changed since the build")
    require(
        [describe(path / "inputs" / name) for name in TEXTS] == record["texts"],
        "License or notices changed",
    )
    if "pr_checks" in record:
        require(describe(path / "pr-checks.md") == record["pr_checks"], "PR report changed")
    return record


def checksum(record):
    return (record["executable"]["sha256"] + "  nunj.exe\r\n").encode("ascii")


def assets(path, record):
    """Check the saved inputs against Git and the executable before packaging them."""
    files = {name: (path / "inputs" / name).read_bytes() for name in TEXTS}
    binary = (path / "nunj.exe").read_bytes()
    for name, data in files.items():
        original = subprocess.check_output(
            ["git", "cat-file", "blob", record["sha"] + ":" + name], cwd=ROOT
        )
        require(
            data.replace(b"\r\n", b"\n") == original.replace(b"\r\n", b"\n"),
            f"{name} differs from the recorded Git commit",
        )
        require(data and data in binary, f"{name} is not embedded in nunj.exe")
    files["nunj.exe.sha256"] = checksum(record)
    folder = path / "assets"
    if not folder.exists():
        with tempfile.TemporaryDirectory(dir=path) as tmp:
            stage = Path(tmp) / "assets"
            stage.mkdir()
            for name, data in files.items():
                (stage / name).write_bytes(data)
            shutil.copyfile(path / "nunj.exe", stage / "nunj.exe")
            require(describe(stage / "nunj.exe") == record["executable"], "Copy changed")
            stage.rename(folder)
    require({p.name for p in folder.iterdir()} == set(ASSETS), "Unexpected asset list")
    for name, data in files.items():
        require((folder / name).read_bytes() == data, f"Asset mismatch: {name}")
    result = [describe(folder / name) for name in ASSETS]
    require(result[0] == record["executable"], "Asset mismatch: nunj.exe")
    return result


def verify(path):
    record = check_build(path)
    exe = path / "nunj.exe"
    check_architecture(exe)
    dlls = imports(run(dumpbin(), "/nologo", "/dependents", exe))
    print("[PASS] Windows x64. No VC runtime DLL imports.")
    info = properties(exe, record["version"])
    print(f"[PASS] Windows properties. Signature: {info['signature']}")
    print(
        run(
            sys.executable,
            ROOT / "tools/check_release_paths.py",
            exe,
            env=dict(os.environ, CARGO_TARGET_DIR=record["target_dir"]),
        )
    )
    actual = run(exe, "--version", timeout=15)
    expected = f"Nunjari {record['version']} ({record['short']})"
    require(actual == expected, f"Expected {expected}, got {actual}")
    size = record["executable"]["length"]
    previous = record["previous"]
    print(f"[PASS] {actual}, {size:,} B")
    if previous.get("size"):
        difference = size - previous["size"]
        flag = "[REVIEW] " if difference > 0 else ""
        print(
            f"{flag}Size vs {previous['tag']}: {difference:+,} B ({difference / previous['size']:+.2%})"
        )
    require(check_build(path) == record, "Candidate changed during verification")
    info.update(build_sha256=digest(path / "build.json"), imports=dlls, assets=assets(path, record))
    save_json(path / "verification.json", info)
    print(f"[PASS] Four assets in {path / 'assets'}")


def verified_assets(path, record):
    """Require a completed verification of this build and these exact files."""
    report = read_json(path / "verification.json")
    require(report["build_sha256"] == digest(path / "build.json"), "Build record changed")
    folder = path / "assets"
    require(
        {p.name for p in folder.iterdir()} == set(ASSETS)
        and [describe(folder / name) for name in ASSETS] == report["assets"]
        and report["assets"][0] == record["executable"],
        "Verified assets changed",
    )
    return report


def status(path):
    print(f"Candidate: {path}")
    if not (path / "build.json").is_file():
        print("[WAIT] No completed build. Check build.log.")
        return
    record = check_build(path)
    print(f"[PASS] Nunjari {record['version']} ({record['sha']})")
    print(f"[PASS] Build and dependencies. SHA-256 of nunj.exe: {record['executable']['sha256']}")
    if not (path / "verification.json").is_file():
        print("[WAIT] Run verify before measuring idle power.")
        return
    verified_assets(path, record)
    print("[PASS] All four assets match the verification report.")
    for name in (f"release-notes-v{record['version']}.md", "draft.json"):
        if (path / name).is_file():
            print(f"[LOCAL] {path / name}")
