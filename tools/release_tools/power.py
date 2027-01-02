"""Package the Windows idle test and verify its original counter readings."""

import csv
from datetime import datetime
from fractions import Fraction
import hashlib
import io
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from . import candidate
from .common import ROOT, describe, digest, read_json, require, save_json

ORDER = "ABCABCA"
METHOD = dict(
    order=ORDER,
    settle_ms=30000,
    measure_ms=180000,
    channel="RAPL_Package0_PKG",
    energy_unit="pWh",
    time_unit="ms",
)
COUNTERS = ("energy0", "energy1", "time0", "time1")
SCRIPTS = ("measure.ps1", "PowerProbe.cs")
SCHEMA = 1
# One fully busy logical processor counts as 100%.
CPU_WARNING_PERCENT = 20
LEGACY_CPU_WARNING_PERCENT = 12


def sample(sha):
    return subprocess.check_output(
        ["git", "cat-file", "blob", sha + ":samples/paper.pdf"], cwd=ROOT
    )


def package(path, item):
    pdf = sample(item.sha)
    files = {
        "nunj.exe": item.files["nunj.exe"],
        "paper.pdf": dict(
            name="paper.pdf", length=len(pdf), sha256=hashlib.sha256(pdf).hexdigest()
        ),
    }
    for name in SCRIPTS:
        files[name] = describe(Path(__file__).with_name(name))
    return {
        "schema": SCHEMA,
        "candidate": dict(
            version=item.version, sha=item.sha, build_sha256=digest(path / "build.json")
        ),
        "files": files,
        "method": METHOD,
    }


def prepare(path):
    item = candidate.load(path, archived=True)
    plan = package(path, item)
    kit = path / "power"
    if not kit.exists():
        with tempfile.TemporaryDirectory(dir=path) as tmp:
            stage = Path(tmp) / "power"
            stage.mkdir()
            shutil.copyfile(path / "assets/nunj.exe", stage / "nunj.exe")
            (stage / "paper.pdf").write_bytes(sample(item.sha))
            for name in SCRIPTS:
                shutil.copyfile(Path(__file__).with_name(name), stage / name)
            save_json(stage / "protocol.json", plan)
            for name, expected in plan["files"].items():
                require(describe(stage / name) == expected, f"Copy changed: {name}")
            stage.rename(kit)
    require(
        read_json(kit / "protocol.json") == plan,
        "Existing kit belongs to another build or protocol",
    )
    for name, expected in plan["files"].items():
        require(describe(kit / name) == expected, f"Kit file changed: {name}")
    print(f"Copy the kit to the measurement PC: {kit}")
    print(f"Protocol SHA-256: {digest(kit / 'protocol.json')}")
    print("In an interactive PowerShell session, run pwsh -NoProfile -File ./measure.ps1")


def calculate(raw):
    reader = csv.DictReader(io.StringIO(raw.decode("utf-8-sig"), newline=""))
    require(
        reader.fieldnames and len(set(reader.fieldnames)) == len(reader.fieldnames),
        "Missing or duplicate CSV headings",
    )
    rows = list(reader)
    require([r["state"] for r in rows] == list(ORDER), "Expected seven rows in ABCABCA order")
    watts, warnings = [], []
    last = None
    for i, row in enumerate(rows, 1):
        require(None not in row, "Unexpected CSV columns")
        for key in COUNTERS:
            require(
                row[key] and row[key].isascii() and row[key].isdigit(), f"Invalid {key} in row {i}"
            )
            row[key] = int(row[key])
        energy = row["energy1"] - row["energy0"]
        elapsed = row["time1"] - row["time0"]
        require(energy > 0 and elapsed >= METHOD["measure_ms"], f"Invalid counters in row {i}")
        if last:
            require(
                row["time0"] - last["time1"] >= METHOD["settle_ms"],
                f"Missing stabilization interval before row {i}",
            )
            require(row["energy0"] >= last["energy1"], "Energy counter went backwards")
        last = row
        if elapsed > 190000:
            warnings.append(f"Row {i} lasted {elapsed} ms")
        # Convert pWh/ms to W. The CSV's floating-point column is diagnostic only.
        watt = Fraction(energy, elapsed) * Fraction("3.6e-6")
        if row.get("watt") and abs(Fraction(row["watt"]) - watt) > Fraction("1e-12"):
            warnings.append(f"Row {i}: reported watts differ from the counters")
        watts.append(watt)
    return rows, summarize(watts, warnings)


