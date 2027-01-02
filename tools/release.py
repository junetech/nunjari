"""Prepare, upload and verify Nunjari releases. Publishing is always manual."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys

from release_tools import build, deps, download, draft, notes, power, verify
from release_tools.candidate import load as load_candidate
from release_tools.common import ROOT, git, read_json, require


def candidate(base, selected):
    if selected:
        path = selected.resolve()
        require(path.is_dir(), f"Missing candidate folder: {path}")
        return path
    stem = f"v{build.version()}-{git('rev-parse', '--short=8', 'HEAD')}"
    matches = [
        p
        for p in base.glob(stem + "*")
        if p.is_dir() and re.fullmatch(re.escape(stem) + r"(?:-\d+)?", p.name)
    ]
    require(len(matches) <= 1, "Multiple candidates found. Select one with --candidate PATH.")
    return matches[0] if matches else base / stem


def status(path):
    if not path.exists():
        print(f"[WAIT] No build for {path.name}. Run build to create a candidate.")
        return
    manifest = path / "build.json"
    if manifest.is_file():
        record = read_json(manifest)
        # The v0.2.0 archive lists the four assets directly in build.json.
        if "version" not in record:
            require("assets" in record, "Missing build version or archived asset list")
            item = load_candidate(path, archived=True)
            print(f"[REHEARSAL] Nunjari {item.version} ({item.sha}) from {path}")
            print("[PASS] All four assets match the archive. Upload is disabled.")
            print(f"SHA-256 of nunj.exe: {item.checksum}")
            power.status(path, item)
            return
    verify.status(path)
    if manifest.is_file() and (path / "verification.json").is_file():
        power.status(path)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    commands = cli.add_subparsers(dest="action", required=True)
    check = commands.add_parser("check", help="Check the current checkout without building")
    check.add_argument(
        "--pre-merge", action="store_true", help="Defer main, working tree and new version checks"
    )
    compare = commands.add_parser("deps", help="Compare dependencies with a local release tag")
    compare.add_argument("--since", help="Compare against this tag (default: nearest version tag)")
    compare.add_argument("--output", type=Path, help="Write the inventory to a new JSON file")
    for action, summary in (
        ("build", "Check and build a candidate"),
        ("verify", "Inspect a local build and prepare four assets"),
        ("status", "Check saved hashes without running the executable"),
        ("power", "Prepare the idle test or evaluate measurements"),
        ("draft", "Prepare local notes or upload an unpublished draft"),
        ("download", "Verify a public release without signing in"),
    ):
        command = commands.add_parser(action, help=summary, allow_abbrev=False)
        command.add_argument(
            "--root",
            type=Path,
            default=Path.home() / "nunjari-releases",
            help="Directory for candidates and the release build cache",
        )
        if action == "build":
            command.add_argument(
                "--new", action="store_true", help="Keep existing candidates and build another"
            )
            command.add_argument(
                "--checks", type=Path, help="Archive the PR test report (Markdown)"
            )
        else:
            command.add_argument(
                "--candidate", type=Path, help="Path to a trusted local candidate folder"
            )
        if action == "power":
            mode = command.add_mutually_exclusive_group(required=True)
            mode.add_argument(
                "--prepare", action="store_true", help="Create a portable measurement kit"
            )
            mode.add_argument(
                "--import",
                dest="measurement",
                type=Path,
                metavar="MEASUREMENT.JSON",
                help="Archive and evaluate a measurement and its raw.csv",
            )
            mode.add_argument(
                "--replay",
                type=Path,
                metavar="RAW.CSV",
                help="Recalculate historical readings without authorizing upload",
            )
        if action == "draft":
            mode = command.add_mutually_exclusive_group(required=True)
            mode.add_argument(
                "--prepare", action="store_true", help="Create editable notes locally"
            )
            mode.add_argument(
                "--upload", action="store_true", help="Upload or resume a verified draft"
            )
    args = cli.parse_args()
    if args.action == "check":
        build.check(args.pre_merge)
    elif args.action == "deps":
        tag = args.since or deps.base_tag()
        data = deps.snapshot(ROOT)
        deps.report(data, tag)
        if args.output:
            with args.output.open("x", encoding="utf-8") as file:
                json.dump(data, file, indent=2)
                file.write("\n")
    elif args.action == "build":
        base = args.root.resolve()
        require(not base.is_relative_to(ROOT), "Put release files outside the repository")
        if args.checks:
            require(args.checks.is_file(), "Missing PR test report")
        build.build(base, args.new, args.checks)
    elif args.action == "power" and args.replay:
        if power.replay(args.replay)["verdict"] != "pass":
            sys.exit(1)
    else:
        path = candidate(args.root.resolve(), args.candidate)
        if args.action == "verify":
            verify.verify(path)
        elif args.action == "power":
            if args.prepare:
                power.prepare(path)
            elif power.import_result(path, args.measurement)["verdict"] != "pass":
                sys.exit(1)
        elif args.action == "draft":
            if args.prepare:
                notes.prepare(path)
            else:
                draft.upload(path)
        elif args.action == "download":
            download.download(path)
        else:
            status(path)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        sys.exit(f"Release check failed: {error}")
