"""Join one recorded Calc PUT to a Windows thread trace exported by tracerpt."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import math
import re
from pathlib import Path
from xml.etree import ElementTree as ET


THREAD = "3d6fa8d1-fe05-11d0-9dda-00c04fd7ba7c"


EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)


def unix_us(value):
    stamp = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if stamp.tzinfo is None:
        raise ValueError("Missing trace time zone")
    diff = stamp - EPOCH
    return (diff.days * 86400 + diff.seconds) * 1_000_000 + diff.microseconds


def relative_ms(micros, origin):
    # Subtract integer epochs first, before converting to floating-point ms.
    return (micros - int(origin)*1000) / 1000 - (origin % 1)


def put_offsets(driver, origin):
    points = [driver["sent"], driver["continued"], driver["received"]]
    for p in points:
        if not (type(p.get("utcUs")) is int and p["utcUs"] > 0
                and p["at"] <= p.get("utcStart", -1) <= p.get("utcEnd", -1) <= p["end"]):
            raise ValueError("Missing or invalid PUT UTC anchor")
    points[1:] = sorted(points[1:], key=lambda p: p["at"])
    if any(a["end"] > b["at"] or a["utcUs"] > b["utcUs"] for a, b in zip(points, points[1:])):
        raise ValueError("Unordered PUT UTC anchors")
    if points[-1] is driver["continued"]:
        points.pop()  # A late ACK cannot refine an earlier measurement.
    return [min(relative_ms(p["utcUs"], origin) - p["utcEnd"] for p in points),
            max(relative_ms(p["utcUs"] + 1, origin) - p["utcStart"] for p in points)]


def windows(row):
    if not all("tid" in row.get("driver", {}).get(k, {}) for k in ("sent", "continued", "received")):
        raise ValueError("Missing driver thread identity. Collect a new benchmark batch.")
    driver = row["driver"]
    sent, received = driver["sent"], driver["received"]
    start, end = sent["end"], received["at"]
    lo, hi = row["delivery"]["dispatchMs"]
    nlo, nhi = row["delivery"]["notificationMs"]
    request = row["delivery"]["requestMs"]
    counters = row["delivery"]["thread"].get("switches")
    switches = counters["toHeaders"] if counters else None
    if not (sent["at"] <= start < end <= received["end"]
            and sent["tid"] == received["tid"] and sent["tid"] > 0 and driver["pid"] > 0
            and (switches is None or switches == received["switches"] - sent["switches"] >= 0)
            and 0 <= lo <= hi <= end-start and 0 <= nlo <= nhi <= end-start and request >= 0
            and abs(start + lo + request + nhi - end) < 1e-6
            and abs(start + hi + request + nlo - end) < 1e-6):
        raise ValueError("Invalid PUT identity or network bounds")
    return dict(request=row["requestId"], browser=row["project"], repeat=row["repeat"],
                pid=driver["pid"], tid=sent["tid"], originMs=row["timeOrigin"], switches=switches,
                utcOffsetMs=put_offsets(driver, row["timeOrigin"]),
                dispatch=[start, start+lo, start+hi], notification=[end-nhi, end-nlo, end])


def thread_events(xml, sample):
    # Stream the trace. Keep only the selected thread and timestamps relative
    # to the driver clock. Thread creation uses payload IDs, not the logger PID.
    tid = sample["tid"]
    events = ET.iterparse(xml, events=("start", "end"))
    root = next(events)[1]
    for event, node in events:
        if event != "end" or node.tag.split("}")[-1] != "Event":
            continue
        system = node.find("{*}System")
        provider = system.find("{*}Provider").get("Guid", "").strip("{}").lower()
        root.clear()
        if provider != THREAD:
            continue
        opcode = int(system.findtext("{*}Opcode"))
        if opcode not in (1, 2, 3, 4, 36, 50):
            continue
        data = {d.get("Name"): d.text for d in node.findall("{*}EventData/{*}Data")}
        if opcode == 36:
            if int(data["NewThreadId"], 0) == tid:
                action = "running"
            elif int(data["OldThreadId"], 0) == tid:
                state = data["OldThreadState"]
                if state.lower().startswith("0x"):
                    state = str(int(state, 16))
                action = {"1":"ready", "Ready":"ready", "5":"waiting", "Waiting":"waiting"}.get(state, "unknown")
            else:
                continue
        else:
            if int(data["TThreadId"], 0) != tid:
                continue
            if opcode == 50:
                action = "wake"
            else:
                action = int(data["ProcessId"], 0) if opcode in (1, 3) else None
        stamp = system.find("{*}TimeCreated").get("SystemTime")
        yield relative_ms(unix_us(stamp), sample["originMs"]), action


def timeline(sample, events, error, driver):
    sent, received = driver["sent"], driver["received"]
    begin, end = sent["at"] - error, received["end"] + error
    owner = state = previous = None
    spans, entries = [], []
    for at, action in events:
        if previous is not None and at < previous:
            raise ValueError("Out-of-order thread events")
        if previous is not None and previous < end and at >= begin:
            if owner != sample["pid"] or state is None:
                raise ValueError("Missing thread ownership or switch-in at PUT start")
            spans.append((max(previous, begin), min(at, end), state))
        if at >= end:
            if action == "running" and state in ("running", "waiting"):
                raise ValueError("Missing final switch-out or ReadyThread")
            break
        if action is None or isinstance(action, int):
            if at > begin:
                raise ValueError("Thread identity changed during PUT")
            owner, state = action, None
        elif action == "running":
            if at >= begin:
                if state in ("running", "waiting"):
                    raise ValueError("Missing switch-out or ReadyThread")
                entries.append(at)
            state = action
        elif action == "wake":
            if at >= begin and state not in ("waiting", "unknown"):
                raise ValueError("Unexpected ReadyThread")
            state = "ready"
        else:
            if at >= begin and state != "running":
                raise ValueError("Missing switch-in")
            state = action
        previous = at
    if not spans or spans[0][0] != begin or spans[-1][1] != end:
        raise ValueError("Incomplete trace coverage")
    certain = sum(sent["end"]+error < t < received["at"]-error for t in entries)
    if not certain <= sample["switches"] <= len(entries):
        raise ValueError("Thread switch count disagrees with driver")
    return spans


def durations(spans, inner, outer):
    def total(state, bounds):
        start, end = bounds
        return sum(max(0, min(b, end)-max(a, start)) for a,b,s in spans if s == state)
    return {state:[total(state, inner), total(state, outer)]
            for state in ("running", "ready", "waiting", "unknown")}


def analyze(row, events, error):
    if not math.isfinite(error) or error < 0:
        raise ValueError("Invalid clock uncertainty")
    sample = windows(row)
    if sample["switches"] is None:
        raise ValueError("Trace alignment requires driver switch counts")
    # ETW timestamps and the native samples are UTC. Shift the trace back
    # to the worker's monotonic scale and widen by the measured uncertainty.
    lo, hi = sample["utcOffsetMs"]
    shift = (lo + hi) / 2
    sample["traceErrorMs"] = error
    error += (hi - lo) / 2
    aligned = ((at - shift, action) for at, action in events)
    spans = timeline(sample, aligned, error, row["driver"])
    start, early, late = sample["dispatch"]
    first, last, end = sample["notification"]
    sample["dispatchMs"] = durations(spans, (start+error, early-error), (start-error, late+error))
    sample["notificationMs"] = durations(spans, (last+error, end-error), (first-error, end+error))
    sample["clockErrorMs"] = error
    return sample


def server_events(files, rows):
    expected = {r["requestId"]: r for r in rows}
    if len(expected) != len(rows):
        raise ValueError("Duplicate PUT request ID")
    result = {}
    for mode, path in files:
        with path.open(encoding="utf8") as log:
            for line in log:
                if "HTTP write interval" in line:
                    raise ValueError("Database tracing during Calc timing")
                if "HTTP request completed" not in line:
                    continue
                text = re.sub(r"\x1b\[[0-9;]*m", "", line)
                fields = dict(re.findall(r'\b(request_id|elapsed_us)="?([a-z0-9-]+)', text))
                key = fields.get("request_id")
                if key not in expected:
                    continue
                row = expected[key]
                if row["mode"] != mode:
                    raise ValueError(f"Wrong server instance for {key}")
                if key in result or int(fields["elapsed_us"]) != row["trace"]["elapsed_us"]:
                    raise ValueError(f"Duplicate or inconsistent server timing for {key}")
                completed = unix_us(text.split()[0])
                sent, received = (row["driver"][p]["utcUs"] for p in ("sent", "received"))
                if not sent + row["trace"]["elapsed_us"] <= completed <= received:
                    raise ValueError(f"Server UTC timestamp outside PUT for {key}")
                result[key] = completed
    if result.keys() != expected.keys():
        raise ValueError("Missing server log entries")
    return result


def local_logs(folder, inputs):
    for workers, mode in enumerate(("serial", "parallel"), 1):
        name = f"save-workers-{workers}.json"
        data = (folder / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != inputs[name]:
            raise ValueError(f"Changed timing input {name}")
        instance = json.loads(data)["config"]["metadata"]["instance"]
        if not re.fullmatch(r"e2e-instance-[0-9a-f]{32}", instance):
            raise ValueError("Invalid server instance")
        yield mode, folder.parent / instance / "server.stdout.log"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("comparison", type=Path)
    parser.add_argument("--request")
    parser.add_argument("--xml", type=Path)
    parser.add_argument("--local-logs", action="store_true", help="check same-run server stdout files")
    parser.add_argument("--clock-error-ms", type=float)
    args = parser.parse_args()
    comparison = json.loads(args.comparison.read_bytes())
    if not comparison["os"].startswith("win32 "):
        parser.error("Expected Windows comparison.json")
    matches = [dict(row, mode=mode) for mode in ("serial", "parallel")
               for row in comparison["scenarios"]["save"][mode]
               if not args.request or row["requestId"] == args.request]
    if args.xml or args.clock_error_ms is not None:
        if not args.xml or args.clock_error_ms is None or not args.request:
            parser.error("Use --request, --xml and --clock-error-ms together")
    if not matches or args.request and len(matches) != 1:
        parser.error("Missing or ambiguous request")
    completed = server_events(local_logs(args.comparison.parent, comparison["inputs"]), matches) if args.local_logs else {}
    for row in matches:
        result = windows(row)
        if args.xml:
            result = analyze(row, thread_events(args.xml, result), args.clock_error_ms)
        if completed:
            result["serverCompletedUtcUs"] = completed[row["requestId"]]
        print(json.dumps(dict(batch=comparison["batch"], mode=row["mode"], **result), allow_nan=False))


if __name__ == "__main__":
    main()