def summarize(watts, warnings):
    groups = {s: [w for state, w in zip(ORDER, watts, strict=True) if state == s] for s in "ABC"}
    means = {s: sum(ws) / len(ws) for s, ws in groups.items()}
    limit = max(groups["A"]) - min(groups["A"])
    b, c = (means[s] - means["A"] for s in "BC")
    if limit > Fraction(1, 2):
        verdict = "remeasure"
    elif max(b, c) > limit:
        verdict = "fail"
    else:
        verdict = "pass"
    # Exact rational watts in JSON. Only the console rounds to three decimals.
    return dict(
        verdict=verdict,
        watts=list(map(str, watts)),
        means={s: str(v) for s, v in means.items()},
        range_a=str(limit),
        increase_b=str(b),
        increase_c=str(c),
        warnings=warnings,
    )


def check_conditions(before, after, segments, rows):
    missing = []
    for point in [before, after]:
        require(
            point["remote_session"] is False
            and point["display_state"] == 1
            and point["display_changed"] is False,
            "Expected an active local display",
        )
        require(point["busy"] == [], "Another app or build was active")
        require(
            point["scheme"]
            and point["overlay"]
            and point["ac_line"] in (0, 1)
            and type(point["battery_present"]) is bool
            and type(point["battery_saver"]) is bool,
            "Missing power settings",
        )
        require(type(point["last_input_ms"]) is int, "Missing last input time")
        for field in ("brightness", "network", "resolution"):
            if point[field] is None:
                require(point["unavailable"].get(field), f"Missing reason for {field}")
                if field not in missing:
                    missing.append(field)
    for key in (
        "scheme",
        "overlay",
        "ac_line",
        "battery_present",
        "battery_saver",
        "last_input_ms",
        "brightness",
        "network",
        "resolution",
    ):
        require(before[key] == after[key], f"Condition changed: {key}")
    require(len(segments) == len(rows), "Missing segment records")
    previous = None
    for i, (seg, row) in enumerate(zip(segments, rows, strict=True), 1):
        state = row["state"]
        require(seg["index"] == i and seg["state"] == state, "Wrong segment order")
        require(
            all(type(seg[k]) is int and seg[k] == row[k] for k in COUNTERS),
            f"CSV differs from segment {i}",
        )
        start, end = (datetime.fromisoformat(seg[k]) for k in ("start", "end"))
        require(
            start.tzinfo
            and end.tzinfo
            and start < end
            and (not previous or previous <= start)
            and seg["end"] == row["end"],
            f"Invalid timestamps in segment {i}",
        )
        previous = end
        require(
            seg["iconic"] is (None if state == "A" else state == "C"),
            f"Wrong window state in segment {i}",
        )
        require(
            seg["last_input_ms"] == before["last_input_ms"] and seg["display_state"] == 1,
            f"Input or display changed during segment {i}",
        )
        cpu = seg["app_cpu_100ns"]
        require(
            cpu is None if state == "A" else type(cpu) is int and cpu >= 0, "Missing app CPU time"
        )
    return missing


def one_cpu_percent(cpu):
    """Return system-wide CPU usage with one fully busy logical processor at 100%."""
    if not isinstance(cpu, dict):
        return None
    busy, total = cpu.get("busy_100ns"), cpu.get("total_100ns")
    count = cpu.get("logical_processors")
    if not all(type(n) is int for n in (busy, total, count)):
        return None
    if not (1 <= count <= 64 and total > 0 and 0 <= busy <= total):
        return None
    return Fraction(100 * busy * count, total)


