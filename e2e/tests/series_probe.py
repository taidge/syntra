"""Isolate formula shape and local name shadowing without changing source cells or caches."""
import hashlib
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED


def variants(source, *, scope=False):
    owner = "'Q1''s Data'!"
    a, b, c = "'Places'!$A$2:$A$4", owner+"$B$2:$B$4", owner+"$C$2:$C$4"
    with ZipFile(source) as package:
        parts = {n:package.read(n) for n in package.namelist()}
    # Rename only the local definition and its qualified series reference.
    # The global values, local values and all three sheets are identical.
    renamed = parts.copy()
    for name, old, new in [
        ("xl/workbook.xml", b'name="Amounts" localSheetId="1"', b'name="LocalAmounts" localSheetId="1"'),
        ("xl/charts/chart1.xml", b"'Q1''s Data'!Amounts", b"'Q1''s Data'!LocalAmounts"),
    ]:
        assert renamed[name].count(old) == 1
        renamed[name] = renamed[name].replace(old, new)
    yield "unshadowed", renamed
    for key, old, new in [
        ("baseline",b,b),
        ("offset",b,f"OFFSET({owner}$B$2,0,0,COUNT({owner}$B$2:$B$8),1)"),
        ("index",b,f"{owner}$B$2:INDEX({owner}$B$2:$B$8,COUNT({owner}$B$2:$B$8))"),
        ("union_labels",a,"'Places'!$A$2:$A$3,'Places'!$A$4"),
        ("union_values",c,f"{owner}$C$2:$C$3,{owner}$C$4"),
    ]:
        # Hold name resolution fixed when varying the range expression.
        # The marked scope experiment separately crosses the two factors.
        def with_range(base):
            book = base["xl/workbook.xml"]
            assert book.count(old.encode()) == 1
            return {**base, "xl/workbook.xml": book.replace(old.encode(), new.encode())}
        yield key, with_range(parts if scope or key == "baseline" else renamed)
        if scope and key == "union_values":
            yield "union_distinct", with_range(renamed)


def inspect_series(file, load, toolkit, bindings):
    doc = load(file)
    try:
        objects = doc.Sheets.getByName("Report").Charts
        chart = objects.getByName(objects.ElementNames[0]).EmbeddedObject
        def snapshot(recalculate=True):
            if recalculate:
                doc.calculateAll()
                toolkit.processEventsToIdle()
            data = chart.Data
            result = dict(labels=data.getRowDescriptions(), values=data.getData(),
                          internal=chart.hasInternalDataProvider())
            if bindings:
                diagram = chart.getFirstDiagram()
                kind = diagram.getCoordinateSystems()[0].getChartTypes()[0]
                result["ranges"] = [
                    [seq.getValues().getSourceRangeRepresentation() for seq in series.getDataSequences()]
                    for series in kind.getDataSeries()
                ]
            return result

        opened = snapshot(False) if bindings else None
        before = snapshot()
        data, places = doc.Sheets.getByName("Q1's Data"), doc.Sheets.getByName("Places")
        cells = [data.getCellRangeByName(n) for n in ("B3","C3")]
        category = places.getCellRangeByName("A3")
        cells[0].Value, cells[1].Value, category.String = 37, -4.5, "Other"
        return dict(opened=opened, before=before, after=snapshot(),
                    cells=[cells[0].Value, cells[1].Value, category.String])
    finally:
        doc.close(True)
        toolkit.processEventsToIdle()


def observe(source, directory, load, toolkit):
    records = {}
    for key, parts in variants(source):
        file = directory / ("probe-" + key + ".xlsx")
        with ZipFile(file, "w", ZIP_DEFLATED) as output:
            for name, payload in parts.items():
                output.writestr(name, payload)
        records[key] = dict(
            workbook_sha256=hashlib.sha256(parts["xl/workbook.xml"]).hexdigest(),
            chart_sha256=hashlib.sha256(parts["xl/charts/chart1.xml"]).hexdigest(),
            **inspect_series(file, load, toolkit, key in ("baseline", "unshadowed")))
    return records


def verify(folder, evidence):
    """Record the exact Calc 26.8 differences, rejecting any other loss."""
    def snapshot(changed, cols=(0,1), internal=False):
        rows = [[10,1],[37,-4.5] if changed else [20,2],[5,3]]
        return dict(labels=["East","Other" if changed else "West","South"],
                    values=[[r[i] for i in cols] for r in rows], internal=internal)

    expected = dict(before=snapshot(False),after=snapshot(True))
    source = folder/"named-series.xlsx"
    probes = evidence["name_probes"]
    assert evidence["probe_sha256"] == hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    results = {}
    for key, parts in variants(source):
        record = probes[key]
        assert record["workbook_sha256"] == hashlib.sha256(parts["xl/workbook.xml"]).hexdigest()
        assert record["chart_sha256"] == hashlib.sha256(parts["xl/charts/chart1.xml"]).hexdigest()
        assert record["cells"] == [37,-4.5,"Other"]
        if key in ("baseline", "unshadowed"):
            local = "Amounts" if key == "baseline" else "LocalAmounts"
            ranges = [["Amounts"], ["'Q1''s Data'." + local]]
            for phase, target in (("opened", expected["before"]), *expected.items()):
                actual = record[phase]
                assert actual["ranges"] == ranges, (key, phase, "series binding", actual)
                assert actual == dict(target, ranges=ranges), (key, phase, "series data", actual)
            results[key] = "matched"
            continue
        assert record["opened"] is None
        actual = {phase:record[phase] for phase in expected}
        result = "matched"
        if actual != expected:
            if key == "union_labels":
                cached = snapshot(False, internal=True)
                assert actual == dict(before=cached,after=cached), record
                result = "internal_cache"
            else:
                columns = (0,) if key == "union_values" else (1,)
                assert actual == dict(before=snapshot(False,columns),after=snapshot(True,columns)), record
                result = "missing_second" if columns == (0,) else "missing_first"
        results[key] = result
    assert probes.keys() == results.keys()
    return results
