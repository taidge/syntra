"""Match PDF revision phases, HTTP measurements and Playwright by request ID."""
import argparse
import json
from pathlib import Path
import re
from uuid import UUID

PHASES = "access precondition read compare input inspect quota stage commit".split()
LOCAL = "reserve copy queue prepare create write_all close resume finish".split()
DB = "checkout_wait sql_run writer_wait reserve_wait finish_wait commit_wait".split()


def number(fields, name):
    value = fields.get(name, "")
    if not value.isdecimal():
        raise ValueError(f"invalid or missing {name}")
    return int(value)


def measurements(lines):
    """Durations are differences of monotonic offsets, never wall-clock times."""
    requests = {}
    for line in lines:
        line = re.sub(r"\x1b\[[0-9;]*m", "", line)
        phase = "handlers::pdf: PDF revision " in line
        if not phase and "request_observability: HTTP " not in line:
            continue
        fields = dict(re.findall(r'(\w+)="?([^\s"]+)', line))
        key = fields.get("request_id", "")
        if not phase and key not in requests:
            continue
        if str(UUID(key)) != key:
            raise ValueError("invalid request ID")
        row = requests.setdefault(key, dict(request_id=key, phases_us={}))
        if "http_us" in row:
            raise ValueError(f"{key}: duplicate HTTP completion or late phase")
        elapsed = number(fields, "elapsed_us")
        if phase:
            restore = fields.get("restore")
            operation = "restore" if restore == "true" else "save"
            if restore not in ("true", "false") or row.setdefault("operation", operation) != operation:
                raise ValueError(f"{key}: inconsistent operation")
            step = fields.get("phase")
            previous = row.get("step")
            if previous:
                if elapsed < row["offset"]:
                    raise ValueError(f"{key}: clock moved backwards")
                row["phases_us"][previous] = elapsed - row["offset"]
            count = len(row["phases_us"])
            expected = PHASES[count] if count < len(PHASES) else "done"
            if "outcome" in row or not (step == expected or step == "failed" and previous):
                raise ValueError(f"{key}: expected {expected}, found {step}")
            if step in ("done", "failed"):
                row["outcome"] = step
                if step == "failed":
                    row["failed_phase"] = previous
            row.update(step=step, offset=elapsed)
            continue

        if not row.get("outcome") or elapsed < row.pop("offset"):
            raise ValueError(f"{key}: missing terminal phase or invalid HTTP duration")
        del row["step"]
        phases = row["phases_us"]
        row.update(http_us=elapsed, outside_phases_us=elapsed - sum(phases.values()))
        row["db_us"] = {k: number(fields, k + "_us") for k in DB[:2]}
        if "HTTP request completed " not in line:
            if row["outcome"] != "failed" or not re.search(r"HTTP (429|503) response ", line):
                raise ValueError(f"{key}: unexpected HTTP event")
            continue
        row["db_us"].update({k: number(fields, k + "_us") for k in DB[2:]})
        writes = number(fields, "local_writes")
        local = {k: number(fields, f"local_{k}_us") for k in LOCAL}
        if number(fields, "local_write_us") != local["create"] + local["write_all"] + local["close"]:
            raise ValueError(f"{key}: incomplete file write breakdown")
        if writes > 1 or sum(local.values()) > (phases.get("stage", 0) if writes else 0):
            raise ValueError(f"{key}: inconsistent local storage measurements")
        if writes:
            row["local_us"] = local
        if row["outcome"] == "done":
            if not writes or fields.get("transaction_stage") != "pdf_revision" or fields.get("transaction_finished") != "true":
                raise ValueError(f"{key}: missing completed local write or PDF transaction")
            row["transaction_us"] = number(fields, "transaction_elapsed_us")
            if row["transaction_us"] > phases["commit"]:
                raise ValueError(f"{key}: transaction exceeds commit")
    if not requests:
        raise ValueError("no PDF revision logs")
    for key, row in requests.items():
        if "http_us" not in row:
            raise ValueError(f"{key}: incomplete log at {row['step']}")
    return requests


def annotations(suite):
    for child in suite.get("suites", []):
        yield from annotations(child)
    for spec in suite.get("specs", []):
        for test in spec["tests"]:
            for result in test["results"]:
                for item in result["annotations"]:
                    if item["type"] == "pdf-revision":
                        yield test["projectName"], spec["title"], json.loads(item["description"])


def correlate(requests, report):
    for project, title, client in annotations(report):
        key = client["request_id"]
        row = requests.get(key)
        if not row or "client_us" in row:
            raise ValueError(f"{key}: unmatched or duplicate client request")
        status = client["status"]
        if (client["operation"] != row["operation"] or client["client"] not in ("api", "browser")
                or type(client["elapsed_us"]) is not int or client["elapsed_us"] <= 0
                or type(status) is not int or not (status == 200 or 400 <= status <= 599)
                or (status == 200) != (row["outcome"] == "done")):
            raise ValueError(f"{key}: inconsistent client result")
        row.update(project=project, test=title, client=client["client"],
                   client_us=client["elapsed_us"], status=status)
    for key, row in requests.items():
        if "client_us" not in row:
            raise ValueError(f"{key}: missing client request")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--report", type=Path, help="Playwright JSON from the same run")
    args = parser.parse_args()
    with args.log.open(encoding="utf-8") as stream:
        requests = measurements(stream)
    if args.report:
        correlate(requests, json.loads(args.report.read_bytes()))
    print(json.dumps(sorted(requests.values(), key=lambda r: r.get("client_us", r["http_us"]),
                            reverse=True), indent=2))