def diagnostic_warnings(data, threshold=CPU_WARNING_PERCENT):
    """Flag CPU load and shutdown problems without changing the power verdict."""
    for segment in data["segments"]:
        label = f"Segment {segment['index']} ({segment['state']})"
        usage = one_cpu_percent(segment.get("system_cpu"))
        if usage is None:
            yield f"{label}: system CPU usage unavailable"
        elif usage >= threshold:
            yield f"{label}: system CPU usage averaged {float(usage):.2f}% of one logical processor"

    stops = data.get("reader_stops")
    if not isinstance(stops, list):
        yield "Missing Nunjari exit records"
        return
    # Each run ends after its minimized (C) segment.
    expected = [i for i, state in enumerate(ORDER, 1) if state == "C"]
    if len(stops) != len(expected):
        yield f"Expected {len(expected)} Nunjari exit records, found {len(stops)}"
    for i, (stop, end) in enumerate(zip(stops, expected, strict=False), 1):
        if not isinstance(stop, dict) or stop.get("after_segment") != end:
            yield f"Run {i}: missing exit record after segment {end}"
        elif stop.get("method") == "killed":
            yield f"Run {i}: the script had to force Nunjari to quit"
        elif stop.get("method") == "already_exited":
            yield f"Run {i}: Nunjari had already exited"
        elif stop.get("method") != "closed" or stop.get("exit_code") != 0:
            yield f"Run {i}: could not confirm a normal exit"


def valid_history(previous):
    return isinstance(previous, list) and all(
        isinstance(h, str) and re.fullmatch("[0-9a-f]{64}", h) for h in previous
    )


def read_attempt(measurement, plan):
    """Check the attempt number, history and kit before saving the measurement."""
    data = read_json(measurement)
    require(isinstance(data, dict), "Expected a measurement record")
    require(
        type(data.get("schema")) is int
        and data["schema"] == SCHEMA
        and data.get("candidate") == plan["candidate"],
        "The candidate or schema does not match the measurement kit",
    )
    require(data.get("method") == METHOD, "Measurement protocol changed")
    attempt = data.get("attempt")
    require(isinstance(attempt, dict), "Missing attempt record")
    previous = attempt.get("previous")
    require(
        valid_history(previous)
        and type(attempt.get("number")) is int
        and attempt["number"] == len(previous) + 1,
        "Invalid attempt number or history",
    )
    if previous:
        reason = attempt.get("reason")
        require(
            isinstance(reason, str) and reason.strip(), "Missing reason for repeating the measurement"
        )
    files = data.get("files")
    require(
        isinstance(files, dict)
        and files.get("before") == plan["files"]
        and "after" in files
        and isinstance(files.get("raw"), dict)
        and type(data.get("exit_code")) is int,
        "The measurement record is incomplete or comes from a different kit",
    )
    return data


def evaluate(path, item, directory, history, *, threshold=CPU_WARNING_PERCENT):
    """Recalculate the verdict from the recorded conditions and counters."""
    measurement = directory / "measurement.json"
    raw = directory / "raw.csv"
    result = dict(
        schema=SCHEMA,
        measurement_sha256=digest(measurement),
        raw_sha256=digest(raw),
        build_sha256=digest(path / "build.json"),
        executable_sha256=item.checksum,
        verdict="invalid",
        checks=[],
        missing_conditions=[],
        eligible=False,
    )
    try:
        plan = package(path, item)
        data = read_attempt(measurement, plan)
        require(data["attempt"]["previous"] == history, "Wrong attempt history")
        require(data["exit_code"] == 0, "Measurement failed or protocol changed")
        files = data["files"]
        require(files["raw"] == describe(raw), "Raw CSV changed")
        for phase in ("before", "after"):
            require(files[phase] == plan["files"], f"File hashes differ {phase} measurement")
        result["checks"].append("Candidate, method and files match")
        rows, metrics = calculate(raw.read_bytes())
        result["missing_conditions"] = check_conditions(
            data["before"], data["after"], data["segments"], rows
        )
        result["checks"].append("Window states, conditions and counters match")
        result.update(metrics)
        result["cpu_warning_percent"] = threshold
        result["warnings"].extend(diagnostic_warnings(data, threshold))
        result["eligible"] = metrics["verdict"] == "pass" and "version" in read_json(
            path / "build.json"
        )
    except (ValueError, KeyError, TypeError, AttributeError, ZeroDivisionError, csv.Error) as error:
        result["checks"].append(str(error))
    return result


