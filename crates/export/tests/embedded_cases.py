"""Independent consumers for an editable PowerPoint chart package."""
import json
from pathlib import Path
from io import BytesIO
from zipfile import ZipFile, ZIP_DEFLATED
from xml.etree import ElementTree as ET

import openpyxl
from pptx import Presentation

SOURCE = "embedded-formulas.pptx"
BOOK = "ppt/embeddings/chart1.xlsx"
SHEET = "Q1's Net"


def expected(edited):
    return dict(values=[9,21,12] if edited else [6,14,8],
                labels=["North","Central" if edited else "East","South"], title="Adjusted net" if edited else "Net sales")


def check(stream, edited):
    chart = Presentation(str(stream) if isinstance(stream, Path) else stream).slides[0].shapes[0].chart
    series, = chart.series
    want = expected(edited)
    assert list(series.values) == want["values"] and series.name == want["title"]
    assert [category.label for category in chart.plots[0].categories] == want["labels"]
    root = ET.fromstring(chart.part.blob)
    for role, address in [("tx","[0]!Headline"), ("cat","[0]!Regions"), ("val","'Q1''s Net'!Totals")]:
        assert root.findtext(".//{*}ser/{*}"+role+"/*/{*}f") == address
    link = root.find("{*}externalData")
    rid = link.get("{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id")
    rel = chart.part.rels[rid]
    assert rel.reltype.endswith("/package") and not rel.is_external
    assert str(rel.target_part.partname) == "/" + BOOK
    raw = rel.target_part.blob
    book = openpyxl.load_workbook(BytesIO(raw))
    assert book.sheetnames == ["Inputs", SHEET]
    inputs, net = book.worksheets
    assert inputs.column_dimensions["D"].width == 24 and inputs.row_dimensions[12].height == 30
    assert inputs["H12"].value == "Audit trail" and str(inputs.merged_cells) == "H12:J12"
    assert [inputs["D5"].value, inputs["E5"].value, net["H5"].value] == want["labels"]
    assert inputs["F5"].value == "Skipped" and inputs["H5"].value == "Wrong tab"
    assert [c.value for c in inputs[6][3:6]] == [3,7,4]
    assert inputs["D8"].value == (3 if edited else 2)
    assert inputs["B2"].value == (1 if edited else 2) and inputs["B3"].value == 1
    assert net["C8"].value == "Adjusted net" and net["C9"].value == "Net sales"
    assert net.cell(7+inputs["B2"].value,3).value == want["title"]
    assert [c.value for c in inputs[7][3:6]] == [23,13,17]
    assert inputs["G2"].value == "=SUM(SelectedRow)" and inputs["H2"].value == "=SUM(SelectedColumn)"
    assert inputs["I2"].value == "=SUM(WindowData)"
    references = {
        "WindowData": "INDEX(sourcealias,pickaxis,pickaxis):INDEX(sourcealias,pickaxis,3)",
        "SourceAlias": "matrixsource",
        "PickAxis": "'Inputs'!$B$2",
        "MatrixSource": "'Inputs'!$D$6:$F$7",
        "SalesOrigin": "'Q1''s Net'!$C$9",
    }
    assert set(book.defined_names) == {"Rate", "Totals", "Regions", "Headline", "SelectedRow", "SelectedColumn"} | set(references)
    for name, formula in references.items():
        assert book.defined_names[name].attr_text == formula
    assert set(net.defined_names) == {"Totals"} and not inputs.defined_names
    for key, ref in [("Rate","$D$8"),("Totals","$D$6:$F$6")]:
        assert list(book.defined_names[key].destinations) == [("Inputs",ref)]
    assert book.defined_names["Regions"].attr_text == "'Inputs'!$D$5:$E$5,'Q1''s Net'!$H$5"
    assert book.defined_names["Headline"].attr_text == "INDEX(('Q1''s Net'!$B$8:$F$8,'Q1''s Net'!$B$9:$F$9),1,2,'Inputs'!$B$2)"
    assert net.defined_names["Totals"].attr_text == "OFFSET(salesorigin,0,'Inputs'!$B$3,1,COUNTA('Q1''s Net'!$C$9:$J$9)-1)"
    assert book.defined_names["SelectedRow"].attr_text == "INDEX('Inputs'!$D$6:$F$7,'Inputs'!$B$2,0)"
    assert book.defined_names["SelectedColumn"].attr_text == "INDEX('Inputs'!$D$6:$F$7,0,'Inputs'!$B$2)"
    computed = openpyxl.load_workbook(BytesIO(raw), data_only=True)
    assert [c.value for c in computed["Inputs"][2][6:9]] == ([14,26,14] if edited else [53,20,30])
    cached = computed[SHEET]
    for col, value in zip("DEF", want["values"]):
        assert net[col+"9"].value == "=Inputs!"+col+"6*Rate"
        assert cached[col+"9"].value == value == inputs[col+"6"].value * inputs["D8"].value
    return want


