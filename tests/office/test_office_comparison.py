"""Corrupt isolated copies of real LibreOffice PDFs and chart observations."""
from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

import pymupdf

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT/"e2e/tests"), str(ROOT/"crates/export/tests")]
from office_comparison import Difference, comparison_report


def reject(folder, operation, **expected):
    output = folder/"failed.json"
    try:
        with comparison_report(output, {}):
            operation()
    except Difference:
        result = json.loads(output.read_bytes())
        assert result["result"] == "failed"
        actual = result["failure"]
        assert {key: actual[key] for key in expected} == expected, actual
        print("Located", actual["file"], actual["field"], actual.get("stage"))
    else:
        raise AssertionError(f"Unexpected success for {expected}")


def check_calc_losses(source, report):
    from dynamic_cases import check_calc
    from verify_calc_print import check_threads, check_legacy_threads, formula_mismatches

    version = report["version"]
    rows = {item["mode"]:item for item in report["checks"]}
    actual = check_calc(rows["spill-blocked"], version)
    assert formula_mismatches({"spills": {}, "formula_differences": {}}) == {}
    for family in ("spills", "formula_differences"):
        isolated = {"spills": {}, "formula_differences": {}}
        isolated[family] = {"sample": {"before": {}, "after": {"D3": {"actual": 1, "expected": 2}}}}
        assert formula_mismatches(isolated) == {"sample": ["D3"]}

    thread = deepcopy(rows["threads"])
    observed = check_threads(source, thread, version)
    for stage in ("notes", "reopened_notes"):
        thread[stage]["Sparse"][1][2] = thread[stage]["Unchanged"][0][2] + "!"
    try:
        check_threads(source, thread, version)
    except AssertionError:
        pass
    else:
        raise AssertionError("accepted substituted thread author")
    if version == "26.2.7.3":
        from zipfile import ZipFile
        from xml.etree import ElementTree as ET
        with ZipFile(source/"threads-lo.xlsx") as archive:
            parts = {name:archive.read(name) for name in archive.namelist()}
        for fault in ("orphan", "person-type", "thread-type", "dangling"):
            broken = parts.copy()
            if fault == "orphan":
                broken["xl/persons/users.xml"] = b"<users/>"
            elif fault == "dangling":
                name = "xl/_rels/workbook.xml.rels"
                rels = ET.fromstring(parts[name])
                ET.SubElement(rels, "Relationship", Id="bad", Target="missing.xml",
                              Type="http://schemas.microsoft.com/office/2017/10/relationships/person")
                broken[name] = ET.tostring(rels)
            else:
                types = ET.fromstring(parts["[Content_Types].xml"])
                kind = "person" if fault == "person-type" else "threadedcomments"
                ET.SubElement(types, "Override", PartName="/xl/missing.xml",
                              ContentType=f"application/vnd.ms-excel.{kind}+xml")
                broken["[Content_Types].xml"] = ET.tostring(types)
            try:
                check_legacy_threads(broken, observed["reopened"])
            except AssertionError:
                continue
            raise AssertionError(fault)
        assert actual["opened"]["C2"] == {"expected": "err:541", "actual": 5}
        for stage in actual:
            bad = deepcopy(rows["spill-blocked"])
            bad["stages"][stage]["D2"] = 123
            try:
                check_calc(bad, version)
            except AssertionError:
                continue
            raise AssertionError((stage, "accepted damaged scalar result"))


def calc(source, folder):
    import series_cases
    from verify_calc_print import drawing_boxes

    report = json.loads((source/"calc-evidence.json").read_bytes())
    check_calc_losses(source, report)
    item, = [row for row in report["checks"] if row["mode"] == "linked-series-edited"]
    series_cases.check_calc(item)
    item["changed_chart"]["values"][1][1] = 4.5
    reject(folder, lambda: series_cases.check_calc(item), file=item["fixture"], stage="changed",
           sheet="Report", chart=1, field="values", point=2, series=2, expected=-4.5, actual=4.5)

    path = folder/"drawing-areas-lo.pdf"
    with pymupdf.open(source/path.name) as pdf:
        x0,y0,x1,y1,_ = drawing_boxes(pdf)[0]["00c000"]
        x, y = (x0+x1)//2, (y0+y1)//2
        pdf[0].draw_rect((x,y,x+1,y+1), color=None, fill=(1,1,1))
        pdf.save(path)
    with pymupdf.open(path) as pdf:
        reject(folder, lambda: drawing_boxes(pdf), file=path.name, stage="pixels",
               page=1, x=x, y=y, expected="00c000", actual="ffffff")


def impress(source, folder):
    from impress_pages import check_document, digest, verify_bands, verify_charts

    data = json.loads((source/"impress-pages.json").read_bytes())
    readers = json.loads((source/"evidence.json").read_bytes())
    verify_bands(source, data["bands"], readers)
    for suffix, field, value in (
        ("-edited", "heights", [1322,1852,1587]),
        ("-open-both", "bounds", [0,0,100,100]),
        ("-open-both", "grid", [["Merged","","Tall"],["","",""]]),
        ("-open-row", "widths", [1,2]),
        ("-open-column", "sha256", "0"*64),
    ):
        altered = deepcopy(data["bands"])
        altered["merged-bands"+suffix][field] = value
        try:
            verify_bands(source, altered, readers)
        except AssertionError:
            continue
        raise AssertionError((suffix, field, "corruption accepted"))

    deck = "media-turns-edited"
    charts = data["media"][deck]["charts"]
    verify_charts(source, deck, charts)
    altered = deepcopy(charts)
    altered[1]["values"][1][0] = -6
    reject(folder, lambda: verify_charts(source, deck, altered), file=deck+".pptx",
           chart=2, slide=1, shape=4, field="values", point=2, series=1, expected=6, actual=-6)
    charts[0]["worksheet"][1][1] = 12
    reject(folder, lambda: verify_charts(source, deck, charts), file=deck+".pptx",
           chart=1, part="ppt/embeddings/chart1.xlsx", sheet="Data", row=2, column=2, expected=1, actual=12)

    name = "pages-portrait-edited"
    path = folder/(name+".pdf")
    item = data["checks"][name]
    check_document(source, name, item)
    for kind in ("pixel", "character"):
        with pymupdf.open(source/path.name) as pdf:
            page = pdf[0]
            if kind == "pixel":
                page.draw_rect((3,3,6,6), color=None, fill=(1,0,0))
                expected = dict(field="pixel RGB", x=4, y=4, expected=[224,239,250], actual=[255,0,0])
            else:
                # Keep the same number of text spans and the shape observation.
                box, = page.search_for("Beta")
                page.add_redact_annot(box, fill=False)
                page.apply_redactions(images=0, graphics=0)
                page.insert_text((box.x0,box.y1-3), "Beto", fontsize=24, overlay=False)
                expected = dict(field="text", span=1, character=4, expected="Beta", actual="Beto")
            pdf.save(path)
        # Bind the changed PDF so a digest rejection cannot satisfy the test.
        item["pdf_sha256"] = digest(path)
        reject(folder, lambda: check_document(folder, name, item),
               file=path.name, stage="pdf", page=1, sha256=item["pdf_sha256"], **expected)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    with TemporaryDirectory() as directory:
        {"calc":calc, "impress":impress}[sys.argv[2]](Path(sys.argv[1]), Path(directory))
