"""Run the draft and anonymous download workflows against an in-memory GitHub."""

import hashlib
import io
from contextlib import redirect_stdout
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import release
from release_tools import candidate, download, draft, notes, power, verify
from test_power import fixture
from release_tools.common import describe, digest, read_json, save_json, TARGET

SHA = "e" * 40
SOURCE = """## Unreleased

- Outside this release.

## [1.2.3](https://github.com/example)

Download `nunj.exe` for Windows x64.

Read the [guide](../README.md#usage)
before upgrading.

### Fixed

- One line
  of [text](shortcuts.md#keys).
- Another.

```text
## example
[example](a.md)
```

### Breaking changes

- Update your config.

### Known limitations

- No animation.

## 1.2.2
Earlier.
"""


class GitHub:
    def __init__(self):
        self.writes = []
        self.release = None
        self.contents = {}
        self.interrupt = None
        self.tagged = False

    def api(self, endpoint, *, method="GET", payload=None, binary=False, pages=False):
        if method != "GET":
            self.writes.append((method, endpoint))
        if "/commits/" in endpoint:
            return {"sha": SHA}
        if "/git/matching-refs/" in endpoint:
            return [{"ref": "refs/tags/v1.2.3"}] if self.tagged else []
        if pages:
            return [[], [self.release] if self.release else []]
        if endpoint == draft.RELEASES and method == "POST":
            self.release = dict(
                payload,
                id=42,
                assets=[],
                html_url="https://github.com/example",
                upload_url=f"https://uploads.github.com/{draft.RELEASES}/42/assets{{?name,label}}",
            )
        elif endpoint == draft.RELEASES + "/42":
            if method == "PATCH":
                if set(payload) != {"body"}:
                    raise AssertionError("Only the body may change")
                self.release.update(payload)
        elif endpoint.startswith("https://uploads.github.com/") and method == "POST":
            name = endpoint.split("?name=")[1]
            if name == self.interrupt:
                raise OSError("interrupted")
            self.contents[name] = payload
            self.release["assets"].append(
                {
                    "id": len(self.contents),
                    "name": name,
                    "size": len(payload),
                    "state": "uploaded",
                    "browser_download_url": f"{notes.WEB}/releases/download/v1.2.3/{name}",
                    "digest": "sha256:" + hashlib.sha256(payload).hexdigest(),
                }
            )
        elif binary:
            index = int(endpoint.split("/")[-1]) - 1
            return self.contents[self.release["assets"][index]["name"]]
        else:
            raise AssertionError((method, endpoint))
        return self.release


class Transport(unittest.TestCase):
    def test_send_exact_bytes_through_stdin(self):
        data = b"\x00\r\n\xffbinary"
        with patch.object(
            draft.subprocess,
            "run",
            return_value=subprocess.CompletedProcess([], 0, stdout=b'{"id":42}'),
        ) as invoke:
            result = draft.api("https://uploads.github.com/example", method="POST", payload=data)
        self.assertEqual(result["id"], 42)
        command = invoke.call_args.args[0]
        self.assertEqual(command[command.index("--input") + 1], "-")
        self.assertIn(f"Content-Length: {len(data)}", command)
        self.assertIn("Content-Type: application/octet-stream", command)
        self.assertEqual(invoke.call_args.kwargs["input"], data)

    def test_public_download_has_no_credentials_and_checks_length(self):
        with tempfile.TemporaryDirectory() as tmp:
            for data in (b"a", b"abc", b"abcd"):
                response = io.BytesIO(data)
                response.status = 200
                opener = Mock()
                opener.open.return_value = response
                dest = Path(tmp) / str(len(data))
                with patch.object(download, "build_opener", return_value=opener):
                    if len(data) == 3:
                        download.fetch(notes.WEB, 3, dest)
                        self.assertEqual(dest.read_bytes(), data)
                    else:
                        with self.assertRaises(ValueError):
                            download.fetch(notes.WEB, 3, dest)
                request = opener.open.call_args.args[0]
                self.assertFalse(request.has_header("Authorization"))
                self.assertFalse(request.has_header("Cookie"))

    def test_reject_external_redirects_and_protocol_downgrades(self):
        for url in ("http://github.com/a", "https://example.org/a"):
            with self.assertRaises(ValueError):
                download.PublicRedirects().redirect_request(None, None, 302, "", {}, url)


