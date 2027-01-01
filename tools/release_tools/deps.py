"""Compare locked sources and Windows build features, including build dependencies."""

from collections import defaultdict
import json
from pathlib import Path
import re
import tempfile
from urllib.parse import parse_qs, urlsplit

from .common import TARGET, digest, git, read_toml, require, run

RUNE = "https://github.com/junetech/rune"
SHA = r"[a-f0-9]{40}"


def base_tag():
    return git("describe", "--tags", "--abbrev=0", "--match", "v[0-9]*", "--exclude", "v*-*")


def inventory(manifest, packages):
    """Validate every lock entry, including packages inactive on Windows."""
    rows = []
    sources = defaultdict(set)
    root = manifest["package"]
    local = [p for p in packages if "source" not in p]
    require(
        [(p["name"], p["version"]) for p in local] == [("nunjari", root["version"])],
        "Unexpected path dependency or incorrect Nunjari version in Cargo.lock",
    )
    for package in packages:
        name, source = package["name"], package.get("source")
        if not source:
            continue
        row = {"name": name, "version": package["version"], "source": source}
        if source.startswith("registry+"):
            checksum = package.get("checksum", "")
            require(re.fullmatch(r"[0-9a-f]{64}", checksum), f"Missing or invalid checksum: {name}")
            row["checksum"] = checksum
        else:
            require(source.startswith("git+https://"), f"Unexpected source for {name}: {source}")
            url = urlsplit(source[4:])
            repo = url._replace(query="", fragment="").geturl()
            rev = url.fragment
            require(
                re.fullmatch(SHA, rev) and parse_qs(url.query) == {"rev": [rev]},
                f"{name}: expected a full Git rev matching the locked commit",
            )
            require(not url.username and not url.password, f"{name}: use a public Git URL")
            sources[repo].add(rev)
            row.update(repository=repo, revision=rev)
        rows.append(row)

    sections = [manifest, *manifest.get("target", {}).values()]
    for section in sections:
        for group in ("dependencies", "dev-dependencies", "build-dependencies"):
            for alias, spec in section.get(group, {}).items():
                if isinstance(spec, str):
                    continue
                name = spec.get("package", alias)
                require("path" not in spec, f"Local path for {name}")
                if "git" in spec:
                    repo, rev = spec["git"], spec.get("rev", "")
                    require(
                        re.fullmatch(SHA, rev)
                        and any(
                            r["name"] == name
                            and r.get("repository") == repo
                            and r["revision"] == rev
                            for r in rows
                        ),
                        f"{name}: Git URL or full rev differs from Cargo.lock",
                    )
    rune = [p for p in rows if p["name"] == "rune" or p["name"].startswith("rune-")]
    require(
        len(sources[RUNE]) == 1 and all(p.get("repository") == RUNE for p in rune),
        "Rune packages must use one revision of the fork",
    )
    return rows


def snapshot(root):
    manifest = read_toml(root / "Cargo.toml")
    lock = root / "Cargo.lock"
    rows = inventory(manifest, read_toml(lock)["package"])
    where = ["--locked", "--manifest-path", root / "Cargo.toml"]
    # Include optional packages such as rune-preview in the license inventory.
    metadata = json.loads(
        run("cargo", "metadata", *where, "--all-features", "--format-version", "1")
    )
    licenses = {
        (p["name"], p["version"], p["source"]): p["license"] or p["license_file"]
        for p in metadata["packages"]
    }
    # Cargo metadata includes features used only by tests, such as Rune's headless mode.
    # Use cargo tree to collect host and target features for the release build.
    tree = run(
        "cargo",
        "tree",
        *where,
        "--target",
        TARGET,
        "--edges",
        "normal,build",
        "--prefix",
        "none",
        "--format",
        "{p}|{f}",
    )
    by_name = defaultdict(list)
    for row in rows:
        key = row["name"], row["version"], row["source"]
        require(key in licenses, f"Cargo metadata differs from Cargo.lock for {row['name']}")
        row["license"] = licenses[key]
        by_name[key[:2]].append(row)
    for line in tree.splitlines():
        package, features = line.removesuffix(" (*)").rsplit("|", 1)
        name, version = package.split()[:2]
        if name == "nunjari":
            require(
                "capture-ui" not in features.split(","), "Disable capture-ui for release builds"
            )
            continue
        matches = by_name[name, version.removeprefix("v")]
        require(len(matches) == 1, f"Cannot uniquely identify {package} in Cargo.lock")
        row = matches[0]
        row["features"] = sorted(
            set(row.get("features", [])) | set(filter(None, features.split(",")))
        )
    return {
        "target": TARGET,
        "toolchain": read_toml(root / "rust-toolchain.toml")["toolchain"]["channel"],
        "lock_sha256": digest(lock),
        "packages": rows,
    }


