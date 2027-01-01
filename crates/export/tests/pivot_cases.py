"""Independent cache, filter, output and live refresh checks for the three reports."""
import openpyxl


def expected(edited, changed=False):
    result = {"East": (72, 3, 24) if changed else (44, 3, 22) if edited else (24, 3, 12),
              "West": (420, 2, 210) if changed else (20, 1, 20)}
    if edited:
        result["North"] = (9, 1, 9)
    if changed:
        result["Other"] = (800, 1, 800)
    return {name: {label: values[i] for label, values in sorted(result.items())}
            for i, name in enumerate(("Sum", "Count", "Average"))}


def check_calc(item):
    edited = item["mode"].endswith("-edited")
    assert item["execution"] == "DataPilotTable.refresh"
    for phase in ("opened", "changed"):
        reports = expected(edited, phase == "changed")
        observed = item[phase]
        assert set(observed) == set(reports)
        for name, result in reports.items():
            data = observed[name]
            assert data["range"] == [0, 0, 0, 3, 9 if edited else 8]
            assert data["channel"] == "Web"
            assert len(data["rows"]) == len(result)
            assert dict(data["rows"]) == result, (name, phase, data)


def check(package, fixture):
    browser = fixture.endswith("-browser.xlsx")
    edited = browser or fixture.endswith("-edited.xlsx")
    reports = expected(edited)
    book = openpyxl.load_workbook(package)
    assert book.sheetnames == ["Data", *reports]
    headers, *rows = book["Data"].values
    assert headers == ("Region", "Amount", "Channel", "State")
    original = [("West", 20, "Web", "Open"), ("East", 30 if edited else 10, "Web", "Open"),
                ("East", 14, "Web", "Paid"), ("East", 200, "Shop", "Open"),
                ("West", 400, "Web", "Void"), ("Other", 800, "Shop", "Paid"),
                ("East", "note", "Web", "Open"), ("West", None, "Web", "Paid")]
    if edited:
        original.append(("North", 9, "Web", "Paid"))
        if not browser:
            original[0], original[3] = original[3], original[0]
    assert rows == original
    for name, result in reports.items():
        sheet = book[name]
        assert len(sheet._pivots) == 1
        table, = sheet._pivots
        assert not table.gridDropZones, "Classic drop zones add another heading row in WPS"
        assert table.location.ref == f"A4:B{4+len(result)}"
        assert (table.location.rowPageCount, table.location.colPageCount) == (2, 1)
        assert [f.x for f in table.rowFields] == [0]
        assert [(d.fld, d.subtotal) for d in table.dataFields] == [(1, name.lower())]
        cache = table.cache
        source = cache.cacheSource.worksheetSource
        assert source.sheet == "Data" and source.ref == f"A1:D{1+len(rows)}"
        assert tuple(f.name for f in cache.cacheFields) == headers
        assert cache.recordCount == len(cache.records.r) == len(rows)
        shared = [[getattr(v, "v", None) for v in field.sharedItems._fields] for field in cache.cacheFields]
        for record, actual in zip(cache.records.r, rows):
            assert len(record._fields) == 4
            assert tuple(column[item.v] for column, item in zip(shared, record._fields)) == actual
        single, multi = table.pageFields
        assert (single.fld, multi.fld, multi.item) == (2, 3, None)
        region, _, channel, state = table.pivotFields
        assert channel.axis == state.axis == "axisPage"
        assert not channel.multipleItemSelectionAllowed and state.multipleItemSelectionAllowed
        assert single.item is not None and shared[2][channel.items[single.item].x] == "Web"
        assert [shared[3][item.x] for item in state.items if item.h] == ["Void"]
        assert [shared[0][region.items[item.x[0].v].x] for item in table.rowItems] == list(result)
        assert list(sheet.values)[4:] == list(result.items()), name
    return reports
