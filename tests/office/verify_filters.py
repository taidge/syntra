"""Replay imported Calc filter descriptors, edits and row visibility against independent rules."""
import argparse
from hashlib import sha256
from io import BytesIO
import json
from math import isfinite
from xml.etree import ElementTree as ET
from zipfile import ZipFile
from pathlib import Path
import re
from shutil import copyfile, copytree
import sys
from tempfile import TemporaryDirectory

from run_checks import verify_lifecycle

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "e2e/tests"))
import filter_probe


def bottom(label):
    if label == "two-items":
        return 10, 2
    return 11, int(label.split("-")[1]) if label.startswith("percent-") else 25


def expected_rows(family, label, sheet):
    """Independent row oracle shared by the external and native readers."""
    if family == "ranked-low":
        op, amount = bottom(label)
        scores = [40,70,90,70,25,5,10,10]
        edits = [{"C3":0}, {"C9":17, "C10":18}, {"C3":20}]
        n = amount if op == 10 else max(1, len(scores)*amount//100)
        rows = []
        for change in [{}, *edits]:
            for address, value in change.items():
                scores[int(address[1:])-3] = value
            cutoff = sorted(scores)[n-1]
            rows.append([i for i,v in enumerate(scores,3) if v <= cutoff])
        return [1,1,2,9], edits, rows, list(range(3,11))

    if family == "filtered":
        manual = label != "no-manual"
        cleared = [i for i in range(3,11) if i != 6 or not manual]
        def visible(score):
            values = [12,15,score,20,22,19,40]
            return [r for r,value in enumerate(values,3)
                    if 10 <= value < 30 and r in cleared
                    and not (r == 4 and label != "only-scores")
                    and not (r == 8 and label == "exclude-blanks")] + [10]
        return [1,1,3,8], [{"C5":15}], [visible(5), visible(15)], cleared

    if family.startswith("grouped-"):
        value = 43860 if family == "grouped-1904" else 45322
        return [0,0,1,10], [{"B3":value}], [[3,4,6,8,9],[4,6,8,9]], list(range(2,12))

    initial = {"Fill":[2,4,5], "Font":[3,4,7], "Runs":[2,4,7]}[sheet]
    edits = [dict(fill=0xDD2233, font=0)]
    return [0,0,1,7], edits, [initial, [r for r in initial if r != 4]], list(range(2,9))


def check_import(family, label, row):
    fields = row["imported"]
    assert fields == row["reapplied"] and fields
    for stage in ("imported", "reapplied"):
        for field in row[stage]:
            assert type(field["column"]) is int and type(field["op"]) is int
            assert field["join"] in ("AND", "OR") and field["values"]
            for kind, numeric, value, text, color in field["values"]:
                assert type(kind) is int and type(numeric) is bool and type(color) is int
                assert type(value) in (int, float) and isfinite(value) and isinstance(text, str)
    if family == "ranked-low":
        op, amount = bottom(label)
        assert fields == [dict(column=1, op=op, join="AND", values=[[0, True, amount, str(amount), 0]])]
    elif family == "filtered":
        def term(column, op, text, join="AND"):
            return dict(column=column, op=op, join=join, values=[[0,False,0,text,0]])
        groups = [] if label == "only-scores" else [term(0,2,"East")]
        if groups and label != "exclude-blanks":
            groups.append(term(0,0,"East","OR"))
        if len(groups) == 2 and fields == groups:
            return "missing score bounds"
        assert fields == groups + [term(1,5,"10"), term(1,6,"30")], fields
    elif family.startswith("grouped-"):
        offset = 1462 if family == "grouped-1904" else 0
        serials = [45323-offset, 45352-1/1440-offset, 45658+34220/86400-offset,
                   45323 if label == "other-epoch" else 44958-offset]
        assert all(abs(a-b) < 1e-8 for a,b in zip(row["inputs"], serials, strict=True))
        assert [(f["column"], f["op"], f["join"]) for f in fields] == [(1,2,"AND"),(1,0,"OR")]
        later = [0,False,0,"Later",0]
        first, *dates = fields[0]["values"]
        assert first == later and fields[1]["values"] == [later]
        # The epoch changes serials, never the calendar dates selected by
        # the month and minute groups. Date-like text is not a date.
        wanted = ["2024-02-01 00:00:00", "2024-02-29 23:59:00", "2025-01-01 09:30:20"]
        assert all(v == [0,True,0,v[3],0] for v in dates)
        actual = sorted(v[3] for v in dates)
        if actual != wanted:
            return dict(expected=wanted, imported=actual)
    else:
        assert len(fields) == 1 and fields[0]["column"] == 1 and fields[0]["op"] == 2
        assert row["base_font"] == (-1 if row["sheet"] == "Runs" and label == "original" else 0x3366FF)


def check_sheet(family, label, row):
    return check_visibility(family, label, row, check_import(family, label, row))


def check_visibility(family, label, row, imported=None):
    area, edits, expected, cleared = expected_rows(family, label, row["sheet"])
    assert row["area"] == area and all(type(i) is int for i in row["area"])
    assert row["opened"] == expected[0] and all(type(i) is int for i in row["opened"])
    assert all(type(value) in (int, float) for edit in row["edits"] for value in edit["values"].values())
    assert [edit["values"] for edit in row["edits"]] == edits
    actual = [row["refreshed"], *(e["visible"] for e in row["edits"]), row["cleared"]]
    phases = ["refresh", *(f"edit{i+1}" for i in range(len(edits))), "clear"]
    differences = {"import":imported} if imported else {}
    for phase, visible, target in zip(phases, actual, [*expected, cleared], strict=True):
        assert visible == sorted(set(visible))
        assert all(type(i) is int and area[1]+2 <= i <= (11 if family == "filtered" else area[3]+1)
                   for i in visible)
        if visible != target:
            differences[phase] = dict(expected=target, visible=visible)
    return differences


def sheets(family):
    return {"colored":["Fill","Font"], "rich-colors":["Runs"]}.get(family, ["Data"])


def check_saved_rows(raw, family, label):
    # A stale hidden flag on a now-matching row looks like a manual hide.
    with ZipFile(BytesIO(raw)) as package:
        for index, name in enumerate(sheets(family), 1):
            area, _, rows, _ = expected_rows(family, label, name)
            root = ET.fromstring(package.read(f"xl/worksheets/sheet{index}.xml"))
            hidden = {}
            for row in root.findall("{*}sheetData/{*}row"):
                number = int(row.attrib["r"])
                value = row.get("hidden", "0")
                assert number not in hidden and value in ("0", "1", "true", "false"), (name, number, value)
                hidden[number] = value in ("1", "true")
            end = 11 if family == "filtered" else area[3]+1
            assert [i for i in range(area[1]+2, end+1) if not hidden.get(i)] == rows[0], (family, label, name)


def fixture_data():
    cases = []
    for family, label, raw in filter_probe.cases():
        check_saved_rows(raw, family, label)
        name = f"{family}-{label}.xlsx"
        yield name, raw
        for sheet in sheets(family):
            area, edits, rows, cleared = expected_rows(family, label, sheet)
            cases.append(dict(file=name, sheet=sheet, start=area[1]+2,
                              end=11 if family == "filtered" else area[3]+1,
                              edits=edits, rows=rows, cleared=cleared))
    yield "rows.json", json.dumps(cases, indent=2).encode()


def fixtures(root):
    folder = root/"filter-fixtures"
    folder.mkdir(exist_ok=True)
    for name, data in fixture_data():
        (folder/name).write_bytes(data)


def comparison(root, capture):
    """Require the same inputs for the Rust test and the external reader."""
    if not re.fullmatch(r"filter-reader-[0-9a-f]{32}", capture):
        raise ValueError("Unexpected filter evidence directory")
    for name, data in fixture_data():
        assert (root/"filter-fixtures"/name).read_bytes() == data, name
    result = verify(root/capture)
    assert result["version"] == json.loads((root/"calc-evidence.json").read_bytes())["version"], (
        "Different LibreOffice versions in the Calc phase")
    return dict(directory=capture, **result)


def replay(root):
    report = json.loads((root/"checks-calc.json").read_bytes())
    assert report["result"] == "passed"
    saved = report["filters"]
    actual = comparison(root, saved["directory"])
    assert saved == actual, "Changed filter evidence"
    return actual


def verify_archive(root):
    """Exercise the same replay path on damaged copies, never the source archive."""
    actual = replay(root)
    rejected = []
    with TemporaryDirectory() as temporary:
        dest = Path(temporary)
        for name in ("filter-fixtures", actual["directory"]):
            copytree(root/name, dest/name)
        for name in ("checks-calc.json", "calc-evidence.json"):
            copyfile(root/name, dest/name)
        assert replay(dest) == actual
        capture = dest/actual["directory"]
        inputs = dest/"filter-fixtures"
        for label, path, damage in (
            ("workbook", inputs/"filtered-original.xlsx", lambda _: (inputs/"filtered-no-manual.xlsx").read_bytes()),
            ("rows", inputs/"rows.json", lambda _: b"[]"),
            ("reader", dest/"calc-evidence.json", lambda _: b'{"version":"0.0"}'),
            ("shutdown", capture/"uno-filters.jsonl", lambda raw: raw.splitlines()[0]),
            ("interrupted", capture/"filters.jsonl", lambda raw: b"\n".join(raw.splitlines()[:-1])),
            ("summary", dest/"checks-calc.json", lambda raw: raw.replace(actual["report_sha256"].encode(), b"stale")),
        ):
            original = path.read_bytes()
            path.write_bytes(damage(original))
            try:
                replay(dest)
            except (AssertionError, ValueError):
                rejected.append("filter-" + label)
            else:
                raise AssertionError("Undetected filter evidence change: " + label)
            path.write_bytes(original)
    return actual, rejected


def verify_excel(path, *, simulated=False):
    records = [json.loads(line) for line in path.read_text(encoding="utf-8-sig").splitlines()]
    differences = {}
    total = 0
    for record, (family, label, raw) in zip(records, filter_probe.cases(), strict=True):
        name = f"{family}-{label}.xlsx"
        assert record.get("simulated", False) is simulated, "Unexpected Excel evidence source"
        assert record["application"] == "Excel" and record["provider"] == "Microsoft Office"
        assert record["server"]["provider"] == "Microsoft Office" and record["server"]["executable"].lower() == "excel.exe"
        assert re.fullmatch(r"[0-9]+[.][0-9]+", record["version"]) and record["version"] == records[0]["version"]
        assert record["server"] == records[0]["server"]
        assert record["result"] == "passed" and record["stage"] == "complete"
        assert record["file"] == name and record["source_sha256"] == record["input_sha256"] == sha256(raw).hexdigest()
        assert [s["sheet"] for s in record["sheets"]] == sheets(family)
        for sheet in record["sheets"]:
            total += 1
            diff = check_visibility(family, label, sheet)
            if diff:
                differences[name+"/"+sheet["sheet"]] = diff
    return dict(version=records[0]["version"], files=len(records), sheets=total, differences=differences)


def verify(folder):
    trace = (folder/"uno-filters.jsonl").read_bytes()
    verify_lifecycle("filters", [json.loads(line) for line in trace.splitlines()])
    data = (folder/"filters.jsonl").read_bytes()
    header, *rows, end = map(json.loads, data.splitlines())
    assert header["version"] and header["scripts"] == filter_probe.identity()
    assert end == dict(result="complete", lifecycle_sha256=sha256(trace).hexdigest())
    differences = {}
    total = 0
    for row, (family, label, raw) in zip(rows, filter_probe.cases(), strict=True):
        check_saved_rows(raw, family, label)
        name = f"{family}-{label}.xlsx"
        assert row["file"] == name and row["sha256"] == sha256(raw).hexdigest()
        assert (folder/name).read_bytes() == raw
        names = sheets(family)
        assert [s["sheet"] for s in row["sheets"]] == names
        for sheet in row["sheets"]:
            total += 1
            diff = check_sheet(family, label, sheet)
            if diff:
                differences[name+"/"+sheet["sheet"]] = diff
    return dict(version=header["version"], report_sha256=sha256(data).hexdigest(),
                lifecycle_sha256=end["lifecycle_sha256"], files=len(rows), sheets=total,
                differences=differences, result="differences" if differences else "passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folders", type=Path, nargs="+")
    parser.add_argument("--strict", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--fixtures", action="store_true", help="Generate filter workbooks and edit scenarios")
    mode.add_argument("--excel", action="store_true", help="Check an Excel native JSONL capture")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    if args.fixtures:
        if len(args.folders) != 1 or args.strict:
            parser.error("Expected one fixture output folder")
        fixtures(args.folders[0])
        sys.exit(0)
    if args.excel:
        if len(args.folders) != 1:
            parser.error("Expected one Excel report")
        result = verify_excel(args.folders[0])
        print(json.dumps(result, indent=2))
        sys.exit(int(bool(result["differences"])))
    results = [verify(d) for d in args.folders]
    assert len({r["report_sha256"] for r in results}) == len(results), "Repeated filter evidence"
    print(json.dumps(results, indent=2))
    if args.strict and any(r["differences"] for r in results):
        sys.exit(1)
