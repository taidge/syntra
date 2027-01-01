"""Correlate Windows snapshots with the measured SQLite setup worker."""
from collections import Counter
import json
from pathlib import Path
import sys


def process_io(samples):
    # Only complete pairs inside the stage count. Keep a missing counter
    # distinct from a successful read with no observed transfers.
    first = last = None
    pending = []
    keys = ("Reads", "Writes", "Other", "ReadBytes", "WriteBytes", "OtherBytes")
    for row, thread in samples:
        before, after = row["io_before"], row["io_after"]
        if before is None or after is None:
            continue
        for key in keys:
            assert (last[key] if last else 0) <= before[key] <= after[key], "I/O counter reversed"
        first = first or before
        last = after
        if thread["pending"] is True:
            pending.append(dict(before_us=row["before_us"], after_us=row["after_us"],
                                state=thread["state"], delta={k: after[k] - before[k] for k in keys}))
    return ({k: last[k] - first[k] for k in keys} if first else {}), pending


def stage_samples(record, snapshots):
    durations = record["stages_us"]
    length = sum(us for _, us in durations)
    assert length == record["elapsed_us"] and all(us >= 0 for _, us in durations)
    # Stopwatch durations are rounded down to microseconds. Anchor each
    # edge on the opposite wall timestamp to exclude instrumentation gaps.
    earliest = record["before_us"]
    latest = record["after_us"] - length
    assert latest >= earliest, "wall clock moved during checkout"
    offset = 0
    for stage, duration in durations:
        begin = latest + offset
        offset += duration
        end = earliest + offset
        if not stage.startswith("SQLite "):
            continue
        samples = []
        for row in snapshots:
            if row.get("partial") or not begin <= row["before_us"] <= row["after_us"] <= end:
                continue
            for thread in row["threads"]:
                if not thread or thread["tid"] != record["worker_tid"]:
                    continue
                samples.append((row, thread))
        if not samples:
            continue
        assert len({thread["birth"] for _, thread in samples}) == 1, "worker ID reused"
        states = Counter(thread["state"] for _, thread in samples)
        # Missing counter values are unknown. Ready at two endpoints
        # doesn't establish what happened between those observations.
        ready = sum(a["state"] == b["state"] == "Ready" and a["cycles"] is not None
                    and a["cycles"] == b["cycles"] for (_, a), (_, b) in zip(samples, samples[1:]))
        changes, pending = process_io(samples)
        yield dict(sample=record["sample"], deadline_s=record["deadline_s"], stage=stage,
                   duration_us=duration, observations=len(samples), states=states,
                   pending=sum(t["pending"] is True for _, t in samples),
                   unknown=sum(t["pending"] is None for _, t in samples),
                   ready_pairs=ready, process_io_delta=changes, pending_windows=pending)


def inspect(report):
    samples, trace = report["samples"], report["trace"]
    assert len(samples) == 41 and report["trace_interval_ms"] and trace
    end = 0
    for row in trace:
        assert end <= row["before_us"] <= row["after_us"], "overlapping or reversed snapshots"
        end = row["after_us"]
    measured, controls = [], []
    for i, record in enumerate(samples):
        assert record["pid"] == report["pid"] and record["peak"] == record["started"] == 1
        assert (record["sample"], record["deadline_s"]) == (i // 2, 3 if i % 2 == 0 else 15)
        assert record["exclusive_lock"] == (i == 40)
        target = controls if record["exclusive_lock"] else measured
        target.extend(stage_samples(record, trace))
    assert any(row["stage"] == "SQLite WAL setup" and row["observations"] >= 2
               for row in controls), "no worker trace during the deliberate lock"
    return dict(measured=measured, exclusive_lock=controls)


if __name__ == "__main__":
    path = Path(sys.argv[1])
    summary = inspect(json.loads(path.read_bytes()))
    output = path.with_suffix(".threads.json")
    output.write_text(json.dumps(summary, indent=2), encoding="utf8")
    print("SQLite worker observations:", output)