def previous(tag):
    require(re.fullmatch(r"v\d+\.\d+\.\d+", tag), f"Expected a release tag, got {tag}")
    # A placeholder for the single binary lets Cargo read the old manifest
    # without checking out or building the previous release.
    with tempfile.TemporaryDirectory(prefix="nunjari-deps-") as tmp:
        root = Path(tmp)
        for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
            (root / name).write_text(
                git("show", f"refs/tags/{tag}:{name}") + "\n", encoding="utf-8", newline="\n"
            )
        (root / "src").mkdir()
        (root / "src/main.rs").touch()
        return snapshot(root)


def revisions(data):
    return {(r["repository"], r["revision"]) for r in data["packages"] if "revision" in r}


def check_rune_tag(data):
    rev = next(rev for repo, rev in revisions(data) if repo == RUNE)
    tag = "nunjari-" + rev[:9]
    ref = "refs/tags/" + tag
    refs = git("ls-remote", "--tags", RUNE, ref, ref + "^{}")
    targets = {name: sha for sha, name in (line.split() for line in refs.splitlines())}
    require(
        targets.get(ref + "^{}", targets.get(ref)) == rev, f"Missing or incorrect Rune tag {tag}"
    )
    return tag


def changes(old, new):
    if old["toolchain"] != new["toolchain"]:
        yield f"Toolchain: {old['toolchain']} -> {new['toolchain']}"
    before, after = revisions(old), revisions(new)
    for repo in sorted({repo for repo, _ in before | after}):
        a = sorted(rev for url, rev in before if url == repo)
        b = sorted(rev for url, rev in after if url == repo)
        label = "Git" if a else "REVIEW new Git source"
        if a == b:
            yield f"{label} {repo}: {', '.join(a)} (unchanged)"
        else:
            yield f"{label} {repo}: {', '.join(a) or '-'} -> {', '.join(b) or '-'}"

    def index(data):
        groups = defaultdict(dict)
        for p in data["packages"]:
            key = p["name"], p.get("repository", p["source"])
            groups[key][p["version"]] = p
        return groups

    a, b = index(old), index(new)
    for key in sorted(a.keys() | b.keys()):
        name, _ = key
        left, right = a[key], b[key]
        pairs = [(v, v) for v in sorted(left.keys() & right.keys())]
        removed = sorted(left.keys() - right.keys())
        added = sorted(right.keys() - left.keys())
        if len(removed) == len(added) == 1:
            yield f"Updated {name}: {removed[0]} -> {added[0]}"
            pairs.append((removed[0], added[0]))
        else:
            for v in removed:
                yield f"Removed {name} {v}"
            for v in added:
                yield f"Added {name} {v} ({right[v]['license']})"
        for v1, v2 in pairs:
            p, q = left[v1], right[v2]
            label = f"REVIEW {name} {v2}"
            if p["license"] != q["license"]:
                yield f"{label} license: {p['license']} -> {q['license']}"
            if v1 == v2 and p.get("checksum") != q.get("checksum"):
                yield f"{label} checksum changed"
            if p.get("features") != q.get("features"):
                old_features = set(p.get("features", []))
                new_features = set(q.get("features", []))
                diff = ["+" + f for f in sorted(new_features - old_features)]
                diff += ["-" + f for f in sorted(old_features - new_features)]
                if "features" not in p or "features" not in q:
                    diff.append("enabled" if "features" in q else "disabled")
                yield f"{label} features: {' '.join(diff)}"


def report(current, tag):
    rows = current["packages"]
    print(
        f"{len(rows)} locked dependencies, {sum('features' in p for p in rows)} "
        f"in the Windows build graph. Comparing with {tag}."
    )
    versions = defaultdict(set)
    for p in rows:
        versions[p["name"]].add(p["version"])
    for name, values in sorted(versions.items()):
        if len(values) > 1:
            print(f"Multiple versions of {name}: {', '.join(sorted(values))}")
    for line in changes(previous(tag), current):
        print(line)
