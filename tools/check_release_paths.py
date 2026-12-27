"""Check a Windows release executable for paths from the build machine."""

import argparse
import os
from pathlib import Path
import sys


def local_paths():
    home = Path.home()
    yield home
    yield Path(__file__).resolve().parents[1]
    yield Path(os.environ.get("CARGO_HOME", home / ".cargo")).resolve()
    yield Path(os.environ.get("RUSTUP_HOME", home / ".rustup")).resolve()
    if "CARGO_TARGET_DIR" in os.environ:
        yield Path(os.environ["CARGO_TARGET_DIR"]).resolve()


def check_paths(exe):
    data = exe.read_bytes().lower()
    for path in local_paths():
        for spelling in (str(path), path.as_posix()):
            for encoding in ("utf-8", "utf-16-le"):
                if spelling.encode(encoding).lower() in data:
                    sys.exit(f"Do not publish {exe.name}. It contains a local path under {path}.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="path to the built nunj.exe")
    args = parser.parse_args()
    check_paths(args.exe)
    print(f"No matching local paths found in {args.exe}.")