def attempts(path):
    root = path / "power-history"
    dirs = sorted(root.glob("attempt-*"))
    for i, directory in enumerate(dirs, 1):
        require(directory.name == f"attempt-{i:06d}" and directory.is_dir(), "Broken attempt history")
    return dirs


def show(result):
    print(f"Idle power: {result['verdict']}")
    if "means" in result:
        for key in ("range_a", "increase_b", "increase_c"):
            print(f"  {key}: {float(Fraction(result[key])):.3f} W")
    for detail in result["checks"]:
        print(detail)
    for warning in result.get("warnings", []):
        print(f"[WARN] {warning}")
    if result["missing_conditions"]:
        print("Unavailable: " + ", ".join(result["missing_conditions"]))
    if not result["eligible"]:
        print("This result does not authorize an upload.")


def checked_report(path, item, directory, history):
    result = evaluate(path, item, directory, history)
    saved = read_json(directory / "power-result.json")
    expected = result
    if "cpu_warning_percent" not in saved and "cpu_warning_percent" in result:
        # Verify the original warnings too, then display today's warnings without rewriting history.
        previous = evaluate(path, item, directory, history, threshold=LEGACY_CPU_WARNING_PERCENT)
        expected = dict(result, warnings=previous["warnings"])
        del expected["cpu_warning_percent"]
    require(saved == expected, "Idle power evidence changed")
    return saved, result


def checked_history(path, item, dirs):
    history, reports = [], []
    result = None
    for directory in dirs:
        saved, result = checked_report(path, item, directory, history)
        reports.append(saved)
        history.append(result["measurement_sha256"])
    return history, reports, result


def check_summary(path, reports, *, repair=False):
    """Restore the latest verified report only when retrying an interrupted import."""
    summary = path / "power-result.json"
    if summary.exists():
        saved = read_json(summary)
        if reports and saved == reports[-1]:
            return
        require(len(reports) >= 2 and saved == reports[-2], "Idle power evidence changed")
    elif not reports:
        return
    require(repair, "Incomplete import. Run power --import again with the latest measurement.json.")
    save_json(summary, reports[-1])


def marker_name(previous):
    require(valid_history(previous), "Invalid pending transfer history")
    key = hashlib.sha256("".join(previous).encode("ascii")).hexdigest()
    return f"pending-{key}"


def remember_transfer(root, previous):
    # Two kits for the same build can have different first attempts.
    save_json(root / marker_name(previous), previous)


def pending_transfer(path, history, *, cleanup=False):
    pending = False
    for marker in (path / "power-history").glob("pending-*"):
        old = re.fullmatch(r"pending-(\d{6})", marker.name)
        if old and marker.stat().st_size == 0:
            # The first trial recorded only the attempt number.
            waiting = int(old[1]) > len(history)
        else:
            previous = read_json(marker)
            require(marker.name == marker_name(previous), "Pending transfer record changed")
            # Once an earlier hash differs, this attempt belongs to another sequence.
            waiting = history == previous[: len(history)]
        if waiting:
            pending = True
        elif cleanup:
            marker.unlink(missing_ok=True)
    return pending


