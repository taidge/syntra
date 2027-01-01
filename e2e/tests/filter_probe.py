"""Capture Calc's imported criteria and visible rows before and after in-place refresh."""
import argparse
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import runpy
from zipfile import ZipFile, ZipInfo

RUNNER = Path(__file__).with_name("check-writer-revisions-lo.py")
FIXTURES = RUNNER.parents[2] / "crates/export/tests/fixtures"
SHEET = "xl/worksheets/sheet1.xml"
STYLES = "xl/styles.xml"


def cases():
    """Change one factor at a time and update any derived row visibility."""
    for family in ("ranked-low", "filtered", "grouped-1900", "grouped-1904", "colored", "rich-colors"):
        source = (FIXTURES / (family + ".xlsx")).read_bytes()
        yield family, "original", source
        with ZipFile(BytesIO(source)) as book:
            parts = {name:book.read(name) for name in book.namelist()}

        def change(label, old, new, part=SHEET, *, toggle=()):
            assert parts[part].count(old) == 1, (family, label)
            changed = parts[part].replace(old, new)
            for row in toggle:
                visible = f'<row r="{row}">'.encode()
                hidden = f'<row r="{row}" hidden="1">'.encode()
                assert changed.count(visible) + changed.count(hidden) == 1
                changed = changed.replace(visible, hidden) if visible in changed else changed.replace(hidden, visible)
            result = BytesIO()
            with ZipFile(result, "w") as package:
                for name, data in parts.items():
                    entry = ZipInfo(name)
                    entry.create_system = 0
                    package.writestr(entry, changed if name == part else data)
            return family, label, result.getvalue()

        if family == "ranked-low":
            yield change("no-cutoff", b' filterVal="10"', b'')
            for percent in (24, 37, 38):
                yield change(f"percent-{percent}", b'val="25" filterVal="10"', f'val="{percent}"'.encode(),
                             toggle=(9,10) if percent == 24 else ())
            yield change("two-items", b'percent="1" val="25"', b'percent="0" val="2"')
        elif family == "filtered":
            yield change("exclude-blanks", b' blank="1"', b'', toggle=(8,))
            yield change("only-scores", b'<filterColumn colId="0"><filters blank="1"><filter val="East"/></filters></filterColumn>', b'', toggle=(4,))
            yield change("no-manual", b'<row r="6" hidden="1">', b'<row r="6">')
        elif family.startswith("grouped-"):
            yield change("plain-text", b'<t>2024-02-01</t>', b'<t>not-a-date</t>')
            if family == "grouped-1904":
                # Same serial as 2024-02-01 in the other date system, four years later here.
                yield change("other-epoch", b'<v>43496.0</v>', b'<v>45323.0</v>')
        elif family == "colored":
            yield change("explicit-fill", b'<colorFilter dxfId="1"', b'<colorFilter cellColor="1" dxfId="1"')
            green = b'<bgColor rgb="FF22CC66"/>'
            yield change("foreground", green, b'<fgColor rgb="FF22CC66"/>' + green, STYLES)
            yield change("solid", b'<patternFill>' + green, b'<patternFill patternType="solid">' + green, STYLES)
            yield change("font-swatch", b'</font></dxf>',
                         b'</font><fill><patternFill patternType="solid"><fgColor rgb="FF3366FF"/></patternFill></fill></dxf>', STYLES)
        else:
            # B4 contains only explicitly coloured runs. Its inherited colour is never painted.
            yield change("blue-base", b'<c r="B4"', b'<c r="B4" s="1"')


def criteria(database):
    return [dict(column=f.Field, op=f.Operator, join=f.Connection.value,
                 values=[[v.FilterType, v.IsNumeric, v.NumericValue, v.StringValue, v.ColorValue] for v in f.Values])
            for f in database.getFilterDescriptor().getFilterFields3()]


def measure(doc, family, index):
    sheet = doc.Sheets.getByIndex(index)
    cell = sheet.getCellRangeByName
    database = doc.getPropertyValue("UnnamedDatabaseRanges").getByTable(index)
    address = database.getDataArea()
    start = address.StartRow + 2
    end = 11 if family == "filtered" else address.EndRow + 1

    def visible():
        return [i for i in range(start, end+1) if sheet.Rows.getByIndex(i-1).IsVisible]

    result = dict(sheet=sheet.Name, area=[address.StartColumn, address.StartRow, address.EndColumn, address.EndRow],
                  opened=visible(), imported=criteria(database))
    database.refresh()
    result.update(refreshed=visible(), reapplied=criteria(database))

    def edit(**changes):
        for ref, value in changes.items():
            cell(ref).Value = value
        doc.calculateAll()
        database.refresh()
        return dict(values={ref:cell(ref).Value for ref in changes}, visible=visible())

    if family == "ranked-low":
        result["edits"] = [edit(C3=0), edit(C9=17, C10=18), edit(C3=20)]
    elif family == "filtered":
        result["edits"] = [edit(C5=15)]
    elif family.startswith("grouped-"):
        result["inputs"] = [cell(ref).Value for ref in ("B3","B4","B6","B11")]
        result["edits"] = [edit(B3=cell("B3").Value-1)]
    else:
        target = cell("B4")
        result["base_font"] = target.CharColor
        target.CellBackColor, target.CharColor = 0xDD2233, 0
        database.refresh()
        assert (target.CellBackColor, target.CharColor) == (0xDD2233, 0)
        result["edits"] = [dict(values=dict(fill=target.CellBackColor, font=target.CharColor), visible=visible())]
    area = sheet.getCellRangeByPosition(*result["area"])
    area.filter(area.createFilterDescriptor(True))
    result["cleared"] = visible()
    return result


def identity():
    return {p.name:sha256(p.read_bytes()).hexdigest() for p in (Path(__file__), RUNNER)}


def capture(soffice, folder):
    folder.mkdir()
    trace = folder / "uno-filters.jsonl"
    os.environ["SYNTRA_UNO_LIFECYCLE"] = str(trace)
    verify = runpy.run_path(str(RUNNER))["verify"]
    with (folder / "filters.jsonl").open("x", encoding="utf8") as stream:
        def write(**row):
            print(json.dumps(row, allow_nan=False), file=stream, flush=True)

        def observe(load, option, toolkit, version):
            write(version=version, scripts=identity())
            for family, label, raw in cases():
                file = folder / f"{family}-{label}.xlsx"
                file.write_bytes(raw)
                # Calc can silently ignore colour assignments on a read-only document.
                doc = load(file)
                try:
                    sheets = [measure(doc, family, i) for i in range(doc.Sheets.Count)]
                finally:
                    doc.close(True)
                    toolkit.processEventsToIdle()
                assert file.read_bytes() == raw
                write(file=file.name, sha256=sha256(raw).hexdigest(), sheets=sheets)

        verify(soffice, folder, "filters", True, observe=observe)
        write(result="complete", lifecycle_sha256=sha256(trace.read_bytes()).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("folder", type=Path)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    capture(args.soffice, args.folder.resolve())
