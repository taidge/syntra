"""Join watch-pdf-exit.ps1 snapshots to print attempts from the same instance."""
import argparse
from collections import Counter, defaultdict
from datetime import UTC, datetime, timedelta
import json
from pathlib import Path
import re
from urllib.parse import urlsplit
from zipfile import ZipFile


def read_samples(lines, parent=None):
    by_pid = defaultdict(list)
    watch = None
    for line in lines:
        row = json.loads(line)
        if row["event"] == "watch":
            if watch is not None or by_pid:
                raise ValueError("Mixed PDF test processes")
            if parent is not None and row.get("server") != parent:
                raise ValueError("Wrong PDF test process")
            watch = datetime.fromisoformat(row["utc"])
            if watch.tzinfo is None:
                raise ValueError("Missing PDF watcher time zone")
            continue
        if parent is not None and watch is None:
            raise ValueError("Missing PDF test identity")
        if row["event"] in ("start", "sample", "exit"):
            attempts = by_pid[row["pid"]]
            if row["event"] == "start" or not attempts:
                attempts.append([])
            attempts[-1].append(row)
    if parent is not None and watch is None:
        raise ValueError("Missing PDF test identity")
    return by_pid, watch


def thread_activity(samples):
    """Track same-thread observations, never bridge partial or missing polls."""
    totals = Counter()
    previous = {}
    longest = None
    for sample in samples:
        details = sample.get("detail")
        if sample.get("partial") or details is None or not sample.get("threads"):
            previous = {}
            continue
        assert len(details) == sum(sample["threads"].values())
        current = {}
        unknown = pending = False
        for item in details:
            if item is None:
                totals["unavailable"] += 1
                unknown = True
                continue
            key = item["tid"], item["birth"]
            assert key not in current
            age = sample.get("age_ms")
            since, count = age, 1
            old, began, seen = previous.get(key, (None, None, 0))
            if (age is not None and began is not None and age >= began and
                    item["state"] == old["state"] == "Ready" and
                    item["pending"] is False and old["pending"] is False and
                    item["cycles"] is not None and item["cycles"] == old["cycles"]):
                since, count = began, seen + 1
                if not longest or age - since > longest["span_ms"]:
                    longest = dict(tid=key[0], birth=key[1], first_ms=since, last_ms=age,
                                   span_ms=age-since, samples=count)
            current[key] = item, since, count
            unknown |= item["pending"] is None
            pending |= item["pending"] is True
            if item["state"] != "Ready":
                continue
            totals["ready"] += 1
            if item["pending"] is True:
                totals["ready_pending"] += 1
            elif item["pending"] is None:
                totals["ready_unknown"] += 1
            if old and old["state"] == "Ready" and None not in (old["cycles"], item["cycles"]):
                delta = item["cycles"] - old["cycles"]
                totals["ready_progress" if delta > 0 else "ready_static" if delta == 0 else "invalid_cycles"] += 1
        totals["pending" if pending else "unknown" if unknown else "clear"] += 1
        previous = current
    result = dict(totals)
    if longest:
        result["longest_ready_unchanged"] = longest
    return result


def statuses(samples):
    # A queried code is independent of a signalled handle. Retain even the
    # final sample that straddles a receipt, a kill call or the exit time.
    codes = Counter(str(s["status_code"]) for s in samples if "status_code" in s)
    if not codes:
        return {}
    return dict(unsignalled_status=dict(codes), unqueried=len(samples)-sum(codes.values()))


def activity(samples):
    """A delta requires two observed endpoints."""
    valid = [s for s in samples if not s.get("partial") and "threads" in s]
    result = {"samples": len(samples), "usable": len(valid)}
    # A ready thread can coexist with many waiters. Preserve the difference
    # between that case and a process whose remaining threads are all ready.
    states = Counter()
    for sample in valid:
        threads = {key for key, count in sample["threads"].items() if count > 0}
        if not threads:
            states["empty"] += 1
        elif threads == {"Ready"}:
            states["ready_only"] += 1
        elif "Ready" in threads:
            states["ready_mixed"] += 1
        elif all(key.startswith("Wait.") for key in threads):
            states["waiting_only"] += 1
        else:
            states["other"] += 1
    result["thread_states"] = dict(states)
    result.update(statuses(samples))
    if evidence := thread_activity(samples):
        result["thread_queries"] = evidence
    if len(valid) >= 2:
        first, last = valid[0], valid[-1]
        result["span_ms"] = last["age_ms"] - first["age_ms"]
        for k in ("cpu_ms", "read_bytes", "write_bytes", "other_io"):
            if k in first and k in last:
                result[k] = last[k] - first[k]
        result["running_samples"] = sum(s["threads"].get("Running", 0) > 0 for s in valid)
        result["priority"] = sorted({s["priority"] for s in valid if "priority" in s})
    return result


