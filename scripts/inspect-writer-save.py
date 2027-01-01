"""Join first-attempt Writer registration, save and version receipts to SQLite timings."""
import argparse
from datetime import datetime
import json
from pathlib import Path
import re
from uuid import UUID


def observations(suite):
    for child in suite.get("suites", []):
        yield from observations(child)
    for spec in suite.get("specs", []):
        for test in spec["tests"]:
            if not spec["title"].startswith("Writer "):
                continue
            attempt, = test["results"]
            if attempt["retry"] or attempt["status"] != "passed":
                raise ValueError(f"expected a passing first attempt for {spec['title']}")
            events = [(a["type"], json.loads(a["description"])) for a in attempt["annotations"]
                      if a["type"] in ("registration", "edit", "save", "version")]
            yield spec["title"], test["projectName"], events


def utc(value):
    stamp = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if stamp.tzinfo is None:
        raise ValueError("missing time zone")
    return stamp


def linker_windows(lines):
    windows = {}
    for line in lines:
        row = json.loads(line)
        if row["event"] != "sample":
            continue
        for item in row["linkers"]:
            start, seen = utc(item["created"]), utc(item["seen"])
            if seen < start:
                raise ValueError("invalid linker lifetime")
            key = (item["pid"], start)
            windows[key] = max(seen, windows.get(key, start))
    if not windows:
        raise ValueError("no workspace linker observations")
    return windows


def log_fields(line):
    return dict(re.findall(r'(\w+)="?([^\s"]+)', line))


def write_intervals(lines):
    """Read one server log, including failed writes without browser receipts."""
    rows = {}
    transactions = {}
    monitor = {}
    unavailable = {}
    for line in lines:
        line = re.sub(r"\x1b\[[0-9;]*m", "", line)
        if "request_observability: HTTP 503 response " in line:
            fields = log_fields(line)
            unavailable[str(UUID(fields["request_id"]))] = fields["cause"]
            continue
        if "SQLite transaction slow or failed " in line:
            fields = log_fields(line)
            if "request_id" in fields:
                identity = (str(UUID(fields["request_id"])), int(fields["connection_sequence"]),
                            int(fields["transaction_sequence"]))
                elapsed = int(fields["transaction_elapsed_us"])
                phase = int(fields["transaction_phase_elapsed_us"])
                delay = int(fields["report_delay_us"])
                if min(phase, delay) < 0 or phase > elapsed:
                    raise ValueError("invalid transaction monitor duration")
                monitor.setdefault(identity, []).append(dict(outcome=fields["outcome"],
                    stage=fields["transaction_stage"], phase=fields["transaction_phase"],
                    elapsed_us=elapsed, phase_elapsed_us=phase, report_delay_us=delay))
            continue
        if "write_trace: HTTP write interval " not in line:
            continue
        f = log_fields(line)
        key = str(UUID(f["request_id"]))
        count, index, status = (int(f[k]) for k in ("count", "index", "status"))
        if f["truncated"] != "false" or not 0 <= index < count <= 32 or not 100 <= status <= 599:
            raise ValueError(f"{key}: truncated or invalid trace")
        epoch, offset, elapsed = (int(f[k]) for k in ("request_start_unix_us", "offset_us", "elapsed_us"))
        if epoch <= 0 or min(offset, elapsed) < 0:
            raise ValueError(f"{key}: invalid clock")
        request = rows.setdefault(key, dict(status=status, origin_us=epoch, intervals=[None] * count))
        intervals = request["intervals"]
        if (request["origin_us"] != epoch or request["status"] != status
                or len(intervals) != count or intervals[index] is not None):
            raise ValueError(f"{key}: mixed or duplicate intervals")
        kind = f["kind"]
        start = epoch + offset
        event = dict(kind=kind, stage=f["stage"], start_us=start, end_us=start+elapsed)
        if "worker_tid" in f:
            tid = int(f["worker_tid"])
            if tid <= 0 or kind == "writer_queue":
                raise ValueError(f"{key}: invalid worker thread")
            event["worker_tid"] = tid
        if kind == "transaction":
            connection, sequence, duration = (int(f[k]) for k in
                                               ("connection_sequence", "transaction_sequence", "phase_elapsed_us"))
            if min(connection, sequence) < 0 or not 0 <= duration <= elapsed:
                raise ValueError(f"{key}: invalid transaction interval")
            identity = key, connection, sequence
            if identity in transactions:
                raise ValueError(f"{key}: duplicate transaction")
            event.update(connection=connection, transaction=sequence, phase=f["phase"],
                         phase_start_us=start+elapsed-duration)
            transactions[identity] = event
        elif kind in ("writer_queue", "file_create") and f.get("success") in ("true", "false"):
            event["success"] = f["success"] == "true"
        else:
            raise ValueError(f"{key}: invalid write event")
        intervals[index] = event
    if not rows:
        raise ValueError("no HTTP write intervals")
    for key, request in rows.items():
        if None in request["intervals"]:
            raise ValueError(f"{key}: missing write interval")
        if key in unavailable:
            if request["status"] != 503:
                raise ValueError(f"{key}: inconsistent 503 trace")
            request["cause"] = unavailable[key]
    for identity, reports in monitor.items():
        key, connection, sequence = identity
        if identity in transactions:
            tx = transactions[identity]
            if any(r["stage"] != tx["stage"] or r["elapsed_us"] > tx["end_us"]-tx["start_us"]
                   for r in reports):
                raise ValueError(f"{key}: inconsistent monitor observation")
            tx["monitor"] = reports
        elif key in rows:
            # The SQL worker can finish after the HTTP deadline. Keep the
            # evidence separate, never attach it to the last completed query.
            rows[key].setdefault("unmatched_monitor", []).append(
                dict(connection=connection, transaction=sequence, reports=reports))
    return rows


