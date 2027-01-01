"""Independent expectations for the normal, blank, error and boundary columns."""
from datetime import datetime, timezone
import json
from pathlib import Path

catalog = Path(__file__).resolve().parents[3] / "tests/office/formulas.json"
functions = json.loads(catalog.read_text(encoding="utf-8"))


def examples(edited):
    yield "C3", "$A$2*10", 120 if edited else 40
    for row, entry in enumerate(functions, 2):
        assert len(entry["cases"]) == 4
        for col, case in zip("DEFG", entry["cases"]):
            assert entry["name"] + "(" in case[0]
            yield col + str(row), case[0], case[-1] if edited else case[1]


def serial(instant, epoch):
    base = datetime(1904, 1, 1) if epoch else datetime(1899, 12, 30)
    return (instant - base).total_seconds() / 86400


def check_package(parts, case, folder, reader):
    edited = "-edited" in case["fixture"]
    epoch = "1904" in case["fixture"]
    book = reader(parts)
    assert book.sheetnames == ["Tests"] and book.epoch.year == (1904 if epoch else 1899)
    sheet = book.active
    cached = reader(parts, data_only=True).active
    assert [sheet[f"A{i}"].value for i in range(2,9)] == [12 if edited else 4,8,"90",True,None,"#N/A",-2.5]
    assert sheet["A5"].data_type == "b" and sheet["A7"].data_type == "e"
    assert [sheet[f"H{i}"].value for i in range(2,len(functions)+2)] == [e["name"] for e in functions]
    assert sum(c.data_type == "f" for row in sheet for c in row) == 4 * len(functions) + 1
    stamp = (folder / case["fixture"]).stat().st_mtime
    now = serial(datetime.fromtimestamp(stamp, timezone.utc).replace(tzinfo=None), epoch)
    for address, expression, expected in examples(edited):
        cell = cached[address]
        assert sheet[address].value == "=" + expression, (address, sheet[address].value)
        if expected == "@now":
            assert cell.data_type == "n" and abs(cell.value - now) < 60/86400, (address, cell.value, now)
            continue
        if expected == "@today":
            expected = int(cached["D20"].value)
        kind = ("e" if expected.startswith("#") else "s") if isinstance(expected, str) else (
            "b" if isinstance(expected, bool) else "n")
        assert (cell.data_type, cell.value) == (kind, expected), (address, expression, cell.value, expected)


def array_values(edited, div_error):
    return [[10, 16, 40, 106, 8, 4] if edited else [4, 16, 16, 82, 0, -8],
            [6, 12, 18, 182 if edited else 152, 6, div_error],
            [8, 24, 48, 64 if edited else 40, 12, 12]]


def check_arrays(parts, case, reader):
    edited = case["fixture"] == "arrays-edited.xlsx"
    sheet = reader(parts).active
    assert sheet.title == "Arrays" and sheet["A2"].value == (5 if edited else 2)
    assert sheet.array_formulae == {"C2":"C2:D4", "E2":"E2:E4", "F2":"F2", "G2":"G2:G4", "H2":"H2:H4"}
    assert [sheet[k].value.text for k in ("C2", "E2", "F2", "G2", "H2")] == [
        "=A2:B4*2", "=A2:A4*B2:B4", "=SUM(A2:A4*B2:B4)", "=IF(A2:A4>2,B2:B4,0)", "=B2:B4/(A2:A4-3)"]
    assert sheet["F3"].value == "=SUM(C2:E4)" and sheet["F4"].value == "=D4+E2"
    assert sum(c.data_type == "f" for row in sheet for c in row) == 7
    rows = reader(parts, data_only=True).active["C2:H4"]
    for row, values in zip(rows, array_values(edited, "#DIV/0!"), strict=True):
        for cell, expected in zip(row, values, strict=True):
            assert (cell.data_type, cell.value) == ("e" if isinstance(expected, str) else "n", expected), cell.coordinate


def check_errors(parts, reader):
    book = reader(parts)
    cached = reader(parts, data_only=True)
    assert book.sheetnames == ["Tests", "Other"]
    for sheet, address, expression, expected in [
        ("Tests", "A1", "=Other!A1+1", "#VALUE!"),
        ("Other", "A1", "=Tests!A1+1", "#VALUE!"),
        ("Tests", "B1", "=MISSINGFUNC(D1)", "#NAME?"),
        ("Tests", "C1", "=IFERROR(B1,17)", 17),
        ("Tests", "E1", "=A1*2", "#VALUE!"),
        ("Tests", "F1", "=D1+2", 6),
    ]:
        cell = cached[sheet][address]
        assert book[sheet][address].value == expression, (sheet, address)
        assert cell.data_type == ("e" if isinstance(expected, str) else "n")
        assert cell.value == expected, (sheet, address, cell.value)


def check_calc(item):
    """Only accept an exact match or the measured deviations, all visible in strict results."""
    mode = item["mode"]
    epoch = "1904" in mode
    changes = {}
    for phase in ("recalculated", "changed"):
        edited = mode.endswith("-edited") != (phase == "changed")
        value = 12 if edited else 4
        # Calc evaluates a boolean reference as 1 here. It also reports an
        # illegal argument (502) instead of #VALUE! (519) for bad text offsets.
        observed = {
            "D2": value+9, "G2": (519,), "D3": (value+9)/3, "G3": (value+1)/3,
            "D4": 3, "F4": 3, "G4": 3, "D6": 1, "G6": 1, "G7": 1,
            "G14": (502,), "G15": (502,), "G16": (502,),
        }
        step = item[phase]
        start, end = (serial(datetime.fromisoformat(step[key]), epoch) for key in ("start", "end"))
        assert 0 <= end-start < 1/1440, (mode, start, end)
        cells = step["cells"]
        differences = {}
        assert set(cells) == {address for address, _, _ in examples(edited)}
        for address, formula, expected in examples(edited):
            kind, error, number, text = cells[address]
            assert (kind == 4) == bool(error) and kind in (1,2,4), (mode,address,cells[address])
            actual = (error,) if error else text if kind == 2 else number
            if expected in ("@now", "@today"):
                low, high = start - 1/86400, end + 1/86400
                if expected == "@today":
                    low, high = int(low), int(high)
                assert kind == 1 and low <= actual <= high, (mode,address,actual,low,high)
                continue
            code = {"#N/A":32767, "#VALUE!":519, "#DIV/0!":532}.get(expected)
            target = (code,) if code else expected
            def matches(wanted):
                if isinstance(wanted, (int,float)) and kind == 1:
                    # Calc samples NOW twice. Bound elapsed milliseconds separately from arithmetic.
                    return abs(actual-wanted) <= (1/86400 if address == "E20" else 1e-9)
                return actual == wanted
            if not matches(target):
                assert address in observed and matches(observed[address]), (mode,phase,address,actual,target)
                differences[address] = {"formula":formula, "expected":expected, "actual":actual}
        changes[phase] = differences
    return changes