class Release(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = Path(tmp.name)
        self.enterContext(redirect_stdout(io.StringIO()))
        self.hub = GitHub()
        self.api = self.enterContext(patch.object(draft, "api", side_effect=self.hub.api))
        self.enterContext(patch.object(verify, "git", return_value="tree"))
        self.enterContext(patch.object(notes, "git", return_value=SOURCE))
        self.enterContext(
            patch.object(candidate, "git", return_value='[package]\nversion = "1.2.3"')
        )
        assets = self.path / "assets"
        assets.mkdir()
        inputs = self.path / "inputs"
        inputs.mkdir()
        for name in verify.TEXTS:
            (inputs / name).write_bytes(name.encode())
            (assets / name).write_bytes(name.encode())
        for folder in (assets, self.path):
            (folder / "nunj.exe").write_bytes(b"binary")
        save_json(self.path / "dependencies.json", {})
        record = dict(
            sha=SHA,
            short=SHA[:8],
            tree="tree",
            version="1.2.3",
            target=TARGET,
            profile="release",
            executable=describe(self.path / "nunj.exe"),
            previous={"tag": "v1.2.2"},
            texts=[describe(inputs / n) for n in verify.TEXTS],
            dependencies_sha256=digest(self.path / "dependencies.json"),
        )
        save_json(self.path / "build.json", record)
        (assets / "nunj.exe.sha256").write_bytes(verify.checksum(record))
        save_json(
            self.path / "verification.json",
            {
                "build_sha256": digest(self.path / "build.json"),
                "signature": "NotSigned",
                "assets": [describe(assets / n) for n in verify.ASSETS],
            },
        )
        notes.prepare(self.path)
        self.body = self.path / "release-notes-v1.2.3.md"
        self.item = candidate.load(self.path)

    def test_local_notes(self):
        text = self.body.read_text(encoding="utf-8")
        self.assertIn(
            "Read the [guide](" + notes.WEB + "/blob/v1.2.3/README.md#usage) before upgrading.",
            text,
        )
        self.assertIn(
            "- One line of [text]("
            + notes.WEB
            + "/blob/v1.2.3/docs/shortcuts.md#keys).\n- Another.",
            text,
        )
        self.assertIn("```text\n## example\n[example](a.md)\n```", text)
        self.assertLess(text.index("## Breaking changes"), text.index("## Fixed"))
        self.assertIn("compare/v1.2.2...v1.2.3", text)
        self.assertEqual(text.count("Download `nunj.exe`"), 1)
        self.assertNotIn("Outside this release", text)
        self.assertNotIn("Earlier.", text)
        notes.check_body(text, self.item)
        self.body.write_text("my edits")
        with self.assertRaises(ValueError):
            notes.prepare(self.path)
        self.assertEqual(self.body.read_text(), "my edits")
        self.api.assert_not_called()

    def test_incomplete_or_inconsistent_notes(self):
        for text in ("", "## 1.2.3\n```\n"):
            with self.assertRaises(ValueError):
                notes.sections(text, "1.2.3")
        source = "## 1.2.3\n### Added\n- A"
        text = notes.render(self.item, source, "v1.2.2", "Valid")
        self.assertNotIn("unsigned", text)
        for body in (
            text,
            text.replace(notes.INTRO, "Intro").replace(self.item.checksum, "a" * 64),
        ):
            with self.assertRaises(ValueError):
                notes.check_body(body, self.item)

    def test_no_power_validation_means_no_github_requests(self):
        with self.assertRaisesRegex(ValueError, "power"):
            draft.upload(self.path)
        self.api.assert_not_called()

    def test_archived_build_cannot_upload(self):
        record = read_json(self.path / "build.json")
        del record["version"]
        save_json(self.path / "build.json", record)
        with self.assertRaisesRegex(ValueError, "Archived"):
            draft.upload(self.path)
        self.api.assert_not_called()

    def status(self):
        output = io.StringIO()
        with redirect_stdout(output), patch.object(
            sys, "argv", ["release.py", "status", "--candidate", str(self.path)]
        ):
            release.main()
        return output.getvalue()

    def use_archive(self):
        report = self.path / "verification.json"
        assets = read_json(report)["assets"]
        report.unlink()
        save_json(
            self.path / "build.json",
            dict(sha=SHA, tree="tree", profile="release", assets=assets),
        )

        def archive_git(command, *_):
            return "tree" if command == "rev-parse" else '[package]\nversion = "1.2.3"'

        self.enterContext(patch.object(candidate, "git", side_effect=archive_git))

    def test_archive_status_checks_power_without_authorizing_upload(self):
        self.use_archive()
        output = self.status()
        self.assertIn("[REHEARSAL]", output)
        self.assertIn(self.item.checksum, output)
        self.assertIn("No idle power measurement", output)
        self.assertNotIn("Run verify", output)
        result = self.allow_power()
        self.assertFalse(result["eligible"])
        output = self.status()
        self.assertIn("Idle power: pass", output)
        self.assertIn("does not authorize an upload", output)
        with self.assertRaisesRegex(ValueError, "Archived"):
            draft.upload(self.path)
        self.api.assert_not_called()
        (power.attempts(self.path)[0] / "raw.csv").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "evidence changed"):
            self.status()

    def test_archive_status_checks_assets_even_before_measurement(self):
        self.use_archive()
        (self.path / "assets/nunj.exe").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "Archived asset changed"):
            self.status()

    def test_missing_version_does_not_make_a_build_an_archive(self):
        record = read_json(self.path / "build.json")
        del record["version"]
        save_json(self.path / "build.json", record)
        with self.assertRaisesRegex(ValueError, "Missing build version"):
            self.status()

    def test_current_build_still_requires_verification(self):
        self.allow_power()
        self.assertIn("Idle power: pass", self.status())
        (self.path / "verification.json").unlink()
        output = self.status()
        self.assertIn("Run verify", output)
        self.assertNotIn("[REHEARSAL]", output)
        self.assertNotIn("Idle power: pass", output)

    def test_changed_body_checksum_blocks_upload(self):
        self.allow_power()
        self.body.write_text(
            self.body.read_text(encoding="utf-8").replace(self.item.checksum, "a" * 64),
            encoding="utf-8",
        )
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            draft.upload(self.path)
        self.api.assert_not_called()

    def allow_power(self):
        self.enterContext(patch.object(power, "sample", return_value=b"PDF"))
        return power.import_result(self.path, fixture(self.path, self.item))

    def test_incomplete_transfer_blocks_an_earlier_pass_before_github_access(self):
        first = self.allow_power()
        second = fixture(self.path, self.item, [first["measurement_sha256"]])
        raw = second.with_name("raw.csv")
        raw.unlink()
        with self.assertRaises(FileNotFoundError):
            power.import_result(self.path, second)
        with self.assertRaisesRegex(ValueError, "Incomplete transfer"):
            draft.upload(self.path)
        self.api.assert_not_called()

    def test_unreadable_measurement_blocks_an_earlier_pass_until_retransmission(self):
        first = self.allow_power()
        second = fixture(self.path, self.item, [first["measurement_sha256"]])
        original = second.read_bytes()
        second.write_bytes(original[:40])
        with self.assertRaisesRegex(ValueError, "Unreadable measurement.json"):
            power.import_result(self.path, second)
        self.assertEqual(len(power.attempts(self.path)), 1)
        power.import_result(self.path, power.attempts(self.path)[0] / "measurement.json")
        with self.assertRaisesRegex(ValueError, "Incomplete transfer"):
            self.status()
        with self.assertRaisesRegex(ValueError, "Incomplete transfer"):
            draft.upload(self.path)
        self.api.assert_not_called()
        second.write_bytes(original)
        power.import_result(self.path, second)
        power.require_pass(self.path, self.item)

    def test_failed_or_unrelated_measurements_never_write(self):
        self.enterContext(patch.object(power, "sample", return_value=b"PDF"))
        history = []
        for extra, verdict in (
            ({0: 25000000001}, "remeasure"),
            ({1: 1}, "fail"),
            ({2: 1}, "fail"),
            ({}, "invalid"),
        ):
            source = fixture(self.path, self.item, history, extra)
            if not extra:
                data = read_json(source)
                data["files"]["after"]["nunj.exe"]["sha256"] = "x"
                save_json(source, data)
            history.append(digest(source))
            result = power.import_result(self.path, source)
            self.assertEqual(result["verdict"], verdict)
            with self.assertRaises(ValueError):
                draft.upload(self.path)
        self.api.assert_not_called()

    def test_inputs_rechecked_before_writing(self):
        result = self.allow_power()

        def change_result(endpoint, **kwargs):
            result["verdict"] = "fail"
            save_json(self.path / "power-result.json", result)
            return self.hub.api(endpoint, **kwargs)

        self.api.side_effect = change_result
        with self.assertRaisesRegex(ValueError, "power"):
            draft.upload(self.path)
        self.assertEqual(self.hub.writes, [])
        (self.path / "assets/nunj.exe").write_bytes(b"changed")
        with self.assertRaises(ValueError):
            draft.upload(self.path)
        self.assertEqual(self.hub.writes, [])

    def test_conflicts_prevent_creation(self):
        self.allow_power()
        self.hub.tagged = True
        with self.assertRaisesRegex(ValueError, "already exists"):
            draft.upload(self.path)
        self.hub.tagged = False
        self.hub.release = {"tag_name": "v1.2.3"}
        with self.assertRaisesRegex(ValueError, "already exists"):
            draft.upload(self.path)
        self.assertEqual(self.hub.writes, [])

    def test_resume_and_edit(self):
        self.allow_power()
        self.hub.interrupt = "LICENSE"
        with self.assertRaisesRegex(OSError, "interrupted"):
            draft.upload(self.path)
        self.assertEqual(read_json(self.path / "draft.json")["id"], 42)
        self.assertEqual(len(self.hub.contents), 2)
        self.hub.interrupt = None
        self.hub.writes.clear()
        draft.upload(self.path)
        self.assertEqual(len(self.hub.writes), 2)
        self.assertEqual(set(self.hub.contents), set(verify.ASSETS))
        self.assertTrue(self.hub.release["draft"])
        self.assertEqual(self.hub.release["target_commitish"], SHA)
        self.hub.writes.clear()
        draft.upload(self.path)
        self.assertEqual(self.hub.writes, [])
        self.body.write_text("Updated.\n\n" + self.hub.release["body"], encoding="utf-8")
        draft.upload(self.path)
        self.assertEqual(self.hub.writes, [("PATCH", draft.RELEASES + "/42")])
        self.assertTrue(self.hub.release["body"].startswith("Updated."))

    def test_never_replace_existing_files_or_external_edits(self):
        self.allow_power()
        draft.upload(self.path)
        self.hub.writes.clear()
        for key, value in (
            ("draft", False),
            ("target_commitish", "other"),
            ("body", "Manual edit"),
            ("upload_url", "https://example.com/"),
        ):
            old = self.hub.release[key]
            self.hub.release[key] = value
            with self.assertRaises(ValueError):
                draft.upload(self.path)
            self.hub.release[key] = old
        self.hub.contents["nunj.exe"] = b"other!"
        with self.assertRaisesRegex(ValueError, "differs"):
            draft.upload(self.path)
        self.assertEqual(self.hub.writes, [])

    def test_lightweight_and_annotated_tags(self):
        obj = {"object": {"type": "commit", "sha": SHA}}
        for chain in ([obj], [{"object": {"type": "tag", "sha": "a" * 40}}, obj]):
            with patch.object(download, "metadata", side_effect=chain):
                self.assertEqual(download.tag_commit("v1.2.3"), SHA)

    def test_public_download_checks_contents_and_keeps_the_previous_report(self):
        self.allow_power()
        draft.upload(self.path)
        self.hub.release.update(
            draft=False,
            published_at="2027-01-01T00:00:00Z",
            html_url=notes.WEB + "/releases/tag/v1.2.3",
        )

        def fetch(url, limit, destination=None):
            if destination:
                destination.write_bytes(self.hub.contents[destination.name])

        self.enterContext(patch.object(download, "metadata", return_value=self.hub.release))
        tag = self.enterContext(patch.object(download, "tag_commit", return_value=SHA))
        self.enterContext(patch.object(download, "fetch", side_effect=fetch))
        self.api.reset_mock()
        download.download(self.path)
        reports = list((self.path / "downloads").glob("*/report.md"))
        self.assertEqual(len(reports), 1)
        self.assertIn(self.item.checksum, reports[0].read_text(encoding="utf-8"))
        self.hub.contents["nunj.exe"] = b"other!"
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            download.download(self.path)
        tag.return_value = "wrong"
        with self.assertRaisesRegex(ValueError, "another commit"):
            download.download(self.path)
        self.assertEqual(list((self.path / "downloads").glob("*/report.md")), reports)
        self.api.assert_not_called()
