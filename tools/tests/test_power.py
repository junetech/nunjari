"""Counter boundaries, measurement records and repeat attempts."""

from contextlib import redirect_stdout
from copy import deepcopy
import csv
from datetime import datetime, timedelta, timezone
from fractions import Fraction
import io
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from release_tools import candidate, power
from release_tools.common import describe, digest, read_json, save_json


def fixture(path, item, history=(), extra=None):
    folder = path / f"input-{len(history)}"
    folder.mkdir()
    plan = power.package(path, item)
    condition = dict(
        scheme="balanced",
        overlay="efficiency",
        ac_line=1,
        battery_present=False,
        battery_saver=False,
        remote_session=False,
        display_state=1,
        display_changed=False,
        last_input_ms=123,
        busy=[],
        brightness=None,
        unavailable={"brightness": "unsupported"},
        network=["Ethernet"],
        resolution=[1920, 1080],
    )
    segments = []
    for i, state in enumerate("ABCABCA"):
        start = datetime(2027, 1, 1, tzinfo=timezone.utc) + timedelta(seconds=i * 210)
        segments.append(
            dict(
                index=i + 1,
                state=state,
                start=start.isoformat(),
                end=(start + timedelta(seconds=180)).isoformat(),
                time0=i * 210000,
                time1=i * 210000 + 180000,
                energy0=i * 150000000000,
                energy1=i * 150000000000 + 100000000000 + (extra or {}).get(i, 0),
                iconic=None if state == "A" else state == "C",
                app_cpu_100ns=None if state == "A" else 0,
                system_cpu=dict(logical_processors=4, busy_100ns=0, total_100ns=1000),
                last_input_ms=123,
                display_state=1,
            )
        )
    raw = folder / "raw.csv"
    with raw.open("w", encoding="utf-8", newline="") as f:
        writer = csv.DictWriter(f, ["state", "end", *power.COUNTERS], extrasaction="ignore")
        writer.writeheader()
        writer.writerows(segments)
    data = dict(
        schema=plan["schema"],
        candidate=plan["candidate"],
        method=plan["method"],
        exit_code=0,
        attempt=dict(
            number=len(history) + 1, previous=list(history), reason="test" if history else ""
        ),
        before=condition,
        after=deepcopy(condition),
        segments=segments,
        reader_stops=[dict(after_segment=i, method="closed", exit_code=0) for i in (3, 6)],
        files=dict(before=plan["files"], after=deepcopy(plan["files"]), raw=describe(raw)),
    )
    save_json(folder / "measurement.json", data)
    return folder / "measurement.json"


