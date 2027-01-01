"""Connect each LibreOffice operation to its actual input bytes and Rust producer."""
from codecs import BOM_UTF8
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
import json
from zipfile import ZipFile
from xml.etree import ElementTree as ET

import openpyxl
import pdf_fonts


def rendered_font(pdf, text):
    matches = [(p["page"], s) for p in pdf["pages"] for s in p["spans"] if s["text"].strip() == text]
    assert len(matches) == 1, (text, matches)
    page, run = matches[0]
    return dict(face=run["face"], points=run["points"], page=page)


def section_fonts(path, fonts, writer, syntra):
    """Compare the same unstyled paragraph in each of three page layouts."""
    w = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
    with ZipFile(path) as package:
        body = ET.fromstring(package.read("word/document.xml"))
        if "word/styles.xml" in package.namelist():
            styles = ET.fromstring(package.read("word/styles.xml"))
            normal, = [s for s in styles.findall(w+"style")
                       if s.get(w+"type") == "paragraph" and s.get(w+"default") == "1"]
            assert normal.find(w+"basedOn") is None and normal.find(w+"rPr") is None
            assert styles.find(w+"docDefaults") is None
    assert fonts.keys() == {"Tall06", "Wide17", "Last03"}
    probes = {}
    for text, uno in fonts.items():
        para, = [p for p in body.iter(w+"p") if [t.text for t in p.iter(w+"t")] == [text]]
        assert all(para.find(".//"+w+tag) is None for tag in ("pStyle","rStyle","rFonts","sz"))
        lo = rendered_font(writer, text)
        local = rendered_font(syntra, text)
        assert uno["face"] and abs(uno["points"]-lo["points"]) < 0.1, "Writer size mismatch"
        assert abs(local["points"]-11) < 0.1, "Syntra size mismatch"
        probes[text] = dict(declared=None, uno=uno, libreoffice=lo, syntra=local)
    return probes


def print_font(path, layout, pdf):
    """Follow one cell from the actual style table through UNO to PDF text."""
    large = path.stem == "print-large-edited"
    address = "C4" if path.stem.endswith("-edited") else "B3"
    sheet = openpyxl.load_workbook(path)["O'Brien, FY"]
    cell = sheet[address]
    assert cell.value == "ID001"
    # Without styles.xml openpyxl supplies its own Calibri 11 default.
    with ZipFile(path) as book:
        assert ("xl/styles.xml" in book.namelist()) == large
    declared = None
    if large:
        assert cell.has_style and (cell.font.name, cell.font.sz) == ("Calibri", 12)
        declared = dict(face=cell.font.name, points=cell.font.sz)
    rendered = rendered_font(pdf, cell.value)
    assert rendered["page"] == (2 if address == "C4" else 1)
    assert layout["font"] and abs(layout["points"] - rendered["points"]) < 0.1
    return dict(sheet=sheet.title, address=address, text=cell.value, declared=declared,
                uno=dict(face=layout["font"], points=layout["points"]), rendered=rendered)


def rich_fonts(path, pdf):
    """Match visible rich cells by row label, not by the order of PDF text objects."""
    sheet = openpyxl.load_workbook(path, rich_text=True)["Runs"]
    page, = pdf["pages"]
    spans = page["spans"]
    probes = {}
    for row in (2, 4, 7):
        label = f"RUN{row}"
        cell = sheet[f"B{row}"]
        expected = "onetwo" if row == 4 else "甲 & blue 😀"
        assert sheet[f"A{row}"].value == label and str(cell.value) == expected
        assert isinstance(cell.value, openpyxl.cell.rich_text.CellRichText)
        assert len(cell.value) == (2 if row == 4 else 3)
        assert (cell.font.name, cell.font.sz) == ("Calibri", 11)
        for run in cell.value:
            if not isinstance(run, str):
                assert run.font.rFont is None and run.font.sz is None
        anchor, = [s for s in spans if s["text"].strip() == label]
        assert abs(anchor["points"] - 11) < 0.1 and anchor["face"]
        x, y = anchor["origin"]
        # Runs on one row can have different baselines after font substitution.
        parts = sorted((s for s in spans if s["origin"][0] > x and abs(s["origin"][1]-y) < 4),
                       key=lambda s: s["origin"][0])
        chars = []
        for part in parts:
            assert part["face"] and abs(part["points"] - cell.font.sz) < 0.1, (cell.coordinate, part)
            for char in part["text"]:
                if not char.isspace():
                    chars.append(dict(char=char, face=part["face"], points=part["points"]))
        # pdf_fonts omits whitespace-only spans. Workbook text above is exact.
        assert "".join(c["char"] for c in chars) == expected.replace(" ", ""), (cell.coordinate, chars)
        probes[cell.coordinate] = dict(text=expected, declared=cell.font.name, points=cell.font.sz,
                                       label_face=anchor["face"], glyphs=chars)
    assert probes["B2"] == probes["B7"], "Different fonts for repeated rich text"
    return probes


