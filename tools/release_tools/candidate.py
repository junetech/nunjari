"""Read a verified build or an archived release for a rehearsal."""

from dataclasses import dataclass
import re
import tomllib

from . import verify
from .common import describe, git, read_json, require

VERSION = r"\d+\.\d+\.\d+"


@dataclass(frozen=True)
class Candidate:
    version: str
    sha: str
    files: dict

    @property
    def tag(self):
        return "v" + self.version

    @property
    def title(self):
        return "Nunjari " + self.version

    @property
    def checksum(self):
        return self.files["nunj.exe"]["sha256"]

    @property
    def filename(self):
        return f"release-notes-{self.tag}.md"


def check_checksum(data, sha):
    require(data.splitlines() == [f"{sha}  nunj.exe".encode("ascii")], "Wrong nunj.exe.sha256")


def load(path, *, archived=False):
    # v0.2.0 predates verification.json. Never accept its shorter record for uploading.
    record = read_json(path / "build.json")
    sha = record["sha"]
    require(re.fullmatch("[0-9a-f]{40}", sha), "Invalid build commit")
    version = tomllib.loads(git("show", f"{sha}:Cargo.toml"))["package"]["version"]
    require(re.fullmatch(VERSION, version), "Invalid release version")
    legacy = "version" not in record
    if legacy:
        require(archived, "Archived candidates cannot be uploaded")
        require(
            record["profile"] == "release" and git("rev-parse", sha + "^{tree}") == record["tree"],
            "Invalid archived build",
        )
        assets = record["assets"]
    else:
        require(
            verify.check_build(path) == record and version == record["version"],
            "Version or build record changed",
        )
        assets = verify.verified_assets(path, record)["assets"]
    files = {item["name"]: item for item in assets}
    require(
        len(assets) == len(verify.ASSETS) and set(files) == set(verify.ASSETS),
        "Expected exactly four release assets",
    )
    if legacy:
        for name, expected in files.items():
            require(describe(path / "assets" / name) == expected, f"Archived asset changed: {name}")
    result = Candidate(version, sha, files)
    check_checksum((path / "assets/nunj.exe.sha256").read_bytes(), result.checksum)
    return result