def import_result(path, source):
    item = candidate.load(path, archived=True)
    require(source.name == "measurement.json", "Select measurement.json and keep raw.csv beside it")
    root = path / "power-history"
    root.mkdir(exist_ok=True)
    dirs = attempts(path)
    history, reports, result = checked_history(path, item, dirs)
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        stage = Path(tmp) / "incoming"
        stage.mkdir()
        measurement = stage / "measurement.json"
        raw = stage / "raw.csv"
        plan = package(path, item)
        try:
            shutil.copyfile(source, measurement)
            data = read_attempt(measurement, plan)
        except (json.JSONDecodeError, UnicodeError) as error:
            # We cannot tell which attempt was lost. Do not fall back to an old pass.
            remember_transfer(root, history)
            raise ValueError("Unreadable measurement.json. Copy it and raw.csv again.") from error
        number = data["attempt"]["number"]
        previous = data["attempt"]["previous"]
        shared = min(len(history), len(previous))
        require(
            number >= len(dirs) and previous[:shared] == history[:shared],
            "This attempt conflicts with the imported history",
        )
        # Remember a later attempt even if its CSV has not arrived. A previous pass
        # must not authorize an upload while the transfer is incomplete.
        if number > len(dirs):
            remember_transfer(root, previous)
            require(number == len(dirs) + 1, f"Import attempt {len(dirs) + 1} first")
        shutil.copyfile(source.with_name("raw.csv"), raw)
        require(describe(raw) == data["files"]["raw"], "Copy raw.csv again from the same attempt")
        if number == len(dirs):
            require(
                digest(measurement) == history[-1] and digest(raw) == result["raw_sha256"],
                "Different files for an existing attempt",
            )
            check_summary(path, reports, repair=True)
        else:
            check_summary(path, reports)
            result = evaluate(path, item, stage, history)
            save_json(stage / "power-result.json", result)
            stage.rename(root / f"attempt-{number:06d}")
            save_json(path / "power-result.json", result)
            history.append(result["measurement_sha256"])
    show(result)
    if pending_transfer(path, history, cleanup=True):
        print(f"[WAIT] Import attempt {number + 1} next. Upload is blocked.")
    return result


def latest(path, item):
    dirs = attempts(path)
    require(dirs, "Upload blocked: missing idle power measurement")
    history, reports, result = checked_history(path, item, dirs)
    check_summary(path, reports)
    require(
        not pending_transfer(path, history),
        "Incomplete transfer. Copy the missing files and import the remaining attempts in order.",
    )
    return result


def require_pass(path, item):
    require(latest(path, item)["eligible"], "Upload blocked: idle power check did not pass")


def status(path, item=None):
    if not attempts(path):
        if pending_transfer(path, []):
            print("[WAIT] Incomplete transfer. Import attempt 1 first. Upload is blocked.")
        else:
            print("[WAIT] No idle power measurement imported.")
        return
    show(latest(path, item or candidate.load(path, archived=True)))


def historical_points(raw):
    """Use the 30 s and 210 s samples from the old 100 ns instrument runs."""
    points = list(csv.DictReader(io.StringIO(raw.decode("utf-8-sig"), newline="")))
    watts = []
    for i, state in enumerate(ORDER):
        pair = [r for r in points if r["segment"] == str(i) and r["target_s"] in ("30", "210")]
        require(
            len(pair) == 2 and all(r["state"] == state for r in pair), "Missing historical sample"
        )
        if state != "A":
            require(
                all(r["iconic"] == ("1" if state == "C" else "0") for r in pair),
                "Wrong historical window state",
            )
        delta = int(pair[1]["pkg"]) - int(pair[0]["pkg"])
        elapsed = int(pair[1]["emi_time"]) - int(pair[0]["emi_time"])
        require(delta > 0 and elapsed > 0, "Invalid historical counters")
        watts.append(Fraction(delta * 36, elapsed * 1000))
    return summarize(watts, [])


def replay(source):
    """Use old raw counters for comparison only. No candidate or upload state is written."""
    raw = source.read_bytes()
    if source.name == "points.csv":
        metrics = historical_points(raw)
    else:
        _, metrics = calculate(raw)
    result = dict(
        metrics,
        eligible=False,
        checks=["Historical replay only"],
        missing_conditions=["measurement metadata"],
    )
    show(result)
    return result
