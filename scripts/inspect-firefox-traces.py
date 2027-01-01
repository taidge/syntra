"""Correlate Firefox compiler refusals and context teardown in first attempts.

This is a diagnostic companion to inspect-calc-startup.mjs. A missing trace
or clock mismatch is explicit and cannot be interpreted as a successful run.
"""
from base64 import b64decode
from math import isfinite
from datetime import datetime
from hashlib import file_digest
import json
from pathlib import Path
import sys
from zipfile import BadZipFile, ZipFile

REFUSAL = "no WebAssembly compiler available"
CLOSE = "Browser.removeBrowserContext"


def attempts(suite):
    for child in suite.get("suites", []):
        yield from attempts(child)
    for spec in suite.get("specs", []):
        for test in spec["tests"]:
            if test["projectName"] == "firefox-smoke":
                for result in test["results"]:
                    if not result["retry"] and result["status"] != "passed":
                        yield spec["title"], result


def events(archive, name):
    with archive.open(name) as stream:
        yield from map(json.loads, stream)


def correlate(path, result, expected_refusal):
    with path.open("rb") as stream:
        digest = file_digest(stream, "sha256").hexdigest()
    with ZipFile(path) as archive:
        tests = events(archive, "test.trace")
        clock = next(tests)
        if abs(clock["wallTime"] - datetime.fromisoformat(result["startTime"]).timestamp() * 1000) > 1000:
            return dict(sha256=digest, status="wrong_attempt")
        # The same exception can also appear on the fixture and teardown
        # hook. Pair only the actual Close context API call by its call ID.
        calls = {}
        closes = []
        for event in tests:
            if event["type"] == "before" and event.get("title") == "Close context":
                calls[event["callId"]] = event["startTime"]
            if event["type"] == "after" and event["callId"] in calls:
                closes.append(dict(start=calls.pop(event["callId"]), end=event["endTime"],
                                   protocolError=CLOSE in event.get("error", {}).get("message", "")))
        refusals = []
        for name in archive.namelist():
            if not name.endswith(".trace") or name == "test.trace":
                continue
            rows = events(archive, name)
            source = next(rows)
            if source.get("browserName") != "firefox":
                continue
            skew = (source["wallTime"] - clock["wallTime"]) - (source["monotonicTime"] - clock["monotonicTime"])
            if abs(skew) > 5:
                return dict(sha256=digest, status="unmatched_clocks")
            for event in rows:
                if event["type"] == "console" and REFUSAL in event["text"]:
                    refusals.append(event["time"])
    matched = (any(c["protocolError"] for c in closes) ==
               any(CLOSE in e.get("message", "") for e in result["errors"]))
    complete = matched and not calls and bool(closes) and (not expected_refusal or bool(refusals))
    record = dict(sha256=digest, status="observed" if complete else "incomplete",
                  compilerErrorsMs=sorted(refusals), closeCallsMs=closes)
    # Only a unique pair on the same clock has an unambiguous interval.
    if complete and len(refusals) == len(closes) == 1:
        record["closeAfterRefusalMs"] = round(closes[0]["start"] - refusals[0], 3)
    return record


def startup_record(s):
    row = {k:s.get(k) for k in ("browser","navigation","phase","failure","compilerProbe","workerProbe","compilerEvents","firefoxProfile")}
    probe = [m for m in s.get("stages", []) if m["name"] == "compiler probe"]
    row["immediateProbe"] = probe[0].get("result") if len(probe) == 1 else None
    start = probe[0].get("ms") if len(probe) == 1 else None
    end = s.get("compilerProbeMs")
    if (all(type(t) in (int, float) and isfinite(t) for t in (start, end))
            and 0 <= start <= end and row["immediateProbe"] and row["compilerProbe"]):
        row["probeIntervalMs"] = end - start
    return row


def inspect(report):
    for title, result in attempts(json.loads(report.read_bytes())):
        files = result["attachments"]
        startup = [json.loads(b64decode(a["body"])) for a in files if a["name"] == "calc-startup"]
        refused = any(REFUSAL in error for s in startup for error in s["errors"])
        if not refused and not any(CLOSE in e.get("message", "") for e in result["errors"]):
            continue
        paths = [a["path"].replace("\\", "/").split("/") for a in files if a["name"] == "trace" and a.get("path")]
        trace = dict(status="missing")
        if len(paths) == 1 and len(paths[0]) >= 3 and paths[0][-3] == "test-results" and paths[0][-1] == "trace.zip":
            # Resolve only inside this report's artifact, also after CI download.
            base = report.parent.resolve()
            path = base.joinpath(*paths[0][-3:]).resolve()
            if path.is_relative_to(base) and path.is_file():
                try:
                    trace = correlate(path, result, refused)
                except (BadZipFile, OSError, KeyError, StopIteration, ValueError) as error:
                    # An interrupted trace must not hide the remaining attempts.
                    trace = dict(status="unreadable", error=type(error).__name__)
        yield dict(report=str(report), title=title, worker=result["workerIndex"], start=result["startTime"],
                   startups=[startup_record(s) for s in startup], trace=trace)


if __name__ == "__main__":
    if len(sys.argv) == 1:
        sys.exit("Pass an artifact directory or first-run.json paths")
    for path in map(Path, sys.argv[1:]):
        reports = sorted(path.glob("e2e-instance-*/playwright/first-run.json")) if path.is_dir() else [path]
        for report in reports:
            for record in inspect(report):
                print(json.dumps(record, ensure_ascii=True))