def corrupt(payload, mutation):
    member, old, new = mutation
    output = BytesIO()
    with ZipFile(BytesIO(payload)) as original, ZipFile(output, "w", ZIP_DEFLATED) as result:
        for name in original.namelist():
            part = original.read(name)
            if name == member:
                assert old.encode() in part
                part = part.replace(old.encode(),new.encode(),1)
                ET.fromstring(part)
            result.writestr(name, part)
        assert member in original.namelist()
    return output.getvalue()


def verify_observations(folder, observed, readers, digest):
    import hashlib
    source = digest(Path(__file__).with_name("fixtures") / SOURCE)
    assert digest(folder / SOURCE) == source
    assert readers["embedded_validator_sha256"] == digest(Path(__file__))
    names = {"embedded-formulas-"+stage+".pptx" for stage in ("saved","edited")}
    assert set(observed) == names
    cases = [c for c in readers["cases"] if c["check"] == "embedded"]
    registry = json.loads((Path(__file__).parents[3]/"tests/office/capabilities.json").read_text(encoding="utf-8"))
    required = sorted(c["id"] for c in registry if c["check"] == "embedded")
    assert sorted(c["id"] for c in cases) == required and {c["fixture"] for c in cases} == names
    for c in cases:
        assert c["result"] == "passed" and c["expected_corruption_detected"]
        assert c["source_sha256"] == source and c["sha256"] == observed[c["fixture"]]["sha256"]
    for name, item in observed.items():
        deck = folder / name
        assert digest(deck) == item["sha256"]
        with ZipFile(deck) as package:
            assert hashlib.sha256(package.read(BOOK)).hexdigest() == item["workbook_sha256"]
        want = check(deck, "-edited" in name)
        assert item["values"] == item["recomputed"] == want["values"]
        assert item["labels"] == want["labels"] and item["series"] == [want["title"]]
        assert item["changed"] == [15,35,20]
        assert item["selected"] == ([14,26,14] if "-edited" in name else [53,20,30]), item
        assert item["reselected"] == ([53,20,30] if "-edited" in name else [14,26,14]), item
    return observed


def edited_input(saved):
    # Change the selected area, rate and label without updating any caches.
    out = BytesIO()
    with ZipFile(BytesIO(saved)) as deck, ZipFile(out, "w", ZIP_DEFLATED) as result:
        for name in deck.namelist():
            data = deck.read(name)
            if name == BOOK:
                data = corrupt(data, ("xl/worksheets/sheet1.xml", 'r="B2" t="n"><v>2', 'r="B2" t="n"><v>1'))
                data = corrupt(data, ("xl/worksheets/sheet1.xml", 'r="D8" t="n"><v>2', 'r="D8" t="n"><v>3'))
                data = corrupt(data, ("xl/sharedStrings.xml", ">East<", ">Central<"))
            result.writestr(name, data)
    return out.getvalue()


def verify_browser(files):
    for stage in ("saved", "edited"):
        edited = stage == "edited"
        want = check(BytesIO(files[stage+".pptx"]), edited)
        svg = ET.fromstring(files[stage+".svg"])
        labels = [item.text for item in svg.findall(".//{*}text")]
        assert all(label in labels for label in want["labels"])
        heights = [float(bar.get("height")) for bar in svg.findall(".//{*}rect")
                   if bar.get("fill", "").lower() == "#336699"]
        assert len(heights) == 3 and min(heights) > 0
        for height, value in zip(heights, want["values"]):
            assert abs(height / heights[1] - value / want["values"][1]) < 0.001
    # Different runners can use different ZIP compression and timestamps.
    def members(blob):
        with ZipFile(BytesIO(blob)) as z:
            return {name: members(z.read(name)) if name == BOOK else z.read(name) for name in z.namelist()}
    assert members(files["changed.pptx"]) == members(edited_input(files["saved.pptx"]))


if __name__ == "__main__":
    import sys
    folder = Path(sys.argv[1])
    if sys.argv[2] == "edit":
        (folder / "changed.pptx").write_bytes(edited_input((folder / "saved.pptx").read_bytes()))
    else:
        verify_browser({f.name: f.read_bytes() for f in folder.iterdir() if f.suffix in (".pptx",".svg")})
