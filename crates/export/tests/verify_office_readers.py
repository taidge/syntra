"""Read syntra's standard Office output with independent Python readers.

Requires openpyxl and python-pptx (known-good local versions: 3.1.5 / 1.0.2).
First run the office_fixture_smoke Rust example with a workspace output folder.
Usage: python crates/export/tests/verify_office_readers.py <output-dir>
Neither reader consults syntra customXml. Tests assert standard parts' content.
"""
import csv
import io
import platform
import hashlib
import posixpath
import sys
import time
import traceback
import json
from pathlib import Path
from zipfile import ZipFile
from xml.etree import ElementTree as E
import openpyxl
from pptx import Presentation

if not __debug__:
    raise RuntimeError("Office checks require Python assertions enabled")

folder = Path(sys.argv[1])
manifest = Path(__file__).resolve().parents[3] / "tests/office/capabilities.json"
cases = json.loads(manifest.read_text(encoding="utf-8"))
word = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"


def verify_structure(parts):
    assert not any(name.startswith("customXml/") for name in parts)
    root = E.fromstring(parts["_rels/.rels"])
    assert sum(link.get("Type", "").endswith("/officeDocument") for link in root) == 1
    types = E.fromstring(parts["[Content_Types].xml"])
    overrides = {node.get("PartName", "").lstrip("/") for node in types if node.get("PartName")}
    defaults = {node.get("Extension") for node in types if node.get("Extension")}
    assert overrides <= parts.keys(), overrides - parts.keys()
    for name, data in parts.items():
        if name == "[Content_Types].xml":
            continue
        assert name in overrides or name.rsplit(".", 1)[-1] in defaults, name
        if name.endswith(".xml"):
            E.fromstring(data)
        if not name.endswith(".rels"):
            continue
        ids = set()
        for link in E.fromstring(data):
            assert link.attrib["Id"] not in ids, name
            ids.add(link.attrib["Id"])
            if link.get("TargetMode") == "External":
                continue
            base = posixpath.dirname(posixpath.dirname(name))
            target = posixpath.normpath(posixpath.join(base, link.attrib["Target"])).lstrip("/")
            assert target in parts, (name, target)


def revisions(parts, case):
    root = E.fromstring(parts["word/document.xml"])
    edits = [e for e in root.iter() if e.tag in (word+"del", word+"ins")]
    assert len(edits) == len({e.attrib[word+"id"] for e in edits}) == 2
    assert all(e.attrib[word+"author"] == "Reviewer" for e in edits)
    for action, excluded in (("accept", "del"), ("reject", "ins")):
        lines = ["".join(t.text or "" for run in p if run.tag != word+excluded
                         for t in run.iter() if t.tag in (word+"t", word+"delText"))
                 for p in root.iter(word+"p")]
        assert lines == case[action], (action, lines)


def candidate_workbook(parts, *, data_only=False):
    # Read the actual candidate package, including the mutated part.
    data = io.BytesIO()
    with ZipFile(data, "w") as package:
        for name, payload in parts.items():
            package.writestr(name, payload)
    return openpyxl.load_workbook(data, data_only=data_only)


def sheet_rules(parts, case):
    sheet = candidate_workbook(parts).active
    rules = sorted(sheet.conditional_formatting["A1:A3"], key=lambda rule: rule.priority)
    assert [(r.priority, r.type, r.operator, r.formula, r.dxf.fill.fgColor.rgb) for r in rules] == [
        (1, "cellIs", "greaterThan", ["20"], "FF008844"),
        (2, "cellIs", "greaterThan", ["10"], "FFFFAA00"),
    ]
    validations = sheet.data_validations.dataValidation
    assert [(v.type, str(v.sqref), v.formula1) for v in validations] == [
        ("list", "B1:B3", '"Open,Closed"'), ("custom", "C1:C3", "C1>A1"),
    ]
    assert all(v.showErrorMessage and v.error == "Invalid" for v in validations)


