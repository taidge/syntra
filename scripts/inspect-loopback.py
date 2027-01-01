"""Locate Windows loopback failures in watch-loopback.ps1 JSONL traces."""
from datetime import datetime, timedelta
import json
from pathlib import Path
import sys


def utc(stamp):
    value = datetime.fromisoformat(stamp)
    if value.utcoffset() != timedelta(0):
        raise ValueError("Expected a UTC timestamp")
    return value


def correlate(request, samples):
    if "requestStart" not in request:
        return {"request": request, "timing": "unknown"}
    start, failed = map(utc, (request["requestStart"], request["requestFailed"]))
    if failed < start:
        raise ValueError("Request clock moved backwards")
    # Rust reports integral milliseconds. A bind in the last millisecond
    # is a candidate, even when it follows the printed timestamp.
    end = failed + timedelta(milliseconds=1)
    pid = str(request["processId"])
    before, during, after = None, [], None
    for line, sample in samples:
        begin, table, probe = map(utc, (sample["utc"], sample["tableEnd"], sample["probeEnd"]))
        if not begin <= table <= probe:
            raise ValueError(f"Invalid sample clock on line {line}")
        instance = sample["instances"].get(pid)
        if instance and utc(instance["created"]) > start:
            instance = None
        observation = dict(line=line, instance=instance,
                           table_overlap=begin < end and table >= start,
                           bind_overlap=table < end and probe >= start)
        if probe < start:
            before = observation
        elif begin < end:
            during.append(observation)
        else:
            after = observation
            break
    return dict(request=request, before=before, during=during, after=after)


def inspect(lines):
    samples, failures = [], []
    exit_code = None
    concurrent = {"upload": [], "api": []}
    for line, raw in enumerate(lines, 1):
        row = json.loads(raw)
        event = row["event"]
        if (event == "start") != (line == 1) or exit_code is not None:
            raise ValueError("Mixed TCP traces")
        if event == "exit":
            exit_code = row.get("code")
            if type(exit_code) is not int:
                raise ValueError("Invalid foreground exit code")
        elif event == "sample":
            samples.append((line, row))
            names = {v["name"] for v in row["instances"].values()}
            if "syntra-server" in names:
                for suite, prefix in (("upload", "upload_transport_regressions-"), ("api", "api_tests-")):
                    if any(n.startswith(prefix) for n in names):
                        concurrent[suite].append(line)
        elif event == "transport":
            failures.append(row)
    if exit_code is None or not samples:
        raise ValueError("Incomplete TCP trace")
    return dict(exit_code=exit_code, samples=len(samples), peak_observed=max(s["observed"] for _, s in samples),
                bind_failures=[i for i,s in samples if s["bind"]["error"]],
                concurrent=concurrent,
                transport=[correlate(r, samples) for r in failures])


if __name__ == "__main__":
    with Path(sys.argv[1]).open(encoding="utf8") as trace:
        print(json.dumps(inspect(trace), indent=2))
