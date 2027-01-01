"""Measure which sheet Calc uses to resolve a workbook-scoped XLSX chart name."""
from collections import Counter
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import re
from zipfile import ZipFile, ZipInfo

import series_probe

BOOK = "xl/workbook.xml"
CHART = "xl/charts/chart1.xml"
DATA = "'Q1''s Data'."
STAGES = ("opened", "before", "after")


def cases(source):
    # ScopeProbe points to the same B column in every scope. Its UNO name
    # identifies the lookup context independently of both measured series.
    for key, parts in series_probe.variants(source,scope=True):
        if key == "union_labels":
            continue
        chart = parts[CHART]
        first, second = re.findall(rb"<c:ser>.*?</c:ser>", chart, re.S)
        probe = first.replace(b"[0]!Amounts", b"[0]!ScopeProbe")
        probe = probe.replace(b'<c:idx val="0"', b'<c:idx val="2"').replace(
            b'<c:order val="0"', b'<c:order val="2"')
        assert probe.count(b"[0]!ScopeProbe") == 1
        chart = chart.replace(second, second + probe)
        workbook = parts[BOOK]
        report, data, places = re.findall(rb"<sheet [^>]+/>", workbook)
        assert b'name="Report"' in report and b'name="Places"' in places
        orders = {"middle": (report, data, places), "last": (report, places, data)}
        if key == "baseline":
            orders["chart-second"] = (places, report, data)
        for order, sheets in orders.items():
            # Preserve all part names, relationship IDs, caches and worksheet bytes.
            book = workbook.replace(report + data + places, b"".join(sheets))
            book = book.replace(b'localSheetId="1"', b'localSheetId="%d"' % sheets.index(data))
            book = book.replace(b'localSheetId="0"', b'localSheetId="%d"' % sheets.index(report))
            names = b"".join(
                b'<definedName name="ScopeProbe"' + attr + b">'Q1''s Data'!$B$2:$B$4</definedName>"
                for attr in (b"", b' localSheetId="%d"' % sheets.index(data),
                             b' localSheetId="%d"' % sheets.index(places)))
            book = book.replace(b"</definedNames>", names + b"</definedNames>")
            assert book.count(b'name="ScopeProbe"') == 3
            stream = BytesIO()
            with ZipFile(stream, "w") as package:
                for name, payload in {**parts, BOOK: book, CHART: chart}.items():
                    entry = ZipInfo(name)
                    entry.create_system = 0
                    package.writestr(entry, payload)
            yield key + "/" + order, stream.getvalue()


def identity(source):
    runner = Path(__file__).with_name("check-writer-revisions-lo.py")
    return {p.name: sha256(p.read_bytes()).hexdigest() for p in
            (source, Path(series_probe.__file__), runner, Path(__file__))}


def observe(source, directory, load, toolkit, version, output, rounds):
    inputs = {}
    for key, payload in cases(source):
        file = directory / (key.replace("/", "-") + ".xlsx")
        file.write_bytes(payload)
        inputs[key] = file
    with output.open("x", encoding="utf8") as stream:
        def write(**fields):
            print(json.dumps(fields, separators=(",", ":")), file=stream, flush=True)

        write(version=version, concurrency=os.environ.get("MAX_CONCURRENCY", "default"),
              rounds=rounds, inputs=identity(source))
        for i in range(rounds):
            for key, file in inputs.items():
                digest = sha256(file.read_bytes()).hexdigest()
                record = series_probe.inspect_series(file, load, toolkit, bindings=True)
                write(iteration=i, case=key, sha256=digest, **record)
        # Run the unmarked controls last. The probe itself adds a data
        # series and could hide an internal provider or a missing series.
        write(result="complete", name_probes=series_probe.observe(source, directory, load, toolkit))