def record_cleanup(line, cleanup):
    match = re.search(r"PDF workspace cleanup slot_id=(\d+) cleanup_ms=(\d+)"
                      r"(?: retries=([0-6]) removed=(true|false))?\s*$", line)
    if not match or int(match[1]) in cleanup:
        raise ValueError("Invalid or duplicate workspace cleanup")
    entry = dict(workspace_cleanup_ms=int(match[2]))
    if match[3] is not None:
        entry.update(workspace_retries=int(match[3]), workspace_removed=match[4] == "true")
    cleanup[int(match[1])] = entry


def summarize(log, observations, parent=None):
    # A blocking worker may finish after the HTTP response and after later
    # exports. Keep only renderer records, and correlate by slot, never PID.
    cleanup = {}
    events = list(browser_events(log, observations, parent, cleanup))
    for event in events:
        if event.get("slot_id") in cleanup:
            event.update(cleanup[event["slot_id"]])
        yield event


def browser_events(log, observations, parent, cleanup):
    by_pid, watch = read_samples(observations, parent)
    for line in log:
        line = re.sub(r"\x1b\[[\d;]*m", "", line)
        if "PDF workspace cleanup " in line:
            record_cleanup(line, cleanup)
            continue
        if "pdf_renderer: PDF browser " not in line and "pdf_renderer::pool: PDF browser " not in line:
            continue
        identity = re.search(r"(?:pdf_export|writer_layout|html_export)\{request_id=([0-9a-f-]{36})\}", line)
        if timeout := re.search(r"PDF browser capacity timeout capacity_ms=(\d+)", line):
            slot = re.search(r"slot_id=(\d+)", line)
            yield dict(event="capacity_timeout", request_id=identity[1] if identity else None,
                       slot_id=int(slot[1]) if slot else None,
                       capacity_ms=int(timeout[1]), reported_utc=datetime.fromisoformat(line.split()[0]).isoformat())
            continue
        event = re.search(r"pdf_renderer: PDF browser (?:exited|stopped) (?=prepare_ms=)", line)
        if not event:
            continue
        # Tracing spans precede the event. Their UUIDs can start with
        # digits, but those prefixes are never numeric renderer fields.
        payload = line[event.end():]
        fields = {k: int(v) for k, v in re.findall(r"(\w+)=([0-9]+)(?=\s|$)", payload)}
        fields.update({k: v == "true" for k, v in re.findall(
            r"\b(kill_ok|deferred|restart|pending|exited_ok)=(true|false)\b", payload)})
        if "exited_ok" in fields and ("published_ms" in fields or "stop_ms" in fields):
            raise ValueError("Conflicting PDF exit status")
        if "browser_pid" not in fields:
            raise ValueError("Cannot correlate a PDF renderer log without browser_pid")
        pid = fields["browser_pid"]
        attempts = by_pid.get(pid, [])
        result = {**fields, "match": "unobserved"}
        if ticket := re.search(r"probe\{ticket=(Print\d+)\}", line):
            result["ticket"] = ticket[1]
        if identity:
            result["request_id"] = identity[1]
        if "stop_ms" in fields:
            result["kill_call_ms"] = fields["kill_return_ms"] - fields["stop_ms"]
            result["reap_ms"] = fields["exit_ms"] - fields["kill_return_ms"]
        # A published Windows status can end the request before the
        # process handle is signalled. Keep that cleanup time separate.
        decision = fields.get("published_ms", fields.get("stop_ms", fields["exit_ms"]))
        if "published_ms" in fields:
            if ("stop_ms" in fields or fields.get("published_code") in (None, 259)
                    or not fields.get("deferred") or "receipt_ms" not in fields
                    or not fields["receipt_ms"] <= decision <= fields["exit_ms"]):
                raise ValueError("Inconsistent PDF exit publication")
            result["reap_ms"] = fields["exit_ms"] - decision
        if "receipt_ms" in fields:
            result["after_receipt_ms"] = decision - fields["receipt_ms"]
        if "retired_ms" in fields and (
            fields.get("published_code") != 0 or "published_ms" not in fields or
            not decision <= fields["retired_ms"] <= fields.get("wait_start_ms", -1)
        ):
            raise ValueError("Invalid PDF permit transfer")
        if "first_status_ms" in fields:
            first = fields["first_status_ms"]
            if "receipt_ms" not in fields or not fields["receipt_ms"] <= first <= decision:
                raise ValueError("Invalid first PDF exit status time")
            result["status_after_receipt_ms"] = first - fields["receipt_ms"]
            result["decision_after_status_ms"] = decision - first
        if "wait_start_ms" in fields:
            handoff = fields.get("kill_return_ms", fields.get("published_ms"))
            wait = fields["wait_start_ms"]
            if handoff is None or not handoff <= wait <= fields["exit_ms"]:
                raise ValueError("Invalid PDF cleanup timeline")
            result["before_wait_ms"] = wait - handoff
            result["blocking_wait_ms"] = fields["exit_ms"] - wait
            if "stop_ms" in fields:
                if fields.get("deferred") and not fields.get("pending"):
                    raise ValueError("Deferred PDF cleanup without a pending kill")
                result["inline_pending"] = bool(fields.get("pending") and not fields.get("deferred"))
        # Windows can reuse a PID in seconds. Match the creation time to
        # the server's spawn window. A delayed log may shift its lower bound.
        reported = datetime.fromisoformat(line.split()[0]).astimezone(UTC)
        result["reported_utc"] = reported.isoformat(timespec="microseconds")
        probe = re.search(r'print_probe\{fixture="([a-z0-9-]+)" phase="(original|reopened)"\}', line)
        if probe:
            result["fixture"], result["phase"] = probe.groups()
        elif fixture := re.search(r'pagination\{fixture="([a-z0-9-]+)"\}', line):
            result["fixture"] = fixture.group(1)
        origin = reported - timedelta(milliseconds=fields["exit_ms"])
        result["started_utc"] = origin.astimezone(UTC).isoformat(timespec="milliseconds")
        candidates = [rows for rows in attempts if rows[0]["event"] == "start"
                      and -250 <= (datetime.fromisoformat(rows[0]["utc"]) - origin).total_seconds() * 1000
                      <= fields["spawn_ms"] + 10]
        if len(candidates) != 1:
            if attempts:
                result["match"] = "ambiguous" if candidates else "clock-mismatch"
            elif watch is not None and watch > reported:
                # Compare the two logged UTC timestamps directly. A delayed
                # report is not evidence of when the browser actually exited.
                result["watch_after_report_us"] = (watch - reported) // timedelta(microseconds=1)
            yield result
            continue
        rows, = candidates
        exits = [r for r in rows if r["event"] == "exit"]
        if len(exits) != 1 or rows[-1]["event"] != "exit":
            result["match"] = "incomplete"
            yield result
            continue
        end_age = exits[0]["age_ms"]
        if not 0 <= end_age <= fields["exit_ms"] + 10:
            result["match"] = "invalid-exit-clock"
            yield result
            continue
        result.update(match="observed", process_ms=end_age, exit_code=exits[0]["code"])
        if "wait_start_ms" in fields:
            # ExitTime is relative to process creation, somewhere inside
            # spawn_ms. Intersect that uncertainty interval with the wait.
            wait, end = fields["wait_start_ms"], fields["exit_ms"]
            early = min(end, max(wait, end_age))
            late = min(end, max(wait, end_age + fields["spawn_ms"]))
            result["blocking_wait_split_ms"] = {
                "before_exit_time": early - wait,
                "uncertain": late - early,
                "after_exit_time": end - late,
            }
        if "exited_ok" in fields and fields["exited_ok"] != (result["exit_code"] == 0):
            raise ValueError("Signalled PDF status differs from final exit code")
        if "published_code" in fields and fields["published_code"] != result["exit_code"]:
            raise ValueError("Published PDF status differs from final exit code")
        result.update(statuses([r for r in rows if r["event"] == "sample"]))
        # ExitTime can predate a signalled handle. Keep samples taken
        # after that timestamp separate from normal process activity.
        samples = [r for r in rows if r["event"] == "sample"
                   and 0 <= r["age_ms"] < fields["exit_ms"] - fields["spawn_ms"]]
        if "published_ms" in fields:
            result["after_publication"] = activity([s for s in samples if s["age_ms"] > decision])
        later = [s for s in samples if s["age_ms"] > end_age]
        if later:
            result["after_exit_time"] = activity(later)
            result["last_unsignalled_ms"] = max(s["age_ms"] for s in later)
            if "stop_ms" in fields:
                # The process was created during spawn, not necessarily at
                # offset zero. Exclude uncertain samples from both windows.
                before = fields["stop_ms"] - fields["spawn_ms"]
                result["exit_before_stop_ms"] = max(0, before - end_age)
                result["after_exit_before_stop"] = activity([s for s in later if s["age_ms"] < before])
                result["after_exit_after_kill"] = activity(
                    [s for s in later if s["age_ms"] > fields["kill_return_ms"]])
        if "observed_age_ms" in exits[0]:
            result["observed_age_ms"] = exits[0]["observed_age_ms"]
        samples = [s for s in samples if s["age_ms"] < end_age]
        # Process age starts somewhere within spawn_ms. Exclude observations
        # that could fall on either side of the confirmed write or stop call.
        if "receipt_ms" in fields:
            end = decision - fields["spawn_ms"]
            result["after_receipt"] = activity(
                [s for s in samples if fields["receipt_ms"] < s["age_ms"] < end])
        if "kill_return_ms" in fields:
            result["after_kill"] = activity([s for s in samples if s["age_ms"] > fields["kill_return_ms"]])
        yield result