def compare_rich_fonts(folder, entries, controls):
    original, saved = (entries[name] for name in ("rich-colors", "rich-roundtrip"))
    for entry in (original, saved):
        entry["rich_fonts"] = rich_fonts(folder / entry["file"], entry["pdf"])
    expected = original["rich_fonts"]

    def check(got):
        for address, probe in expected.items():
            assert got[address] == probe, (address, probe, got[address])

    check(saved["rich_fonts"])
    for label in ("missing-glyph", "moved-row", "changed-face"):
        damaged = deepcopy(saved["pdf"])
        part, = [s for s in damaged["pages"][0]["spans"] if "one" in s["text"]]
        if label == "missing-glyph":
            part["text"] = part["text"].replace("one", "on")
        elif label == "moved-row":
            part["origin"][1] += 14
        else:
            part["face"] += "-wrong"
        try:
            check(rich_fonts(folder / saved["file"], damaged))
        except AssertionError as error:
            assert error.args[0][0] == "B4", error
            controls.append("calc-rich-" + label)
        else:
            raise AssertionError("Accepted incorrect rich text " + label)


def verify(folder, outputs, pagination):
    def load(name):
        return json.loads((folder / (name + ".json")).read_bytes())

    calc, writer, boundaries, slides = map(load, (
        "calc-evidence", "writer-evidence", "boundaries-evidence", "impress-pages"))
    environment = dict(version=calc["version"], os=calc["os"])
    assert all(environment.values())
    for report in (writer, boundaries, slides):
        assert all(report[key] == value for key, value in environment.items())
    inputs = {"calc": {}, "writer": {}, "impress": {}}

    def verify_digest(app, operation, filename, digest):
        if filename == "boundaries-control.docx":
            assert (app, operation) == ("writer", "boundaries/control")
            source = sha256((folder / filename).read_bytes()).hexdigest()
        elif operation.startswith("pagination/"):
            assert app == "writer"
            source = pagination["sha256"][filename]
        else:
            assert filename in outputs, (app, operation, filename)
            source = outputs[filename]["sha256"]
        expected = source
        if app == "calc" and operation in ("auto-plain", "auto-bom"):
            text = (folder / filename).read_bytes().removeprefix(BOM_UTF8)
            expected = sha256((BOM_UTF8 if operation == "auto-bom" else b"") + text).hexdigest()
        assert expected == digest, (app, operation, filename)
        return source

    def record(app, operation, filename, observed):
        assert operation not in inputs[app], operation
        source = verify_digest(app, operation, filename, observed["sha256"])
        entry = dict(file=filename, input_sha256=observed["sha256"])
        if filename in outputs:
            entry.update(source_sha256=source, test=outputs[filename]["test"])
        if "outcomes" in observed:
            entry["actions"] = sorted(observed["outcomes"])
        if "pdf_sha256" in observed:
            # Chart inputs carry their extension to distinguish Calc and Impress.
            stem = operation.rsplit("/", 1)[-1]
            suffix = "-lo.pdf" if (app == "calc" and "/" not in operation) or operation.startswith("pagination/") else ".pdf"
            pdf = stem + suffix
            entry["pdf"] = dict(file=pdf, **pdf_fonts.inspect((folder / pdf).read_bytes(), observed["pdf_sha256"]))
        if app == "calc" and operation.startswith("print"):
            entry["font_probe"] = print_font(folder / filename, observed["layout"], entry["pdf"])
        inputs[app][operation] = entry

    for item in calc["checks"]:
        mode = item["mode"]
        filename = "fields.csv" if mode in ("infer", "text", "auto-plain", "auto-bom") else mode + ".xlsx"
        assert item["fixture"] == filename and item["result"] == "passed"
        record("calc", mode, filename, item)
    assert inputs["calc"].keys() == load("print-evidence")["capabilities_by_mode"].keys()

    for mode, item in writer["cases"].items():
        record("writer", "review/" + mode, f"review-{mode}.docx", item)
    for family, cases in boundaries["cases"].items():
        for mode, item in cases.items():
            stem = "review-" + family if mode == "source" else f"{family}-{mode}"
            record("writer", f"{family}/{mode}", stem + ".docx", item)
    for family in ("grid", "pictures", "anchors", "columns", "citations"):
        for stem, item in boundaries[family].items():
            record("writer", f"{family}/{stem}", stem + ".docx", item)
    from writer_pagination import PAGINATION_CASES, consumer_pagination
    from writer_note_grid import check_readback
    assert boundaries["pagination"].keys() == PAGINATION_CASES.keys()
    for stem, item in boundaries["pagination"].items():
        operation = "pagination/" + stem
        record("writer", operation, stem + ".docx", item)
        entry = inputs["writer"][operation]
        entry["numbering"] = consumer_pagination(folder / entry["pdf"]["file"], stem, libreoffice=True)
        if stem.startswith("note-grid"):
            check_readback(item["notes"], stem)
            entry["notes"] = item["notes"]
        if stem in ("mixed", "mixed-edited"):
            entry["font_probes"] = section_fonts(folder / entry["file"], item["fonts"], entry["pdf"],
                                                pagination["pdf_fonts"][stem+".pdf"])
    for group, cases in slides.items():
        if isinstance(cases, dict):
            for name, item in cases.items():
                filename = name if Path(name).suffix else name + ".pptx"
                # The chart comparison opens the XLSX pair with Calc.
                app = "calc" if filename.endswith(".xlsx") else "impress"
                record(app, f"{group}/{name}", filename, item)

    controls = []
    for label, app, op, other in (
        ("csv-bom-swap", "calc", "auto-bom", "auto-plain"),
        ("calc-history-swap", "calc", "layout-axis", "layout-undo"),
        ("writer-reflow-swap", "writer", "pagination/page-notes", "pagination/moved-notes"),
        ("writer-section-swap", "writer", "pagination/mixed", "pagination/mixed-edited"),
        ("writer-review-swap", "writer", "review/accepted", "review/rejected"),
        ("impress-deck-swap", "impress", "checks/pages-portrait", "checks/pages-portrait-edited"),
    ):
        group = inputs[app]
        try:
            verify_digest(app, op, group[op]["file"], group[other]["input_sha256"])
        except AssertionError:
            controls.append(label)
        else:
            raise AssertionError(f"Accepted wrong LibreOffice input: {label}")
    # A cropped PDF must not excuse missing data in the underlying UNO tree.
    for fault in ("truncated-rows","wrong-inner-cell","stale-page","swapped-notes"):
        damaged = deepcopy(inputs["writer"]["pagination/note-grid"]["notes"])
        outer, = [t for t in damaged["tables"] if "B2" in t]
        if fault == "truncated-rows":
            del outer["B35"]
        elif fault == "wrong-inner-cell":
            outer["B30"][1] = outer["B6"][1]
        elif fault == "stale-page":
            outer["B34"] = ["Data32 P STALE"]
        else:
            damaged["footnotes"].reverse()
        try:
            check_readback(damaged, "note-grid")
        except AssertionError:
            controls.append("note-grid-uno-"+fault)
        else:
            raise AssertionError(f"Undetected footnote damage: {fault}")
    source, edited = (inputs["writer"]["pagination/"+stem] for stem in ("mixed", "mixed-edited"))
    for text, sample in source["font_probes"].items():
        for app in ("uno", "libreoffice", "syntra"):
            other = edited["font_probes"][text][app]
            assert all(sample[app][k] == other[k] for k in ("face", "points")), (app, text)
    stale = boundaries["pagination"]["mixed-edited"]["fonts"].copy()
    stale["Wide17"] = dict(stale["Wide17"], points=stale["Wide17"]["points"]+1)
    try:
        section_fonts(folder / edited["file"], stale, edited["pdf"], pagination["pdf_fonts"]["mixed-edited.pdf"])
    except AssertionError as error:
        assert str(error) == "Writer size mismatch"
        controls.append("stale-writer-font-size")
    else:
        raise AssertionError("Accepted stale Writer font size")
    compare_rich_fonts(folder, inputs["calc"], controls)
    probes = {mode: item["font_probe"] for mode, item in inputs["calc"].items() if mode.startswith("print")}
    for mode in ("print", "print-default"):
        before, after = probes[mode], probes[mode + "-edited"]
        assert before["uno"] == after["uno"]
        for key in ("face", "points"):
            assert before["rendered"][key] == after["rendered"][key]
    enlarged = inputs["calc"]["print-large-edited"]
    try:
        print_font(folder / enlarged["file"], dict(font="Calibri", points=11), enlarged["pdf"])
    except AssertionError:
        controls.append("stale-calc-font-size")
    else:
        raise AssertionError("Accepted stale Calc font size")
    for app, group in inputs.items():
        pdfs = [v["pdf"] for v in group.values() if "pdf" in v]
        assert any(page["spans"] for pdf in pdfs for page in pdf["pages"]), app
        first, other = pdfs[0], next(p for p in pdfs if p["sha256"] != pdfs[0]["sha256"])
        try:
            pdf_fonts.inspect((folder / first["file"]).read_bytes(), other["sha256"])
        except AssertionError:
            controls.append(app + "-pdf-font-source")
        else:
            raise AssertionError(f"Accepted swapped {app} PDF for font observations")
    return dict(environment, operations=inputs), controls