def classify(record, single):
    """Check a specific loader hypothesis without accepting it as fidelity."""
    key, order = record["case"].split("/")
    marker, = record["opened"]["ranges"][-1]
    scope = {"ScopeProbe": "global", "Places.ScopeProbe": "places",
             DATA + "ScopeProbe": "data"}.get(marker)
    assert scope is not None, ("missing scope marker", record["case"], marker)
    if single and scope != "global":
        assert scope == {"middle": "places", "last": "data", "chart-second": "global"}[order]
    if order == "chart-second":
        assert scope == "global"

    local = DATA + ("LocalAmounts" if key in ("unshadowed", "union_distinct") else "Amounts")
    # Model only the observed Calc behavior. The correct result for every
    # workbook is always one global series, one local series and the probe.
    # A conforming reader resolves [0]! globally even in a single-threaded run.
    expected = "matched", ["Amounts", local, marker], [0, 1, 0]
    if scope != "global":
        if key in ("union_values", "union_distinct"):
            if scope == "data" and key == "union_values":
                expected = "missing_both", [marker], [0]
            else:
                expected = "missing_local", ["Amounts", marker], [0, 0]
        elif scope == "data" and key != "unshadowed":
            expected = "local_twice", [local, local, marker], [1, 1, 0]
        elif key in ("offset", "index"):
            expected = "missing_global", [local, marker], [1, 0]
    outcome, bindings, columns = expected
    assert record["cells"] == [37, -4.5, "Other"]
    for stage in STAGES:
        changed = stage == "after"
        rows = [[10, 1], [37, -4.5] if changed else [20, 2], [5, 3]]
        target = dict(values=[[row[col] for col in columns] for row in rows],
                      labels=["East", "Other" if changed else "West", "South"],
                      ranges=[[name] for name in bindings], internal=False)
        assert record[stage] == target, (record["case"], record["iteration"], stage, record[stage], target)
    return scope + "/" + outcome


def check(source, path):
    digests = {k: sha256(data).hexdigest() for k, data in cases(source)}
    seen = {k: Counter() for k in digests}
    with path.open(encoding="utf8") as stream:
        header = json.loads(next(stream))
        assert header["inputs"] == identity(source)
        assert re.fullmatch(r"\d+(?:\.\d+)+", header["version"])
        assert type(header["rounds"]) is int and header["rounds"] > 0
        assert header["concurrency"] == "default" or re.fullmatch(r"[1-9]\d*", header["concurrency"])
        for i in range(header["rounds"]):
            for key, digest in digests.items():
                record = json.loads(next(stream))
                assert record["iteration"] == i and record["case"] == key
                assert record["sha256"] == digest
                result = classify(record, header["concurrency"] == "1")
                seen[key][result] += 1
        footer = json.loads(next(stream))
        assert footer["result"] == "complete" and not stream.read()
    refresh = series_probe.verify(source.parent, dict(name_probes=footer["name_probes"],
                                                      probe_sha256=header["inputs"]["series_probe.py"]))
    counts = sum(seen.values(), Counter())
    return dict(header, observations=seen, varying=[k for k,v in seen.items() if len(v) > 1],
                differences=sum(n for k,n in counts.items() if not k.endswith("/matched")),
                non_global=sum(n for k,n in counts.items() if not k.startswith("global/")),
                refresh=refresh)


def check_runs(reports, matrix):
    versions = {r["version"] for r in reports}
    if not matrix:
        assert len(versions) == 1, "Use --matrix for cross-version runs"
    else:
        assert len(versions) >= 2 and len({r["rounds"] for r in reports}) == 1, "Expected equal rounds on multiple versions"
        for v in versions:
            modes = sorted(r["concurrency"] for r in reports if r["version"] == v)
            assert modes == ["1", "2", "default"], (v, "missing or repeated runs", modes)
    # A local ScopeProbe binding can return the right cells by accident.
    return any(r["differences"] or r["non_global"] or
               any(value != "matched" for value in r["refresh"].values()) for r in reports)


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("reports", type=Path, nargs="+")
    parser.add_argument("--matrix", action="store_true", help="Require default, one and two threads on each Calc version")
    parser.add_argument("--strict", action="store_true", help="Fail on any observed fidelity difference")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    reports = [check(args.source, path) for path in args.reports]
    differences = check_runs(reports, args.matrix)
    print(json.dumps(reports, indent=2))
    if args.strict and differences:
        raise SystemExit(1)