def deadline_candidates(timestamp, elapsed, attempts, *, request_id=None, require_receipt=True):
    start = datetime.fromisoformat(timestamp)
    candidates = []
    tagged = any("request_id" in attempt for attempt in attempts)
    for attempt in attempts:
        if attempt.get("event") == "capacity_timeout":
            continue
        if tagged:
            if not request_id or attempt.get("request_id") != request_id:
                continue
        elif "timeout_ms" not in attempt or (require_receipt and "receipt_ms" not in attempt):
            continue
        origin = datetime.fromisoformat(attempt["started_utc"])
        offset = round((origin - start).total_seconds() * 1000)
        item = dict(attempt, offset_ms=offset)
        if "timeout_ms" in attempt:
            item["deadline_ms"] = offset + attempt["timeout_ms"]
        if tagged or (offset >= -10 and abs(item["deadline_ms"] - elapsed) <= 250):
            candidates.append(item)
    candidates.sort(key=lambda item: item["offset_ms"])
    return candidates


def deadline_intervals(attempts, elapsed):
    """Wall time, not summed process durations. Only combine one identified request."""
    events = {0: [0, 0], round(elapsed): [0, 0]}
    for row in attempts:
        start = row["offset_ms"]
        decision = row.get("published_ms", row.get("stop_ms", row["exit_ms"]))
        intervals = [(row.get("receipt_ms"), decision),
                     (row.get("kill_return_ms", row.get("published_ms")) if row.get("deferred") else None,
                      row["exit_ms"])]
        for index, (begin, end) in enumerate(intervals):
            if begin is None:
                continue
            if begin > end:
                raise ValueError("Reversed PDF timing interval")
            events.setdefault(max(0, start+begin), [0, 0])[index] += 1
            events.setdefault(max(0, start+end), [0, 0])[index] -= 1
    waiting = cleanup = previous = 0
    result = dict(after_receipt_ms=0, deferred_ms=0, overlap_ms=0, deferred_after_response_ms=0)
    for point, (wait_delta, cleanup_delta) in sorted(events.items()):
        duration = point-previous
        if previous < round(elapsed):
            if waiting:
                result["after_receipt_ms"] += duration
            if cleanup:
                result["deferred_ms"] += duration
                if waiting:
                    result["overlap_ms"] += duration
        elif cleanup:
            result["deferred_after_response_ms"] += duration
        waiting += wait_delta
        cleanup += cleanup_delta
        previous = point
    return result