def sheet_layout(parts, case):
    book = candidate_workbook(parts)
    edited = case["fixture"] != "layout-swapped.xlsx"
    shifted = case["fixture"] in ("layout-axis.xlsx", "layout-redo.xlsx")
    source = "Sales FY" if edited else "Source"
    assert book.sheetnames == ([source, "Summary", "Limit"] if edited else ["Summary", source, "Limit"])
    sheet = book[source]
    assert sheet.freeze_panes == ("C4" if shifted else "B3")
    pane = sheet.sheet_view.pane
    assert (pane.xSplit, pane.ySplit) == ((2, 3) if shifted else (1, 2))
    assert str(sheet.merged_cells) == ("B2:D2" if shifted else "A1:C1")
    first, last = ("B2", "E5001") if shifted else ("A1", "D5000")
    assert sheet[first].value == "Region" and sheet[last].value == 42
    assert sheet.calculate_dimension() == f"{first}:{last}"
    assert book["Limit"]["XFD1048576"].value == 77
    qualifier = f"'{source}'" if edited else source
    assert book["Summary"]["A1"].value == f"={qualifier}!{last}+1"
    assert candidate_workbook(parts, data_only=True)["Summary"]["A1"].value == 43
    dest = "$E$5001" if shifted else "$D$5000"
    assert list(book.defined_names["SalesArea"].destinations) == [(source, f"{dest}:{dest}")]


def cell_values(parts, case):
    row = candidate_workbook(parts).active["A1:H1"][0]
    assert [(c.data_type, c.value) for c in row] == [
        ("n", None), ("s", ""), ("s", "00123"), ("b", True), ("b", False),
        ("e", "#N/A"), ("n", 0.125), ("n", 1250000),
    ]
    assert [c.number_format for c in row[6:]] == ["0.00%", "0.00E+00"]


def shared_strings(parts, case):
    source = Path(__file__).parent / "fixtures" / case["source"]
    with ZipFile(source) as original:
        sheet = E.fromstring(original.read("xl/worksheets/sheet1.xml"))
        inline = {c.get("r"): c.findtext("{*}is/{*}t")
                  for c in sheet.findall(".//{*}c[@t='inlineStr']")}
    assert inline == {"A1": "Region", "B1": "Sales", "A2": "East", "A3": "West", "A4": "East"}
    expected = [inline, {"A1": "Region", "B1": "Total Sales", "A2": "East", "A3": "West"}]
    strings = E.fromstring(parts["xl/sharedStrings.xml"])
    values = [item.findtext("{*}t") for item in strings.findall("{*}si")]
    assert int(strings.attrib["uniqueCount"]) == len(values) == len(set(values))
    assert set(values) == {text for cells in expected for text in cells.values()}
    assert int(strings.attrib["count"]) == sum(map(len, expected))
    assert {name for name in parts if name.startswith("xl/worksheets/sheet") and name.endswith(".xml")} == {
        "xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml"
    }
    for i, cells in enumerate(expected, 1):
        root = E.fromstring(parts[f"xl/worksheets/sheet{i}.xml"])
        refs = root.findall(".//{*}c[@t='s']")
        assert len(refs) == len(cells)
        actual = {}
        for cell in refs:
            index = int(cell.findtext("{*}v"))
            assert 0 <= index < len(values)
            actual[cell.get("r")] = values[index]
        assert actual == cells


def formula(parts, case):
    sheet = E.fromstring(parts["xl/worksheets/sheet1.xml"])
    cell = sheet.find(".//{*}c[@r='C1']")
    assert cell.findtext("{*}f") == case["formula"]
    assert cell.findtext("{*}v") == case["cache"]