def timings(lines, linkers=None):
    requests = {}
    for line in lines:
        line = re.sub(r"\x1b\[[0-9;]*m", "", line)
        if "request_observability: HTTP request completed " not in line:
            continue
        fields = log_fields(line)
        key = str(UUID(fields["request_id"]))
        if key in requests:
            raise ValueError(f"duplicate HTTP completion {key}")
        if linkers is not None:
            stamp = utc(line.split()[0])
            fields["linkers"] = sorted(pid for (pid, start), seen in linkers.items() if start <= stamp <= seen)
        requests[key] = fields
    return requests


def verify(report, lines, linkers=None, intervals=None):
    requests = timings(lines, linkers)
    rows = []
    for title, project, events in observations(report):
        row = dict(title=title, project=project, events=[])
        kinds = [kind for kind, _ in events]
        if kinds.count("registration") != 1:
            raise ValueError(f"missing or ambiguous registration for {title}")
        for kind, event in events:
            if kind == "edit":
                continue
            key = event["requestId"]
            if key not in requests:
                raise ValueError(f"{key}: missing or reused completion")
            fields = requests.pop(key)
            sample = dict(kind=kind, **event)
            if linkers is not None:
                sample["linkers_at_completion"] = fields["linkers"]
            for name in ("elapsed_us", "writer_wait_us", "checkout_wait_us", "sql_run_us"):
                sample[name] = int(fields[name])
                if sample[name] < 0:
                    raise ValueError(f"{key}: negative {name}")
            if kind != "version":
                stage = "registration" if kind == "registration" else "document_metadata"
                if (fields["transaction_stage"] != stage or fields["transaction_finished"] != "true"
                        or not 200 <= event["status"] < 300):
                    raise ValueError(f"{key}: expected completed {stage} transaction")
                begin = int(fields["transaction_begin_wait_us"])
                total = int(fields["transaction_elapsed_us"])
                if not 0 <= begin <= total <= sample["elapsed_us"]:
                    raise ValueError(f"{key}: inconsistent transaction times")
                sample.update(begin_us=begin, transaction_us=total)
                if intervals is not None:
                    record = intervals.get(key)
                    if not record or record["status"] != event["status"]:
                        raise ValueError(f"{key}: missing or mismatched write trace")
                    events_for_write = record["intervals"]
                    tx = [e for e in events_for_write if e["kind"] == "transaction" and e["stage"] == stage]
                    if (not tx or tx[-1]["end_us"] - tx[-1]["start_us"] != total
                            or tx[-1]["phase"] != "write_commit_wait"):
                        raise ValueError(f"{key}: inconsistent commit")
                    if kind == "save":
                        files = [e for e in events_for_write if e["kind"] == "file_create" and e["success"]]
                        if (not files or len(files) != int(fields["local_writes"])
                                or sum(e["end_us"] - e["start_us"] for e in files) != int(fields["local_create_us"])):
                            raise ValueError(f"{key}: inconsistent local file timing")
                        for name, counter in (("blob_write_reservation", "reserve_wait_us"),
                                              ("blob_write_finish", "finish_wait_us"),
                                              ("document_metadata_commit", "commit_wait_us")):
                            waits = [e for e in events_for_write if e["kind"] == "writer_queue" and e["stage"] == name]
                            if (not waits or not all(e["success"] for e in waits)
                                    or sum(e["end_us"] - e["start_us"] for e in waits) != int(fields[counter])):
                                raise ValueError(f"{key}: inconsistent {name} queue")
                    sample.update(record)
            row["events"].append(sample)
        if title.startswith("Writer columns distribute "):
            edit, = [e for k, e in events if k == "edit"]
            save, = [e for k, e in events if k == "save"]
            polls = [e for k, e in events if k == "version"]
            if not polls or polls[-1]["version"] <= edit["version"]:
                raise ValueError(f"{title}: no version advance")
            if min(save["received"], polls[-1]["received"]) < edit["start"]:
                raise ValueError(f"{title}: clock moved backwards")
            row.update(save_ms=save["received"] - edit["start"],
                       observed_ms=polls[-1]["received"] - edit["start"])
        rows.append(row)
    if report.get("errors") or report.get("stats", {}).get("unexpected"):
        raise ValueError("run contains failures")
    if not any("observed_ms" in row for row in rows):
        raise ValueError("no unequal column saves")
    return rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path, nargs="?", help="omit to inspect server intervals including failures")
    parser.add_argument("log", type=Path)
    parser.add_argument("--loopback", type=Path, help="same-run watch-loopback JSONL")
    args = parser.parse_args()
    windows = None
    if args.loopback:
        with args.loopback.open(encoding="utf8") as trace:
            windows = linker_windows(trace)
    with args.log.open(encoding="utf8") as log:
        intervals = write_intervals(log)
        if args.report:
            log.seek(0)
            result = verify(json.loads(args.report.read_bytes()), log, windows, intervals)
        else:
            result = intervals
    print(json.dumps(result, indent=2))
