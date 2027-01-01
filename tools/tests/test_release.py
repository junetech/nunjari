"""Test the release tools without Cargo, network access or existing release files."""

from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import release
from release_tools import build, deps, verify
from release_tools.common import TARGET, describe, digest, save_json

REV = "1" * 40
TAG = "nunjari-" + REV[:9]


def package(name="rune", rev=REV, repo=deps.RUNE):
    return {"name": name, "version": "0.0.1", "source": f"git+{repo}?rev={rev}#{rev}"}


class Dependencies(unittest.TestCase):
    def setUp(self):
        self.manifest = {
            "package": {"version": "1.2.3"},
            "dependencies": {"rune": {"git": deps.RUNE, "rev": REV}},
        }
        self.entries = [{"name": "nunjari", "version": "1.2.3"}, package()]

    def test_git_pins_include_dev_dependencies_and_lock_fragments(self):
        self.assertEqual(deps.inventory(self.manifest, self.entries)[0]["revision"], REV)
        for rev in ("main", REV[:8], "2" * 40):
            with self.subTest(rev=rev), self.assertRaises(ValueError):
                spec = {"git": deps.RUNE, "rev": rev}
                deps.inventory(
                    dict(self.manifest, **{"dev-dependencies": {"rune": spec}}), self.entries
                )
        mismatch = package("extra")
        mismatch["source"] = mismatch["source"].split("#")[0] + "#" + "2" * 40
        with self.assertRaises(ValueError):
            deps.inventory(self.manifest, self.entries + [mismatch])

    def test_forbidden_lock_entries(self):
        for extra in (
            package("rune-kit", "2" * 40),
            package("rune-kit", repo="https://other/repo"),
            {"name": "local", "version": "1"},
            {"source": "registry+example", "name": "crate", "version": "1"},
        ):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                deps.inventory(self.manifest, self.entries + [extra])

    def test_annotated_tag_compares_commit_not_tag_object(self):
        ref = f"refs/tags/{TAG}"
        data = {"packages": deps.inventory(self.manifest, self.entries)}
        with patch.object(deps, "git", return_value=f"other\t{ref}\n{REV}\t{ref}^{{}}"):
            self.assertEqual(deps.check_rune_tag(data), TAG)
        with patch.object(deps, "git", return_value=f"{REV}\t{ref}\nother\t{ref}^{{}}"):
            with self.assertRaises(ValueError):
                deps.check_rune_tag(data)

    def test_same_version_different_commit_and_features(self):
        def snapshot(rev, features):
            p = dict(
                package(rev=rev),
                repository=deps.RUNE,
                revision=rev,
                license="MIT",
                features=features,
            )
            return {"packages": [p], "toolchain": "same"}

        new = REV[:-1] + "2"
        report = list(deps.changes(snapshot(REV, ["shared"]), snapshot(new, ["menu", "shared"])))
        self.assertIn(new, report[0])
        self.assertEqual(report[1], "REVIEW rune 0.0.1 features: +menu")

    def test_license_change_across_versions(self):
        old = {"name": "a", "source": "registry+a", "version": "1", "license": "MIT"}
        new = dict(old, version="2", license="Apache-2.0")
        output = list(
            deps.changes(
                {"packages": [old], "toolchain": "same"}, {"packages": [new], "toolchain": "same"}
            )
        )
        self.assertEqual(output, ["Updated a: 1 -> 2", "REVIEW a 2 license: MIT -> Apache-2.0"])