def dates(parts, case):
    workbook = E.fromstring(parts["xl/workbook.xml"])
    assert workbook.find("{*}workbookPr").get("date1904") == case["date1904"]
    sheet = E.fromstring(parts["xl/worksheets/sheet1.xml"])
    for row, value in enumerate([0, 1, 59, 60, 61, 61 + 123 / 86400000, 61.5], 1):
        source = sheet.find(f".//{{*}}c[@r='A{row}']")
        result = sheet.find(f".//{{*}}c[@r='B{row}']")
        assert source.get("t", "n") == "n"
        assert abs(float(source.findtext("{*}v")) - value) < 1e-12
        assert result.findtext("{*}f") == f"A{row}+1"
        assert abs(float(result.findtext("{*}v")) - (value + 1)) < 1e-12
    # Civil date readers cannot distinguish the fictitious day 60 from day 59.
    # Check raw serials above and independently check representable calendar days.
    book = openpyxl.load_workbook(folder / case["fixture"], data_only=True)
    assert book.active["A2"].value.date().isoformat() == case["first"]
    assert book.active["A6"].value.date().isoformat() == case["last"]
    assert book.active["A6"].value.microsecond == 123000
    assert book.active["A7"].value.isoformat() == case["last"] + "T12:00:00"
    assert book.active["B7"].value.hour == 12


def chart(parts, case):
    root = E.fromstring(parts["ppt/slides/_rels/slide1.xml.rels"])
    links = [e.attrib["Target"] for e in root if e.attrib["Type"].endswith("/chart")]
    assert links == [case["chart"]]


def sections(parts, case):
    body = E.fromstring(parts["word/document.xml"]).find(word + "body")
    assert len(body.findall(word + "p")) == 2
    first = body.find("{*}p/{*}pPr/{*}sectPr")
    last = body.find(word + "sectPr")
    assert first.find(word + "titlePg") is not None
    assert len(body.findall(".//{*}sectPr")) == 2
    assert first.find(word + "pgNumType") is None
    assert last.find(word + "titlePg") is None
    assert last.find(word + "pgNumType").get(word + "start") == case["start"]
    rels = E.fromstring(parts["word/_rels/document.xml.rels"])
    links = {r.get("Id"): r.get("Target") for r in rels}
    rid = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"

    def furniture(section):
        result = {}
        for ref in section:
            if rid in ref.attrib:
                root = E.fromstring(parts["word/" + links[ref.get(rid)]])
                result[root.tag, ref.get(word + "type")] = "".join(root.itertext()).strip()
        return result

    assert furniture(first) == {(word+"hdr", "default"): "Introduction", (word+"hdr", "first"): "Cover"}
    assert furniture(last) == {(word+"hdr", "default"): "Chapter", (word+"hdr", "even"): "Verso",
                               (word+"ftr", "default"): "PAGE"}
    settings, = [r.get("Target") for r in rels if r.get("Type").endswith("/settings")]
    assert E.fromstring(parts["word/" + settings]).find(word+"evenAndOddHeaders") is not None


