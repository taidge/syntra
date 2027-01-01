"""Compare independent Calc runs without treating a successful retry as a fix."""
import argparse
from hashlib import sha256
import json
from pathlib import Path

MODES = ("named-series", "named-series-last", "named-series-edited")
PROBES = ("unshadowed", "baseline", "offset", "index", "union_labels", "union_values")


def observations(report):
    if report["result"] != "passed":
        raise ValueError("Incomplete Calc run")
    identities = {k:report[k] for k in ("version","os","script_sha256","reader_report_sha256","probe_sha256")}
    values = {}
    for mode in MODES:
        record, = [c for c in report["checks"] if c["mode"] == mode]
        if record["result"] != "passed" or record["fixture"] != mode + ".xlsx":
            raise ValueError(f"Incomplete observation for {mode}")
        identities[mode] = record["sha256"]
        values[mode] = [record["chart"], record["changed_chart"]]
    for key in PROBES:
        probe = report["name_probes"][key]
        if probe["cells"] != [37, -4.5, "Other"]:
            raise ValueError(f"Different source edits in {key}")
        identities[key] = [probe["workbook_sha256"], probe["chart_sha256"]]
        values[key] = {stage: probe[stage] for stage in ("opened", "before", "after")}
    return identities, values


def compare(files):
    inputs, runs, hashes = None, [], []
    for file in files:
        data = file.read_bytes()
        identity, run = observations(json.loads(data))
        if inputs is not None and inputs != identity:
            changed = [key for key in inputs if inputs[key] != identity[key]]
            raise ValueError(f"Different inputs in {file}: {changed}")
        inputs = identity
        runs.append(run)
        hashes.append(sha256(data).hexdigest())
    if len(set(hashes)) < 2:
        raise ValueError("Need at least two distinct Calc observations")
    differences = {k:[r[k] for r in runs] for k in runs[0] if any(r[k] != runs[0][k] for r in runs)}
    return dict(result="diverged" if differences else "stable", inputs=inputs,
                reports=hashes, differences=differences)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", type=Path, nargs="+")
    result = compare(parser.parse_args().reports)
    print(json.dumps(result, indent=2))
    raise SystemExit(int(bool(result["differences"])))