def pool_occupancy(attempts, request_id, started, elapsed):
    """Estimate concurrent permits from the same instance's complete log.

    An active permit can transfer to a bounded cleanup pool. A timed-out
    waiter owns neither kind of permit and has no browser PID.
    """
    start = datetime.fromisoformat(started)
    end = round(elapsed)
    events = defaultdict(list)
    # Index attempts, not PIDs. Windows can reuse a PID within one trace.
    for index, row in enumerate(attempts):
        own = request_id is None or row.get("request_id") == request_id
        timeout = row.get("event") == "capacity_timeout"
        time = row["reported_utc" if timeout else "started_utc"]
        offset = round((datetime.fromisoformat(time) - start).total_seconds()*1000)
        released = offset if timeout else offset + row["exit_ms"]
        queued = offset - row.get("capacity_ms", 0) if own else offset
        if released <= 0 or queued >= end:
            continue
        cleanup = row.get("kill_return_ms", row.get("published_ms")) if row.get("deferred") else None
        if queued > offset or released < offset or cleanup is not None and not 0 <= cleanup <= row["exit_ms"]:
            raise ValueError("Invalid PDF permit interval")
        events[max(0, queued)].append((index, "queued"))
        if not timeout:
            events[min(end, max(0, offset))].append((index, "active"))
            if cleanup is not None:
                events[min(end, max(0, offset + cleanup))].append((index, "cleanup"))
            if "retired_ms" in row:
                events[min(end, max(0, offset + row["retired_ms"]))].append((index, "retired"))
        events[min(end, released)].append((index, None))
    active = {}
    previous = 0
    result = dict(peak_active=0, peak_retired=0, peak_queued=0, peak_held=0,
                  joint_full_ms=0, queued_joint_full_ms=0, joint_windows=[],
                  queue_ms=0, full_ms=0, full_cleanup_ms=0, queued_full_ms=0, retired_full_ms=0,
                  queued_full_cleanup_ms=0, inconsistent_ms=0, cleanup_windows=[])
    for point, changes in sorted(events.items()):
        duration = point - previous
        waiting = sum(state == "queued" for state in active.values())
        holding = [i for i, state in active.items() if state in ("active", "cleanup")]
        retired = sum(state == "retired" for state in active.values())
        result["peak_active"] = max(result["peak_active"], len(holding))
        result["peak_retired"] = max(result["peak_retired"], retired)
        result["peak_queued"] = max(result["peak_queued"], waiting)
        if waiting:
            result["queue_ms"] += duration
        # BROWSERS in pdf_renderer.rs has four permits. Delayed logging
        # can shift inferred starts. Never report impossible overlaps as full.
        if len(holding) > 4 or retired > 2:
            result["inconsistent_ms"] += duration
        else:
            result["peak_held"] = max(result["peak_held"], len(holding) + retired)
            if retired == 2:
                result["retired_full_ms"] += duration
        if retired <= 2 and len(holding) == 4:
            result["full_ms"] += duration
            if waiting:
                result["queued_full_ms"] += duration
            if retired == 2:
                result["joint_full_ms"] += duration
                if waiting:
                    result["queued_joint_full_ms"] += duration
                result["joint_windows"].append(dict(
                    start_ms=previous, end_ms=point, queued=waiting,
                    holders=sorted(attempts[i]["browser_pid"] for i in holding),
                    retired=sorted(attempts[i]["browser_pid"] for i, state in active.items() if state == "retired")))
            if all(active[i] == "cleanup" for i in holding):
                result["full_cleanup_ms"] += duration
                if waiting:
                    result["queued_full_cleanup_ms"] += duration
                result["cleanup_windows"].append(dict(
                    start_ms=previous, end_ms=point, queued=waiting,
                    holders=sorted((dict(pid=attempts[i]["browser_pid"], request_id=attempts[i].get("request_id"),
                                         reason="kill" if "kill_return_ms" in attempts[i] else "published")
                                    for i in holding), key=lambda item: item["pid"])))
        for index, state in changes:
            if state is None:
                active.pop(index, None)
            else:
                active[index] = state
        previous = point
    return result