class Power(unittest.TestCase):
    def setUp(self):
        self.path = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(redirect_stdout(io.StringIO()))
        self.enterContext(patch.object(power, "sample", return_value=b"PDF"))
        save_json(self.path / "build.json", dict(version="1.2.3"))
        assets = self.path / "assets"
        assets.mkdir()
        (assets / "nunj.exe").write_bytes(b"program")
        self.item = candidate.Candidate(
            "1.2.3", "e" * 40, {"nunj.exe": describe(assets / "nunj.exe")}
        )
        self.enterContext(patch.object(candidate, "load", return_value=self.item))

    def test_kit_preserves_existing_files(self):
        power.prepare(self.path)
        kit = self.path / "power"
        self.assertEqual((kit / "paper.pdf").read_bytes(), b"PDF")
        self.assertEqual((kit / "nunj.exe").read_bytes(), b"program")
        power.prepare(self.path)
        (kit / "measure.ps1").write_text("modified")
        with self.assertRaises(ValueError):
            power.prepare(self.path)
        self.assertEqual((kit / "measure.ps1").read_text(), "modified")

    def test_power_limits_use_exact_counters(self):
        # 25 billion pWh in 180 seconds is exactly half a watt.
        values = [Fraction(2)] * 7
        values[0] += Fraction(1, 2)
        values[1] = values[2] = Fraction(8, 3)
        for i in (4, 5):
            values[i] = Fraction(8, 3)
        result = power.summarize(values, [])
        self.assertEqual(result["range_a"], "1/2")
        self.assertEqual(result["increase_b"], "1/2")
        self.assertEqual(result["verdict"], "pass")
        values[2] += Fraction(1, 10**15)
        self.assertEqual(power.summarize(values, [])["verdict"], "fail")
        values[0] += Fraction(1, 10**15)
        self.assertEqual(power.summarize(values, [])["verdict"], "remeasure")

    @unittest.skipUnless(sys.platform == "win32" and shutil.which("pwsh"), "Needs PowerShell 7")
    def test_windows_diagnostics(self):
        script = Path(__file__).with_name("probe.ps1")
        subprocess.run(
            ["pwsh", "-NoProfile", "-NonInteractive", "-File", script],
            check=True,
            timeout=30,
        )

    def test_one_busy_logical_processor_counts_as_100_percent(self):
        for count in (4, 24):
            for busy in (0, 20, 100, 150, count * 100):
                cpu = dict(logical_processors=count, busy_100ns=busy, total_100ns=100 * count)
                self.assertEqual(power.one_cpu_percent(cpu), busy)
        self.assertIsNone(power.one_cpu_percent(dict(busy_100ns=10, total_100ns=100)))

    def test_cpu_load_and_shutdown_are_advisory(self):
        source = fixture(self.path, self.item)
        data = read_json(source)
        for seg in data["segments"]:
            # This rounds to 20.00% but falls below the warning threshold.
            seg["system_cpu"] = dict(
                logical_processors=4, busy_100ns=49999, total_100ns=1000000, one_cpu_percent=20
            )
        data["segments"][2]["system_cpu"] = dict(
            logical_processors=24, busy_100ns=10, total_100ns=1200, one_cpu_percent=0
        )
        data["segments"][4]["system_cpu"] = dict(unavailable="GetSystemTimes failed")
        data["reader_stops"] = [
            dict(after_segment=3, method="closed", exit_code=0),
            dict(after_segment=6, method="killed", exit_code=-1),
        ]
        save_json(source, data)
        result = power.import_result(self.path, source)
        self.assertEqual(result["verdict"], "pass")
        self.assertTrue(result["eligible"])
        self.assertEqual(len(result["warnings"]), 3)
        self.assertEqual(result["cpu_warning_percent"], 20)
        self.assertIn("Segment 3 (C): system CPU usage averaged 20.00%", result["warnings"][0])
        self.assertIn("Segment 5 (B): system CPU usage unavailable", result["warnings"][1])
        self.assertIn("Run 2", result["warnings"][2])
        power.require_pass(self.path, self.item)

        second = fixture(self.path, self.item, [digest(source)], {2: 1})
        repeat = read_json(second)
        repeat["segments"][2]["system_cpu"] = dict(
            logical_processors=4, busy_100ns=100, total_100ns=100
        )
        save_json(second, repeat)
        failed = power.import_result(self.path, second)
        self.assertEqual(failed["verdict"], "fail")
        self.assertFalse(failed["eligible"])

    def test_previous_warning_threshold_preserves_evidence(self):
        source = fixture(self.path, self.item)
        data = read_json(source)
        data["segments"][0]["system_cpu"]["busy_100ns"] = 35  # 14% of one logical processor
        save_json(source, data)
        saved = power.import_result(self.path, source)
        self.assertEqual(saved["warnings"], [])
        del saved["cpu_warning_percent"]
        saved["warnings"] = ["Segment 1 (A): system CPU usage averaged 14.00% of one logical processor"]
        copies = [p / "power-result.json" for p in (self.path, power.attempts(self.path)[0])]
        for file in copies:
            save_json(file, saved)
        current = power.latest(self.path, self.item)
        self.assertEqual(current["warnings"], [])
        self.assertTrue(current["eligible"])
        for file in copies:
            self.assertEqual(read_json(file), saved)
            save_json(file, dict(saved, warnings=[]))
        with self.assertRaisesRegex(ValueError, "evidence changed"):
            power.latest(self.path, self.item)

    def test_missing_diagnostics_warn_without_blocking_upload(self):
        source = fixture(self.path, self.item)
        data = read_json(source)
        self.assertEqual(list(power.diagnostic_warnings(data)), [])
        del data["segments"][0]["system_cpu"]
        data["reader_stops"].pop()
        save_json(source, data)
        result = power.import_result(self.path, source)
        self.assertEqual(len(result["warnings"]), 2)
        self.assertIn("Segment 1 (A)", result["warnings"][0])
        self.assertIn("exit records", result["warnings"][1])
        power.require_pass(self.path, self.item)

    def test_corrupt_or_incomplete_evidence(self):
        source = fixture(self.path, self.item)
        original = read_json(source)
        for target, key, value in (
            (["segments", 2], "iconic", False),
            (["segments", 1], "iconic", True),
            (["segments", 3], "last_input_ms", 124),
            (["segments", 3], "energy0", 1),
            (["segments", 1], "start", "2026-01-01T00:00:00+00:00"),
            (["after"], "overlay", "other"),
            (["before"], "busy", ["cargo"]),
            (["before"], "display_state", 0),
            (["after"], "display_changed", True),
            (["before"], "remote_session", True),
            (["after"], "ac_line", 0),
            (["files", "before", "paper.pdf"], "length", 999),
            (["files", "after", "nunj.exe"], "sha256", "x"),
            (["files", "after", "measure.ps1"], "sha256", "x"),
            (["candidate"], "sha", "x"),
            (["method"], "measure_ms", 60_000),
            ([], "exit_code", 1),
            (["attempt"], "previous", ["x"]),
        ):
            with self.subTest(target=target, key=key):
                data = deepcopy(original)
                obj = data
                for step in target:
                    obj = obj[step]
                obj[key] = value
                save_json(source, data)
                result = power.evaluate(self.path, self.item, source.parent, [])
                self.assertEqual(result["verdict"], "invalid")
                self.assertFalse(result["eligible"])

    def test_latest_attempt_and_archived_inputs_control_upload(self):
        first = fixture(self.path, self.item)
        a = power.import_result(self.path, first)
        self.assertEqual(a["missing_conditions"], ["brightness"])
        power.require_pass(self.path, self.item)
        self.assertEqual(power.import_result(self.path, first), a)
        self.assertEqual(len(power.attempts(self.path)), 1)
        second = fixture(self.path, self.item, [digest(first)], {2: 1})
        b = power.import_result(self.path, second)
        self.assertEqual(b["verdict"], "fail")
        self.assertEqual(len(power.attempts(self.path)), 2)
        save_json(self.path / "power-result.json", a)
        with self.assertRaises(ValueError):
            power.require_pass(self.path, self.item)

    def test_import_in_measurement_order_after_attempt_two_arrives_first(self):
        first = fixture(self.path, self.item)
        second = fixture(self.path, self.item, [digest(first)])
        with self.assertRaisesRegex(ValueError, "attempt 1 first"):
            power.import_result(self.path, second)
        self.assertEqual(power.attempts(self.path), [])
        self.assertFalse((self.path / "power-result.json").exists())
        power.import_result(self.path, first)
        with self.assertRaisesRegex(ValueError, "Incomplete transfer"):
            power.require_pass(self.path, self.item)
        power.import_result(self.path, second)
        power.require_pass(self.path, self.item)
        with self.assertRaises(ValueError):
            power.import_result(self.path, first)
        self.assertEqual(len(power.attempts(self.path)), 2)

    def test_wrong_candidate_or_history_does_not_claim_an_attempt(self):
        first = fixture(self.path, self.item)
        power.import_result(self.path, first)
        second = fixture(self.path, self.item, [digest(first)])
        original = read_json(second)
        for field, key, value in (
            ("candidate", "sha", "a" * 40),
            ("attempt", "previous", ["a" * 64]),
            ("attempt", "number", 3),
            ("attempt", "reason", "  "),
        ):
            with self.subTest(key=key):
                data = deepcopy(original)
                data[field][key] = value
                save_json(second, data)
                with self.assertRaises(ValueError):
                    power.import_result(self.path, second)
                self.assertEqual(len(power.attempts(self.path)), 1)
                self.assertFalse(power.pending_transfer(self.path, [digest(first)]))
        save_json(second, original)
        power.import_result(self.path, second)
        power.require_pass(self.path, self.item)

    def test_out_of_order_attempt_from_another_sequence_cannot_block_this_one(self):
        first = fixture(self.path, self.item)
        unrelated = fixture(self.path, self.item, ["b" * 64])
        with self.assertRaisesRegex(ValueError, "attempt 1 first"):
            power.import_result(self.path, unrelated)
        power.import_result(self.path, first)
        power.require_pass(self.path, self.item)
        self.assertFalse(list((self.path / "power-history").glob("pending-*")))

    def test_first_trial_marker_only_blocks_missing_attempts(self):
        first = fixture(self.path, self.item)
        power.import_result(self.path, first)
        root = self.path / "power-history"
        (root / "pending-000001").touch()
        power.require_pass(self.path, self.item)
        (root / "pending-000002").touch()
        with self.assertRaisesRegex(ValueError, "Incomplete transfer"):
            power.require_pass(self.path, self.item)
        power.import_result(self.path, fixture(self.path, self.item, [digest(first)]))
        self.assertFalse(list(root.glob("pending-*")))

    def test_two_out_of_order_sequences_do_not_replace_each_others_markers(self):
        first = fixture(self.path, self.item)
        second = fixture(self.path, self.item, [digest(first)])
        good = second.read_bytes()
        with self.assertRaisesRegex(ValueError, "attempt 1 first"):
            power.import_result(self.path, second)
        foreign = read_json(second)
        foreign["attempt"]["previous"] = ["b" * 64]
        save_json(second, foreign)
        with self.assertRaisesRegex(ValueError, "attempt 1 first"):
            power.import_result(self.path, second)
        power.import_result(self.path, first)
        with self.assertRaisesRegex(ValueError, "Incomplete transfer"):
            power.require_pass(self.path, self.item)
        second.write_bytes(good)
        power.import_result(self.path, second)
        power.require_pass(self.path, self.item)

    def test_retry_a_truncated_copy_without_counting_an_extra_attempt(self):
        first = fixture(self.path, self.item)
        power.import_result(self.path, first)
        summary = self.path / "power-result.json"
        before = summary.read_bytes()
        second = fixture(self.path, self.item, [digest(first)], {2: 1})
        raw = second.with_name("raw.csv")
        contents = raw.read_bytes()
        raw.write_bytes(contents[:-4])
        with self.assertRaisesRegex(ValueError, "raw.csv"):
            power.import_result(self.path, second)
        self.assertEqual(len(power.attempts(self.path)), 1)
        self.assertEqual(summary.read_bytes(), before)
        with self.assertRaisesRegex(ValueError, "Incomplete transfer"):
            power.require_pass(self.path, self.item)
        raw.write_bytes(contents)
        self.assertEqual(power.import_result(self.path, second)["verdict"], "fail")
        self.assertEqual(len(power.attempts(self.path)), 2)
        with self.assertRaises(ValueError):
            power.require_pass(self.path, self.item)

    def test_record_failed_measurement_with_an_empty_csv(self):
        first = fixture(self.path, self.item)
        raw = first.with_name("raw.csv")
        raw.write_bytes(b"")
        record = read_json(first)
        record.update(exit_code=1, segments=[], after=None)
        record["files"]["raw"] = describe(raw)
        save_json(first, record)
        self.assertEqual(power.import_result(self.path, first)["verdict"], "invalid")
        second = fixture(self.path, self.item, [digest(first)])
        power.import_result(self.path, second)
        power.require_pass(self.path, self.item)
        self.assertEqual(digest(power.attempts(self.path)[0] / "measurement.json"), digest(first))

    def test_recover_missing_and_stale_summary_after_interrupted_save(self):
        summary = self.path / "power-result.json"
        history = []

        def interrupt(path, result):
            if path == summary:
                raise OSError("interrupted")
            save_json(path, result)

        for i in (1, 2):
            source = fixture(self.path, self.item, history)
            with patch.object(power, "save_json", side_effect=interrupt):
                with self.assertRaisesRegex(OSError, "interrupted"):
                    power.import_result(self.path, source)
            self.assertEqual(len(power.attempts(self.path)), i)
            with self.assertRaisesRegex(ValueError, "Incomplete import"):
                power.require_pass(self.path, self.item)
            archive = power.attempts(self.path)[-1]
            original = digest(archive / "power-result.json")
            power.import_result(self.path, archive / "measurement.json")
            self.assertEqual(len(power.attempts(self.path)), i)
            self.assertEqual(digest(summary), original)
            self.assertEqual(digest(archive / "power-result.json"), original)
            power.require_pass(self.path, self.item)
            history.append(digest(source))

    def test_retry_cannot_overwrite_a_changed_measurement_or_report(self):
        source = fixture(self.path, self.item)
        saved = power.import_result(self.path, source)
        summary = self.path / "power-result.json"
        archive = power.attempts(self.path)[0]
        save_json(summary, dict(saved, verdict="fail"))
        with self.assertRaisesRegex(ValueError, "evidence changed"):
            power.import_result(self.path, source)
        self.assertEqual(read_json(summary)["verdict"], "fail")
        save_json(summary, saved)
        save_json(source, dict(read_json(source), exit_code=1))
        with self.assertRaisesRegex(ValueError, "Different files"):
            power.import_result(self.path, source)
        self.assertEqual(digest(archive / "measurement.json"), saved["measurement_sha256"])

    def test_interruption_after_both_reports_are_saved(self):
        first = fixture(self.path, self.item)

        def stop_after_save(path, result):
            save_json(path, result)
            if path == self.path / "power-result.json":
                raise InterruptedError("before marker cleanup")

        with patch.object(power, "save_json", side_effect=stop_after_save):
            with self.assertRaises(InterruptedError):
                power.import_result(self.path, first)
        marker = self.path / "power-history" / power.marker_name([])
        self.assertTrue(marker.exists())
        power.require_pass(self.path, self.item)
        self.assertTrue(marker.exists())  # Checking the result is read-only.
        power.import_result(self.path, first)
        self.assertFalse(marker.exists())
        self.assertEqual(len(power.attempts(self.path)), 1)

    @unittest.skipUnless(sys.platform == "win32", "Windows file sharing rules")
    def test_locked_summary_leaves_no_temporary_report(self):
        first = fixture(self.path, self.item)
        power.import_result(self.path, first)
        second = fixture(self.path, self.item, [digest(first)])
        summary = self.path / "power-result.json"
        before = set(self.path.iterdir())
        with summary.open("rb"), self.assertRaises(PermissionError):
            power.import_result(self.path, second)
        self.assertEqual(set(self.path.iterdir()), before)
        self.assertEqual(len(power.attempts(self.path)), 2)
        power.import_result(self.path, second)
        power.require_pass(self.path, self.item)

    def test_recompute_from_raw_even_if_result_says_pass(self):
        first = fixture(self.path, self.item)
        power.import_result(self.path, first)
        archive = power.attempts(self.path)[0]
        (archive / "raw.csv").write_text("bad")
        with self.assertRaises(ValueError):
            power.require_pass(self.path, self.item)

    def test_old_data_only_replays_and_duration_warning_is_not_a_failure(self):
        source = fixture(self.path, self.item).with_name("raw.csv")
        rows = source.read_text().splitlines()
        fields = rows[-1].split(",")
        fields[-1] = str(int(fields[-2]) + 192000)
        fields[-3] = str(int(fields[-4]) + 106666666667)
        rows[-1] = ",".join(fields)
        source.write_text("\n".join(rows))
        result = power.replay(source)
        self.assertEqual(result["verdict"], "pass")
        self.assertTrue(result["warnings"])
        self.assertFalse(result["eligible"])
        self.assertFalse((self.path / "power-result.json").exists())

    def test_raw_rejects_overlap_short_or_reordered_segments(self):
        source = fixture(self.path, self.item).with_name("raw.csv")
        rows = source.read_text().splitlines()
        for update in (
            rows[:-1],
            rows + [rows[-1]],
            rows[:1] + rows[2:3] + rows[1:2] + rows[3:],
            [r.replace(",0,180000", ",0,179999") for r in rows],
            [r.replace(",210000,390000", ",90000,270000") for r in rows],
        ):
            with self.assertRaises(ValueError):
                power.calculate("\n".join(update).encode())