def timeline(parts, case):
    slide = E.fromstring(parts["ppt/slides/slide1.xml"])
    nodes = slide.findall(".//{*}cTn")
    assert len({n.get("id") for n in nodes}) == len(nodes)
    main, = [n for n in nodes if n.get("nodeType") == "mainSeq"]
    gate, = main.findall("{*}childTnLst/{*}par/{*}cTn")
    assert gate.find("{*}stCondLst/{*}cond").get("delay") == "indefinite"
    group, = gate.findall("{*}childTnLst/{*}par/{*}cTn")
    assert group.find("{*}stCondLst/{*}cond").get("delay") == "80"
    effects = group.findall("{*}childTnLst/{*}par/{*}cTn")
    assert [e.get("nodeType") for e in effects] == case["triggers"]
    target = slide.find(".//{*}spTree/{*}sp[2]/{*}nvSpPr/{*}cNvPr").get("id")
    for i, effect in enumerate(effects):
        assert effect.find("{*}stCondLst/{*}cond").get("delay") == str(i * 120)
        assert effect.find(".//{*}cBhvr/{*}cTn").get("dur") == str(600 + i * 100)
        assert effect.find(".//{*}cBhvr/{*}tgtEl/{*}spTgt").get("spid") == target
    start = effects[0].find("{*}stCondLst/{*}cond")
    title = slide.find(".//{*}spTree/{*}sp/{*}nvSpPr/{*}cNvPr").get("id")
    assert start.get("evt") == "onClick" and start.find(".//{*}spTgt").get("spid") == title
    behaviors = effects[0].find("{*}childTnLst")
    assert [b.tag.split("}")[-1] for b in behaviors] == ["animEffect", "animMotion"]
    assert behaviors[1].get("origin") == "layout"
    assert behaviors[1].get("path") == "M 0 0 L 0.5 0 E"
    motion = behaviors[1].find("{*}cBhvr/{*}cTn")
    assert motion.get("dur") == "350" and motion.get("repeatCount") == "2000"
    assert motion.find("{*}stCondLst/{*}cond").get("delay") == "75"
    dependency = effects[2].find("{*}stCondLst/{*}cond")
    assert dependency.get("evt") == "end"
    assert dependency.find("{*}tn").get("val") == motion.get("id")


def vectors(parts, case):
    root = E.fromstring(parts["ppt/slides/slide1.xml"])
    motion, = root.findall(".//{*}animMotion")
    scale, = root.findall(".//{*}animScale")
    assert motion.get("origin") == "layout"
    assert scale.get("zoomContents") == "1"
    assert scale.find("{*}by").attrib == {"x": "200000", "y": "150000"}
    assert [b.find("{*}cBhvr/{*}cTn").get("dur") for b in (motion, scale)] == ["1200", "1200"]
    assert motion.find(".//{*}spTgt").get("spid") == scale.find(".//{*}spTgt").get("spid")
    if case["fixture"] == "dependency.pptx":
        main = root.find(".//{*}cTn[@nodeType='mainSeq']/{*}childTnLst")
        assert len(main) == 1
        gate = main[0].find("{*}cTn")
        assert gate.find("{*}stCondLst/{*}cond").attrib == {"delay":"indefinite"}
        group, = gate.findall("{*}childTnLst/{*}par/{*}cTn")
        first, second = group.findall("{*}childTnLst/{*}par/{*}cTn")
        assert first.find(".//{*}animMotion") is motion and second.find(".//{*}animScale") is scale
        assert first.get("nodeType") == "clickEffect" and second.get("nodeType") == "afterEffect"
        cond, = second.findall("{*}stCondLst/{*}cond")
        assert cond.attrib == {"evt":"end", "delay":"350"}
        source, = cond.findall("{*}tn")
        assert source.get("val") == first.get("id")
    if case["fixture"] in ("playback.pptx", "dependency.pptx"):
        assert motion.get("path") == "M 0 0 L 0.4 0 E"
    else:
        assert motion.get("path") is None
        assert motion.find("{*}from").attrib == {"x": "-3000", "y": "4000"}
        assert motion.find("{*}to").attrib == {"x": "12500", "y": "-25000"}
        assert motion.find("{*}rCtr").attrib == {"x": "-5000", "y": "50000"}