def permits(log, attempts):
    """Replay the lock order. Never fill gaps with estimated process exit times."""
    events = []
    cleanup = {}
    for line in log:
        line = re.sub(r"\x1b\[[\d;]*m", "", line)
        if "PDF workspace cleanup " in line:
            record_cleanup(line, cleanup)
        if "PDF permit " in line:
            match = re.search(r'PDF permit sequence=(\d+) ns=(\d+) slot_id=(\d+) action="(\w+)"', line)
            if not match:
                raise ValueError("Invalid permit event")
            events.append((*map(int, match.group(1, 2, 3)), match[4]))
    rows = {r.get("slot_id"): r for r in attempts}
    if not events or len(rows) != len(attempts) or None in rows:
        raise ValueError("Missing or duplicate browser slot records")
    if any(slot not in rows or rows[slot].get("event") == "capacity_timeout" for slot in cleanup):
        raise ValueError("Workspace cleanup without a browser")
    queued, active, retired, done = set(), set(), set(), set()
    standby = []
    promotion = None
    totals = Counter(transfers=0, promotions=0, out_of_order=0)
    windows = []
    start = 0
    for expected, (sequence, ns, slot, action) in enumerate(sorted(events), 1):
        if sequence != expected or ns < start or slot not in rows or slot in done:
            raise ValueError(f"Invalid permit sequence at {expected}")
        if promotion is not None and (slot != promotion or action != "promoted"):
            raise ValueError("Missing immediate cleanup permit promotion")
        dt = ns - start
        totals["peak_active"] = max(totals["peak_active"], len(active))
        totals["peak_retired"] = max(totals["peak_retired"], len(retired))
        totals["peak_queued"] = max(totals["peak_queued"], len(queued))
        totals["peak_held"] = max(totals["peak_held"], len(active) + len(retired))
        totals["queue_ns"] += dt if queued else 0
        totals["full_ns"] += dt if len(active) == 4 else 0
        totals["retired_full_ns"] += dt if len(retired) == 2 else 0
        if len(active) == 4 and len(retired) == 2 and dt:
            totals["joint_full_ns"] += dt
            totals["queued_joint_full_ns"] += dt if queued else 0
            windows.append(dict(start_ns=start, end_ns=ns, queued=sorted(queued),
                                active=sorted(active), retired=sorted(retired)))
        start = ns
        row = rows[slot]
        timeout = row.get("event") == "capacity_timeout"
        exited = row.get("exited_ok") is True
        if action == "queued" and slot == sequence and (len(active) == 4 or queued):
            queued.add(slot)
        elif action in ("admitted", "expired") and (slot == sequence or slot in queued):
            queued.discard(slot)
            if timeout != (action == "expired"):
                raise ValueError("Capacity timeout does not match permit")
            if timeout:
                done.add(slot)
            else:
                if len(active) == 4:
                    raise ValueError("Too many running browsers")
                if queued and min(queued) < slot:
                    totals["out_of_order"] += 1
                active.add(slot)
        elif (action == "retired" and slot in active and slot not in standby and len(retired) < 2
              and ("retired_ms" in row or exited)):
            totals["transfers"] += 1
            active.remove(slot)
            retired.add(slot)
        elif (action == "standby" and slot in active and slot not in standby and len(retired) == 2
              and "retired_ms" not in row and (row.get("published_code") == 0 or exited)):
            standby.append(slot)
        elif action == "promoted" and slot == promotion:
            promotion = None
            standby.pop(0)
            active.remove(slot)
            retired.add(slot)
            totals["promotions"] += 1
            totals["transfers"] += 1
        elif action == "released" and slot in retired:
            retired.remove(slot)
            done.add(slot)
            if standby:
                promotion = standby[0]
        elif action == "released" and slot in active and "retired_ms" not in row:
            if slot in standby:
                standby.remove(slot)
            elif row.get("published_code") == 0 or exited:
                raise ValueError("Missing successful publication event")
            active.remove(slot)
            done.add(slot)
        else:
            raise ValueError(f"Invalid {action} for slot {slot}")
    if promotion is not None or done != rows.keys():
        raise ValueError("Missing permit releases")
    return dict(totals, workspace_cleanup_ms={k:v["workspace_cleanup_ms"] for k,v in cleanup.items()},
                workspace_retries={k:v["workspace_retries"] for k,v in cleanup.items() if "workspace_retries" in v},
                failed_cleanup=[k for k,v in cleanup.items() if v.get("workspace_removed") is False],
                joint_full_ns=totals["joint_full_ns"], queued_joint_full_ns=totals["queued_joint_full_ns"],
                joint_windows=windows, processes={k: v.get("browser_pid") for k,v in rows.items()},
                timeouts=sum(a.get("event") == "capacity_timeout" for a in attempts))