class Checks(unittest.TestCase):
    def test_local_only_builds(self):
        manifest = {
            "profile": {"release": {"lto": "fat", "codegen-units": 1, "trim-paths": "object"}}
        }
        cfg = {"target": {'cfg(all(windows, target_env = "msvc"))': {"rustflags": build.CRT}}}
        build.settings(manifest, cfg, {})
        for name in ("RUSTFLAGS", "CARGO_PROFILE_RELEASE_LTO", "CARGO_ENCODED_RUSTFLAGS"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                build.settings(manifest, cfg, {name: "x"})

    def test_remote_branch_and_tag(self):
        branch = f"{REV}\trefs/heads/main"
        origin = "https://github.com/junetech/nunjari.git"
        with patch.object(build, "git", side_effect=[origin, branch, origin, branch]):
            build.remote(REV, "v1.0.0")
            with self.assertRaises(ValueError):
                build.remote("other", "v1.0.0")
        with patch.object(
            build, "git", side_effect=[origin, branch + f"\n{REV}\trefs/tags/v1.0.0"]
        ):
            with self.assertRaises(ValueError):
                build.remote(REV, "v1.0.0")

    def test_published_versions(self):
        with patch.object(
            build, "run", return_value=json.dumps({"tag_name": "v1.9.0", "assets": []})
        ):
            self.assertEqual(build.published("v1.10.0")["tag"], "v1.9.0")
            with self.assertRaises(ValueError):
                build.published("v1.9.0")

    def test_dirty_or_moved_checkout(self):
        for answers in (["main", REV, " M src/main.rs"], ["main", "other"], ["feature"]):
            with patch.object(build, "git", side_effect=answers), self.assertRaises(ValueError):
                build.clean(REV)

    def test_runtime_imports(self):
        self.assertEqual(verify.imports("DLLs\n  KERNEL32.dll\n"), ["kernel32.dll"])
        for text in ("", "VCRUNTIME140_1.dll", "msvcp140.dll", "api-ms-win-crt-heap-l1-1-0.dll"):
            with self.subTest(text=text), self.assertRaises(ValueError):
                verify.imports(text)


class Files(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.base = Path(folder.name)
        self.path = build.reserve(self.base, "v1.0.0-11111111", False)
        self.exe = self.path / "nunj.exe"
        self.exe.write_bytes(
            b"MZ"
            + bytes(58)
            + (64).to_bytes(4, "little")
            + b"PE\0\0\x64\x86"
            + bytes(18)
            + b"\x0b\x02"
            + b"license\r\n"
        )
        (self.path / "inputs").mkdir()
        for name in verify.TEXTS:
            (self.path / "inputs" / name).write_bytes(b"license\r\n")
            (self.base / name).write_bytes(b"license\r\n")
        inv = self.path / "dependencies.json"
        save_json(inv, {})
        self.record = {
            "sha": REV,
            "tree": "tree",
            "short": REV[:8],
            "version": "1.0.0",
            "profile": "release",
            "target": TARGET,
            "executable": describe(self.exe),
            "texts": [describe(self.path / "inputs" / name) for name in verify.TEXTS],
            "dependencies_sha256": digest(inv),
            "target_dir": str(self.base),
            "previous": {"tag": "v0.9.0", "size": 100},
        }
        save_json(self.path / "build.json", self.record)
        for mock in (
            patch.object(verify, "git", return_value="tree"),
            patch.object(verify.subprocess, "check_output", return_value=b"license\n"),
        ):
            mock.start()
            self.addCleanup(mock.stop)

    def test_preserve_candidates_and_require_explicit_selection(self):
        with self.assertRaises(ValueError):
            build.reserve(self.base, self.path.name, False)
        other = build.reserve(self.base, self.path.name, True)
        self.assertNotEqual(other, self.path)
        with (
            patch.object(release, "git", return_value=REV[:8]),
            patch.object(build, "version", return_value="1.0.0"),
        ):
            with self.assertRaises(ValueError):
                release.candidate(self.base, None)
            self.assertEqual(release.candidate(self.base, self.path), self.path)
        self.assertTrue(self.exe.is_file())

    def test_unknown_architecture(self):
        verify.check_architecture(self.exe)
        self.exe.write_bytes(self.exe.read_bytes().replace(b"\x64\x86", b"\x64\xaa"))
        with self.assertRaises(ValueError):
            verify.check_architecture(self.exe)

    def test_build_records_inputs_and_rejects_checkout_changes(self):
        lock = self.base / "Cargo.lock"
        lock.write_bytes(b"test")
        report = self.base / "report.md"
        report.write_bytes(b"PR checks")
        cache = self.base / "build-cache" / TARGET / "release"
        cache.mkdir(parents=True)
        (cache / "nunj.exe").write_bytes(self.exe.read_bytes())
        record = dict(self.record)
        data = {"lock_sha256": digest(lock)}
        with (
            patch.object(build, "ROOT", self.base),
            patch.object(build, "check", return_value=(record, data)),
            patch.object(build, "clean") as clean,
            patch.object(build, "run", return_value="Nunjari 1.0.0 (11111111)"),
            patch.object(build.subprocess, "run") as cargo,
            redirect_stdout(io.StringIO()),
        ):
            cargo.return_value.returncode = 0
            path = build.build(self.base, True, report)
            self.assertEqual(clean.call_count, 2)
            command = cargo.call_args.args[0]
            self.assertIn("--locked", command)
            self.assertIn("--release", command)
            self.assertNotIn("--features", command)
            self.assertEqual(verify.check_build(path)["pr_checks"]["sha256"], digest(report))
            clean.side_effect = [None, ValueError("HEAD changed")]
            with self.assertRaisesRegex(ValueError, "HEAD changed"):
                build.build(self.base, True)
            self.assertFalse((self.base / (self.path.name + "-3") / "build.json").exists())

    def test_wrong_version_or_dirty_build_never_creates_assets(self):
        with (
            patch.object(verify, "dumpbin", return_value="dumpbin"),
            patch.object(verify, "properties", return_value={"signature": "NotSigned"}),
            patch.object(
                verify, "run", side_effect=["kernel32.dll", "OK", "Nunjari 1.0.0 (11111111-dirty)"]
            ),
            redirect_stdout(io.StringIO()),
            self.assertRaisesRegex(ValueError, "Expected Nunjari"),
        ):
            verify.verify(self.path)
        self.assertFalse((self.path / "assets").exists())
        self.assertFalse((self.path / "verification.json").exists())

    def test_tampered_build_and_inventory(self):
        verify.check_build(self.path)
        for file in (self.exe, self.path / "dependencies.json", self.path / "inputs/LICENSE"):
            original = file.read_bytes()
            file.write_bytes(original + b" ")
            with self.assertRaises(ValueError):
                verify.check_build(self.path)
            file.write_bytes(original)

    def test_license_must_match_both_git_and_the_binary(self):
        license_file = self.path / "inputs/LICENSE"
        license_file.write_bytes(b"license\n")
        with self.assertRaisesRegex(ValueError, "not embedded"):
            verify.assets(self.path, self.record)
        license_file.write_bytes(b"other\n")
        with self.assertRaisesRegex(ValueError, "differs from the recorded"):
            verify.assets(self.path, self.record)

    def test_assemble_and_recheck_without_overwriting(self):
        files = verify.assets(self.path, self.record)
        folder = self.path / "assets"
        self.assertEqual({p.name for p in folder.iterdir()}, set(verify.ASSETS))
        checksum = folder / "nunj.exe.sha256"
        self.assertEqual(checksum.read_bytes(), (digest(self.exe) + "  nunj.exe\r\n").encode())
        self.assertEqual((folder / "LICENSE").read_bytes(), b"license\r\n")
        self.assertEqual(verify.assets(self.path, self.record), files)
        save_json(
            self.path / "verification.json",
            {"build_sha256": digest(self.path / "build.json"), "assets": files},
        )
        with redirect_stdout(io.StringIO()):
            verify.status(self.path)
            for name in verify.ASSETS:
                file = folder / name
                original = file.read_bytes()
                file.write_bytes(b"changed")
                with self.assertRaises(ValueError):
                    verify.status(self.path)
                with self.assertRaises(ValueError):
                    verify.assets(self.path, self.record)
                self.assertEqual(file.read_bytes(), b"changed")
                file.write_bytes(original)