def cascade(parts, case):
    root = E.fromstring(parts["ppt/slides/slide1.xml"])
    gate, = root.findall(".//{*}cTn[@nodeType='mainSeq']/{*}childTnLst/{*}par/{*}cTn")
    assert gate.find("{*}stCondLst/{*}cond").attrib == {"delay": "indefinite"}
    group, = gate.findall("{*}childTnLst/{*}par/{*}cTn")
    effects = group.findall("{*}childTnLst/{*}par/{*}cTn")
    assert [e.get("nodeType") for e in effects] == ["clickEffect", "afterEffect", "afterEffect"]
    ids = [node.get("id") for node in root.findall(".//{*}cTn")]
    assert len(ids) == len(set(ids))
    for previous, effect, delay in zip(effects, effects[1:], ("350", "250")):
        cond, = effect.findall("{*}stCondLst/{*}cond")
        assert cond.attrib == {"evt": "end", "delay": delay}
        assert cond.find("{*}tn").get("val") == previous.get("id")
    red, blue = root.findall(".//{*}spTree/{*}sp/{*}nvSpPr/{*}cNvPr")
    for effect, kind, target, duration in zip(effects, ("animMotion", "animScale", "animMotion"),
                                               (red, red, blue), ("1200", "1200", "800")):
        behavior = effect.find("{*}childTnLst/{*}" + kind + "/{*}cBhvr")
        assert behavior is not None
        assert behavior.find("{*}cTn").get("dur") == duration
        assert behavior.find("{*}tgtEl/{*}spTgt").get("spid") == target.get("id")
    assert effects[2].find(".//{*}animMotion").get("path") == "M 0 0 L 0.1 0 E"


def fields(parts, case):
    text = parts[case["fixture"]].decode("utf-8")
    assert text.endswith("\r\n")
    assert list(csv.reader(io.StringIO(text, newline=""), strict=True)) == case["rows"]


def check(case):
    path = folder / case["fixture"]
    if case["check"] == "fields":
        parts = {path.name: path.read_bytes()}
    else:
        with ZipFile(path) as archive:
            parts = {name: archive.read(name) for name in archive.namelist()}
            assert len(parts) == len(archive.namelist()), "duplicate part"
        verify_structure(parts)
    verify = validators[case["check"]]
    verify(parts, case)
    if "swap_effects" in case:
        name, left, right = case["swap_effects"]
        root = E.fromstring(parts[name])
        # Move entire sibling subtrees without changing targets, durations or dependencies.
        pairs = []
        for siblings in root.findall(".//{*}childTnLst"):
            kinds = [node.get("nodeType") if (node := child.find("{*}cTn")) is not None
                     else None for child in siblings]
            if left in kinds and right in kinds:
                pairs.append((siblings, kinds.index(left), kinds.index(right)))
        (siblings, i, j), = pairs
        siblings[i], siblings[j] = siblings[j], siblings[i]
        changed = E.tostring(root)
    else:
        name, before, after = case["mutation"]
        changed = parts[name].replace(before.encode(), after.encode(), 1)
    assert changed != parts[name], "mutation did not match"
    if case["check"] != "fields":
        E.fromstring(changed)  # Require syntactically valid mutations.
    try:
        verify({**parts, name: changed}, case)
    except AssertionError:
        return {"mutated_part": name, "expected_corruption_detected": True}
    raise AssertionError(f"Undetected corruption: {case['id']}")


validators = {"rules": sheet_rules, "layout": sheet_layout, "values": cell_values, "fields": fields, "cascade": cascade, "vectors": vectors, "timeline": timeline, "sections": sections, "revisions": revisions, "formula": formula, "shared_strings": shared_strings, "dates": dates, "chart": chart}
assert len({case["id"] for case in cases}) == len(cases)
assert {case["check"] for case in cases} == validators.keys()
report = {
    "scope": "Generated standard parts and CSV, independent readers and corruption controls",
    "script_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
    "os": platform.platform(),
    "manifest_sha256": hashlib.sha256(manifest.read_bytes()).hexdigest(),
    "readers": {"python": sys.version.split()[0], "openpyxl": openpyxl.__version__,
                "python-pptx": sys.modules["pptx"].__version__},
    "result": "incomplete",
    "cases": []
}