def verify_prints(directory, attempts, result):
    """Check every PDF from the opt-in production renderer probe, including work after saturation."""
    import hashlib
    import pymupdf
    tickets = {f"Print{i:03}" for i in range(96)}
    if {path.stem for path in directory.glob("*.pdf")} != tickets or any(directory.glob("*.error")):
        raise ValueError("Missing, unexpected or failed prints")
    if {row.get("ticket") for row in attempts} != tickets or result["timeouts"]:
        raise ValueError("Missing browser attempts or capacity timeout")
    if result["out_of_order"]:
        raise ValueError("Browser admission bypassed an earlier waiter")
    # Each marker needs one eventual success, with at most one discarded print.
    final = Counter(row["ticket"] for row in attempts if "stop_ms" not in row)
    retries = Counter(row["ticket"] for row in attempts if row.get("restart"))
    if (final != Counter(tickets) or any(count > 1 for count in retries.values()) or
            len(attempts) != len(tickets) + sum(retries.values()) or
            any(row.get("published_code") != 0 and row.get("exited_ok") is not True
                for row in attempts if "stop_ms" not in row)):
        raise ValueError("Missing or duplicate successful browser attempt")
    # A stopped browser and its replacement share a single workspace.
    cleaned = Counter(row["ticket"] for row in attempts if row.get("workspace_removed"))
    if cleaned != Counter(tickets) or any(row.get("workspace_removed") is False for row in attempts):
        raise ValueError("Missing, failed or duplicate PDF workspace cleanup")
    digests = {}
    for name in sorted(tickets):
        data = (directory / (name + ".pdf")).read_bytes()
        with pymupdf.open(stream=data, filetype="pdf") as document:
            if len(document) != 1 or document.is_repaired or document[0].get_text().strip() != name:
                raise ValueError(f"Wrong PDF contents for {name}")
        digests[name] = hashlib.sha256(data).hexdigest()
    result["prints"] = digests
    result["longest_wait_ms"] = max(row["capacity_ms"] for row in attempts)
    result["restarts"] = sum(retries.values())
    if not result["queued_joint_full_ns"]:
        raise ValueError("No measured queue while both permit pools were full")


def pool_summary(attempts):
    """Wall-clock occupancy, including requests that never spawned a process."""
    if not attempts:
        raise ValueError("No PDF capacity records")
    end = max(datetime.fromisoformat(a["reported_utc"]) for a in attempts)
    start = min(datetime.fromisoformat(a.get("started_utc", a["reported_utc"])) -
                timedelta(milliseconds=a.get("capacity_ms", 0)) for a in attempts)
    summary = pool_occupancy(attempts, None, start.isoformat(), (end-start).total_seconds()*1000)
    summary.update(
        launches=sum("browser_pid" in a for a in attempts),
        timeouts=sum(a.get("event") == "capacity_timeout" for a in attempts),
        transfers=sum("retired_ms" in a for a in attempts),
        max_queue_ms=max(a.get("capacity_ms", 0) for a in attempts),
        max_retired_ms=max((a["exit_ms"] - a["retired_ms"] for a in attempts if "retired_ms" in a), default=0),
    )
    return summary


def failed_prints(trace, attempts):
    """Use the server-generated ID even for work logged after a timeout.
    Only use the shared deadline estimate on logs without request IDs.
    """
    reasons = {"after PDF trailer while waiting for browser exit": "trailer",
               "at the document deadline": "document", "waiting for browser capacity": "capacity"}
    with ZipFile(trace) as archive:
        for member in archive.namelist():
            if not member.endswith(".network"):
                continue
            with archive.open(member) as stream:
                for line in stream:
                    row = json.loads(line).get("snapshot", {})
                    request, response = row.get("request", {}), row.get("response", {})
                    if response.get("status") != 400 or request.get("method") != "POST":
                        continue
                    route = re.search(r"/(?:export/(pdf|html)|(note-preview))$", urlsplit(request["url"]).path)
                    if not route:
                        continue
                    kind = route[1] or route[2]
                    content = response.get("content", {})
                    body = archive.read(content["_file"]) if "_file" in content else content.get("text")
                    if not body:
                        continue
                    try:
                        error = json.loads(body).get("error")
                    except (ValueError, AttributeError):
                        continue
                    message = str(error.get("message", "")) if isinstance(error, dict) else ""
                    # The document deadline names the requested format.
                    # Writer also uses the PDF renderer for individual passes.
                    timeout = next((label for reason, label in reasons.items()
                                    if any(f"{fmt} rendering timed out {reason}" in message
                                           for fmt in (kind.upper(), "PDF"))), None)
                    if not timeout:
                        continue
                    elapsed = row["time"]
                    ids = [h["value"] for h in response.get("headers", [])
                           if h["name"].lower() == "x-request-id"]
                    request_id = ids[0] if len(ids) == 1 else None
                    candidates = deadline_candidates(row["startedDateTime"], elapsed, attempts,
                                                     request_id=request_id, require_receipt=timeout == "trailer")
                    result = dict(format=kind, started_utc=row["startedDateTime"], duration_ms=elapsed,
                                  timeout=timeout,
                                  request_id=request_id, candidates=candidates)
                    timeouts = [r for r in attempts if r.get("event") == "capacity_timeout"
                                and request_id and r.get("request_id") == request_id]
                    if len(timeouts) > 1:
                        raise ValueError("Duplicate PDF capacity timeout")
                    if timeouts:
                        result["capacity_timeout"] = timeouts[0]
                    if request_id and (timeouts or candidates) and all(c.get("request_id") == request_id for c in candidates):
                        result["intervals"] = deadline_intervals(candidates, elapsed)
                        result["pool"] = pool_occupancy(attempts, request_id, row["startedDateTime"], elapsed)
                    yield result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--log-only", action="store_true",
                        help="Read renderer timings without joining Windows process samples")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--pagination", dest="log", action="store_const", const="pagination.log")
    source.add_argument("--print-probes", dest="log", action="store_const", const="syntra.log")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--pool", action="store_true", help="Report browser capacity for the entire server instance")
    mode.add_argument("--check-prints", action="store_true", help="Require real 4+2 contention and verify the 96 probe PDFs")
    mode.add_argument("--permits", action="store_true", help="Replay exact slot events from a complete debug log")
    mode.add_argument("--trace", type=Path, help="Playwright trace.zip for a failed PDF export, HTML export or note preview")
    args = parser.parse_args()
    if args.log and (args.check_prints or args.trace):
        parser.error("--check-prints and --trace require a server log")
    directory = args.directory
    filename = args.log or "server.stdout.log"
    samples = directory / "pdf-process.jsonl"
    with (directory / filename).open(encoding="utf8") as log:
        if args.permits or args.check_prints:
            lines = list(log)
            attempts = list(summarize(lines, ()))
            result = permits(lines, attempts)
            if args.check_prints:
                verify_prints(directory, attempts, result)
            attempts = [result]
        elif args.log_only or (args.trace or args.pool) and not samples.exists():
            attempts = list(summarize(log, ()))
        else:
            with samples.open(encoding="utf8") as observations:
                identity = {"pagination.log": "pagination.pid", "syntra.log": "syntra/probe.pid"}.get(args.log)
                parent = int((directory/identity).read_text()) if identity else None
                attempts = list(summarize(log, observations, parent))
    if args.pool:
        attempts = [pool_summary(attempts)]
    elif args.trace:
        attempts = list(failed_prints(args.trace, attempts))
        if not attempts:
            parser.error("No recorded print or preview timeout in this trace")
    for attempt in attempts:
        print(json.dumps(attempt))