def save_report():
    (folder / "evidence.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


def read_workbook():
    workbook=openpyxl.load_workbook(folder/'imported-standard.xlsx')
    for name, labels in [("Data", ["East", "West", "East"]), ("Summary", ["East", "West"])]:
        sheet = workbook[name]
        assert [sheet[f"A{row}"].value for row in range(2, len(labels) + 2)] == labels
    cell=workbook['Data']['B2']
    assert cell.value==10 and cell.font.name=='Georgia' and cell.font.bold
    assert cell.font.color.rgb=='FF336699' and cell.fill.fgColor.rgb=='FFFFEECC'
    assert cell.border.bottom.style=='double' and cell.alignment.wrap_text
    assert cell.number_format=='0.00%'
    assert cell.border.left.color.rgb=='FF123456'
    assert cell.alignment.horizontal=='center' and cell.alignment.vertical=='top'
    print('Independent XLSX styles: ' + json.dumps({
        'number_format': cell.number_format, 'font': cell.font.name,
        'font_color': cell.font.color.rgb, 'fill_color': cell.fill.fgColor.rgb,
        'left_border_color': cell.border.left.color.rgb, 'bottom_border': cell.border.bottom.style,
        'horizontal_alignment': cell.alignment.horizontal, 'vertical_alignment': cell.alignment.vertical,
        'wrap_text': cell.alignment.wrap_text,
    }, sort_keys=True))
    assert 'SalesValues' in workbook.defined_names
    assert len(workbook['Data'].data_validations.dataValidation)==1
    assert len(workbook['Data']._charts)==1 and len(workbook['Summary']._pivots)==1
    assert workbook['Summary']._pivots[0].cache.recordCount==3


def read_presentation():
    presentation=Presentation(folder/'imported-standard.pptx')
    assert (presentation.slide_width,presentation.slide_height)==(12192000,6858000)
    slide=presentation.slides[0]
    assert len(slide.shapes)==5
    title=slide.shapes[0]
    assert title.left==762000 and title.top==571500
    assert title.text=='Rich title'
    run=title.text_frame.paragraphs[0].runs[0]
    assert run.font.name=='Georgia' and run.font.bold and str(run.font.color.rgb)=='336699'
    assert run.hyperlink.address=='https://example.org/safe'
    assert slide.shapes[1].rotation==15 and slide.shapes[2].crop_left==0.1
    assert slide.shapes[4].has_chart and tuple(slide.shapes[4].chart.series[0].values)==(10.,20.,5.)
    assert slide.notes_slide.notes_text_frame.text=='Presenter notes'
    with ZipFile(folder/'imported-standard.pptx') as package:
        root=E.fromstring(package.read('ppt/slides/slide1.xml'))
        ns={'p':'http://schemas.openxmlformats.org/presentationml/2006/main'}
        transition=root.find('p:transition',ns)
        assert transition.get('{http://schemas.microsoft.com/office/powerpoint/2010/main}dur')=='750'
        assert root.find('.//p:animEffect',ns).get('filter')=='fade'


def record(entry, verify):
    report["cases"].append(entry)
    start = time.perf_counter()
    try:
        entry["sha256"] = hashlib.sha256((folder / entry["fixture"]).read_bytes()).hexdigest()
        entry.update(verify() or {}, result="passed")
    except Exception:
        entry.update(result="failed", reason=traceback.format_exc())
        report["result"] = "failed"
    entry["elapsed_ms"] = round((time.perf_counter() - start) * 1000, 3)
    save_report()


save_report()
for case in cases:
    entry = {field: case[field] for field in ("id", "fixture", "check", "source", "operation", "module")}
    record(entry, lambda case=case: check(case))

for reader, fixture, verify in [
    ("openpyxl", "imported-standard.xlsx", read_workbook),
    ("python-pptx", "imported-standard.pptx", read_presentation),
]:
    record({"id": reader, "fixture": fixture, "check": "reader"}, verify)

failed = [entry["id"] for entry in report["cases"] if entry["result"] == "failed"]
if failed:
    raise SystemExit(f"Failed checks: {', '.join(failed)}. See {folder / 'evidence.json'}")
report["result"] = "passed"
save_report()
print(f"Verified {len(cases)} cases with negative controls and two reader checks")
