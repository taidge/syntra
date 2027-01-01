"""Read syntra's standard Office output with independent Python readers.

Requires python-docx, openpyxl and python-pptx (known-good local versions: 3.1.5 / 1.0.2).
First run tests/office/run_rust_tests.py with a fresh evidence directory.
Usage: python crates/export/tests/verify_office_readers.py <output-dir>
The readers do not consult syntra customXml. Tests assert standard parts' content.
"""
import argparse
import csv
from datetime import datetime
import io
import platform
import hashlib
import posixpath
import sys
import subprocess
import time
import traceback
import json
from pathlib import Path
from zipfile import ZipFile
from xml.etree import ElementTree as E
import openpyxl
from docx import Document
import background_cases
import local_text_cases
import formula_cases
import geometry_cases
import paint_cases
import media_cases
import scatter_cases
import embedded_cases
import label_cases
import series_cases
import pivot_cases
import dynamic_cases
import writer_cases
import boundary_cases
import writer_grid
import writer_numbering
import writer_tabs
import vertical_tabs
import writer_rows
import writer_logical
import note_cases
import thread_cases
import transition_sounds
import writer_pictures
import writer_columns
import writer_citations
import writer_anchors
from pptx import Presentation

if not __debug__:
    raise RuntimeError("Office checks require Python assertions enabled")

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("folder", type=Path)
parser.add_argument("--browser-pages", choices=("standard", "portrait"))
args = parser.parse_args()
folder = args.folder
manifest = Path(__file__).resolve().parents[3] / "tests/office/capabilities.json"
cases = json.loads(manifest.read_text(encoding="utf-8"))
sys.path.insert(0, str(manifest.parent))
from schema import properties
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


def candidate_package(parts):
    # Read the actual candidate package, including the mutated part.
    data = io.BytesIO()
    with ZipFile(data, "w") as package:
        for name, payload in parts.items():
            package.writestr(name, payload)
    return data


def candidate_workbook(parts, *, data_only=False):
    return openpyxl.load_workbook(candidate_package(parts), data_only=data_only)


def page_inheritance(parts, case):
    # Follow the actual links for every slide and layout, including corruptions.
    deck = Presentation(candidate_package(parts))
    edited = "-edited" in case["fixture"]
    size = (720, 960) if "portrait" in case["fixture"] else (960, 720)
    assert (deck.slide_width, deck.slide_height) == tuple(v*9525 for v in size)
    labels = ["Beta", "Copy", "Alpha"] if edited else ["Alpha", "Beta"]
    assert len(deck.slides) == len(labels)
    portrait = "portrait" in case["fixture"]
    changed = portrait and edited
    master_x = 90 if changed else 70
    def background(obj):
        bg = obj._element.find("{*}cSld/{*}bg")
        if bg is None:
            return None
        fill = bg.find("{*}bgPr/{*}solidFill/{*}srgbClr")
        assert fill is not None
        return fill.get("val")
    def drawings(layer, expected, grouped=False):
        shapes = [s for s in layer.shapes if not s.is_placeholder]
        assert len(shapes) == int(expected is not None) + int(grouped)
        ids = [s.shape_id for s in layer.shapes]
        def bounds(shape, rect):
            assert [shape.left, shape.top, shape.width, shape.height] == [v*9525 for v in rect]
        def group(shape, rect, child, angle, mirrored):
            bounds(shape, rect)
            ids.extend(s.shape_id for s in shape.shapes)
            transform = shape._element.find("{*}grpSpPr/{*}xfrm")
            assert shape.rotation == angle
            assert (transform.get("flipH", "0"), transform.get("flipV","0")) == (mirrored,"0")
            for tag, args, values in [("chOff",("x","y"),child[:2]), ("chExt",("cx","cy"),child[2:])]:
                node = transform.find("{*}"+tag)
                assert [int(node.get(key)) for key in args] == [v*9525 for v in values]
        if expected:
            x, color = expected
            bounds(shapes[0], (x,620,160,40))
            assert str(shapes[0].fill.fore_color.rgb) == color
        if grouped:
            outer = shapes[1]
            group(outer, (320,720,240,160), (10,20,120,80), 0, "1")
            inner, = outer.shapes
            group(inner, (20,30,60,60), (5,10,60,60), 90, "0")
            moving, fixed = inner.shapes
            bounds(moving, (30 if changed else 10, 15, 20, 10))
            bounds(fixed, (40,45,20,15))
            assert [str(s.fill.fore_color.rgb) for s in inner.shapes] == ["25934E","7139BB"]
        assert len(set(ids)) == len(ids)
    assert len(deck.slide_masters) == (2 if portrait else 1)
    expected_ids = [[2147483649,2147483650], [2147483665,2147483666]]
    for i, owner in enumerate(deck.slide_masters):
        drawings(owner, None if not portrait else (360, "884F9D") if i else (80 if changed else 40, "127DA8"))
        assert len(owner.slide_layouts) == 2
        assert background(owner) == ("DAF3DA" if changed and i == 0 else "FCFAF2")
        assert owner.name == ("Alternate" if i else "")
        assert [int(e.get("id")) for e in owner._element.sldLayoutIdLst] == expected_ids[i]
        theme, = [r.target_part for r in owner.part.rels.values() if r.reltype.endswith("/theme")]
        assert E.fromstring(theme.blob).find(".//{*}accent2/{*}srgbClr").get("val") == ("CD218D" if i else "CC5500")
        theme_root = E.fromstring(theme.blob)
        assert theme_root.find(".//{*}majorFont/{*}latin").get("typeface") == "Georgia"
        assert theme_root.find(".//{*}minorFont/{*}latin").get("typeface") == "Calibri"
        styles = owner._element.find("{*}txStyles")
        heading = styles.find("{*}titleStyle/{*}lvl1pPr/{*}defRPr")
        assert heading.attrib == dict(b="1", sz="4200" if changed and not i else "3000")
        fill, = heading.find("{*}solidFill")
        assert (fill.tag.split("}")[-1], fill.get("val")) == (
            ("srgbClr","1E7145") if changed and not i else ("schemeClr","accent1"))
        for j, layout in enumerate(owner.slide_layouts):
            grouped = bool(portrait and not i and j)
            drawings(layout, (120,"CD653B") if grouped else None, grouped)
            assert (layout._element.get("showMasterSp","1") == "0") == bool(i and j)
            assert layout.slide_master is owner
            assert layout.name == ("Detail & chart" if i else ["titleOnly","obj"][j])
            assert layout.placeholders.get(idx=0).left == (125 if i else master_x)*9525
            assert background(layout) == ("E0EFFA" if i or j else None)
            assert len(layout.placeholders) == (2 if i or j else 1)
    master, = [rel.target_part for rel in deck.part.rels.values() if rel.reltype.endswith("/notesMaster")]
    ids = [page.slide_id for page in deck.slides]
    assert len(set(ids)) == len(ids) and all(256 <= n < 2**31 for n in ids)
    assert ids == ([280, ids[1], 913] if edited else [913, 280])
    # Read the Office extension independently of python-pptx's page tree.
    root = E.fromstring(parts["ppt/presentation.xml"])
    ns = {"p":"http://schemas.openxmlformats.org/presentationml/2006/main",
          "x":"http://schemas.microsoft.com/office/powerpoint/2010/main"}
    assert [int(e.get("id")) for e in root.findall("p:sldMasterIdLst/p:sldMasterId",ns)] == [2147483648,2147483664][:len(deck.slide_masters)]
    extensions = root.findall("p:extLst/p:ext[@uri='{521415D9-36F7-43E2-AB2F-B90AF26B5E84}']", ns)
    assert len(extensions) == 1
    sections = extensions[0].find("x:sectionLst",ns)
    assert sections is not None
    expected_sections = [
        ("{2D997534-BA17-4056-9338-9F399BE79A87}", "Main", [] if edited else [913]),
        ("{5917E92E-DA28-44D0-B8C0-955D11094FBE}", "Q&A", []),
        ("{53637D31-26D0-4C22-9897-9AE505DE125F}", 'Details & "Q2"' if edited else "Details", ids if edited else [280]),
    ]
    nodes = sections.findall("x:section", ns)
    assert len(nodes) == len(expected_sections)
    for section, (key, name, members) in zip(nodes,expected_sections):
        assert section.attrib == dict(id=key, name=name)
        pages, = section.findall("x:sldIdLst", ns)
        assert [p.attrib for p in pages.findall("x:sldId", ns)] == [dict(id=str(n)) for n in members]
    for page, title in zip(deck.slides, labels, strict=True):
        first = title == "Alpha"
        assert page._element.get("showMasterSp","1") == "1"
        assert page.has_notes_slide
        notes = page.notes_slide
        assert notes.notes_text_frame.text == ("Alpha" if first else "Beta") + " notes\nSecond line"
        rels = notes.part.rels.values()
        for kind, target in [("slide", page.part), ("notesMaster", master)]:
            related, = [rel for rel in rels if rel.reltype.endswith("/" + kind)]
            assert not related.is_external and related.target_part is target
        layout = page.slide_layout
        switched = portrait and title == "Copy"
        owner = deck.slide_masters[int(switched)]
        assert layout is owner.slide_layouts[0 if first or switched else 1]
        expected = [(title, 0, (master_x,50,550,90) if first else (110,65,530,90), 36 if first else 24,
                     "Georgia", first, False, "center", 10 if first else 20)]
        if not first:
            expected.append(("Detail", 7, (80,220,520,200), 21 if changed and not switched else 17, "Calibri", True, True, "right", 12))
        assert background(page) == ("FDF0CE" if switched else None)
        effective = background(page) or background(layout) or background(owner)
        expected_color = ("DAF3DA" if changed else "FCFAF2") if first else ("FDF0CE" if switched else "E0EFFA")
        assert effective == expected_color
        assert len(page.shapes) == len(layout.placeholders) == len(expected)
        for shape, (label, idx, bounds, size, font, bold, italic, align, inset) in zip(page.shapes, expected, strict=True):
            assert shape.is_placeholder and shape.placeholder_format.idx == idx
            slot = layout.placeholders.get(idx=idx)
            assert slot is not None and slot.placeholder_format.type == shape.placeholder_format.type
            inherited = first or idx == 7
            assert (shape._element.spPr.xfrm is None) == inherited
            assert slot._element.spPr.xfrm is None
            default = bounds if inherited else (125 if switched else master_x,50,550,90)
            for obj, rect in ((shape, bounds), (slot, default)):
                assert (obj.left, obj.top, obj.width, obj.height) == tuple(v*9525 for v in rect)
            assert shape.text == label and shape.text_frame.margin_left == inset*9525
            paragraph, = shape.text_frame.paragraphs
            detail = label == "Detail"
            assert paragraph.level == int(detail) and paragraph.alignment is None
            run, = paragraph.runs
            # python-pptx exposes direct formatting. Inspect all declaration sites
            # before resolving, so flattening an equal inherited value also fails.
            override = not first and not detail
            assert run.font.name is None and run.font.italic is None
            assert run.font.bold is (False if override else None)
            assert run.font.size == (24 * 12700 if override else None)
            if override:
                assert str(run.font.color.rgb) == "A02050"
            else:
                assert run._r.find("{*}rPr/{*}solidFill") is None
            assert len(shape._element.find("{*}txBody/{*}lstStyle")) == 0
            assert len(paragraph._p.find("{*}pPr")) == 0
            kind = "bodyStyle" if detail else "titleStyle"
            level = "{*}lvl%dpPr" % (paragraph.level + 1)
            base = owner._element.find("{*}txStyles/{*}" + kind + "/" + level)
            assert base.get("algn") == {"center":"ctr", "right":"r"}[align]
            base_run = base.find("{*}defRPr")
            token = base_run.find("{*}latin").get("typeface")
            assert {"+mj-lt":"Georgia", "+mn-lt":"Calibri"}.get(token) == font
            layout_run = slot._element.find("{*}txBody/{*}lstStyle/" + level + "/{*}defRPr")
            assert layout_run.attrib == (dict(b="1") if detail else dict(sz="3600"))
            effective = {**base_run.attrib, **layout_run.attrib, **run._r.find("{*}rPr").attrib}
            assert (int(effective["sz"]), effective.get("b")=="1", effective.get("i")=="1") == (size*100, bold, italic)
    if edited:
        assert (deck.slides[0].slide_layout == deck.slides[1].slide_layout) == (not portrait)


def named_order(parts, case):
    import re
    with ZipFile(folder / case["source"]) as source:
        assert set(parts) == set(source.namelist())
        for name, data in parts.items():
            original = source.read(name)
            if name == "xl/workbook.xml":
                report, inputs, places = re.findall(rb"<sheet [^>]+/>", original)
                original = original.replace(inputs+places, places+inputs).replace(
                    b'localSheetId="1"', b'localSheetId="2"')
            assert data == original, name
    book = candidate_workbook(parts)
    assert book.sheetnames == ["Report","Places","Q1's Data"]
    assert book["Q1's Data"].defined_names["Amounts"].attr_text == "'Q1''s Data'!$C$2:$C$4"


def linked_series(parts, case):
    series_cases.check(candidate_workbook(parts), Path(case["source"]).stem)


def drawing_areas(parts, case):
    drawing = "xl/drawings/drawing1.xml"
    ns = "{http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing}"
    with ZipFile(folder / case["source"]) as archive:
        for xml in (archive.read(drawing), parts[drawing]):
            root = E.fromstring(xml)
            assert root.tag == ns + "wsDr" and len(root.findall(ns + "oneCellAnchor")) == 7
    sheet = candidate_workbook(parts).active
    assert sheet.print_area == "'Data'!$C$4:$E$35,'Data'!$H$41:$J$44"
    assert sheet.print_title_rows == "$1:$1" and sheet.print_title_cols == "$A:$A"
    assert sheet["H1"].value == "SECOND" and sheet["A42"].value == "LAST"
    def position(drawing):
        start, size = drawing.anchor._from, drawing.anchor.ext
        return (start.col, start.row, start.colOff / 9525, start.rowOff / 9525, size.cx / 9525, size.cy / 9525)
    assert [position(c) for c in sheet._charts] == [(6, 40, 64, 0, 210, 94)]
    series, = sheet._charts[0].series
    assert series.tx.v == "Sales"
    for ref, cache, address, expected in (
        (series.cat.strRef, series.cat.strRef.strCache, "A2:A4", ["East","West","East"]),
        (series.val.numRef, series.val.numRef.numCache, "B2:B4", [10,20,5]),
    ):
        assert ref.f == "'Data'!"+address
        assert cache.ptCount == len(expected)
        assert [(p.idx, p.v) for p in cache.pt] == list(enumerate(expected))
        assert [cell.value for cell, in sheet[address]] == expected
    assert sorted(position(p) for p in sheet._images) == sorted([
        (0, 0, 4, 4, 18, 14), (1, 1, 5, 4, 32, 12), (1, 2, 64, 12, 60, 36),
        (4, 6, 64, 0, 60, 32), (3, 30, 10, 0, 40, 64), (9, 42, 42, 0, 54, 36),
    ])


def rich_colors(parts, case):
    sheet = candidate_workbook(parts).active
    assert sheet.title == "Runs" and sheet.auto_filter.ref == "A1:B8"
    column, = sheet.auto_filter.filterColumn
    assert column.colId == 1 and not column.colorFilter.cellColor
    dxf = E.fromstring(parts["xl/styles.xml"]).find("{*}dxfs")[column.colorFilter.dxfId]
    blue, red, black = "FF3366FF", "FFDD2233", "FF000000"
    assert dxf.find("{*}font/{*}color").get("rgb") == blue
    assert [r for r in range(2, 9) if not sheet.row_dimensions[r].hidden] == [2, 4, 7]
    root = E.fromstring(parts["xl/worksheets/sheet1.xml"])
    def runs(row):
        result = []
        for run in root.findall(f".//{{*}}c[@r='B{row}']/{{*}}is/{{*}}r"):
            color = run.find("{*}rPr/{*}color")
            text = run.find("{*}t")
            assert text.get("{http://www.w3.org/XML/1998/namespace}space") == "preserve"
            result.append((text.text, None if color is None else "auto" if color.get("auto") == "1" else color.attrib["rgb"]))
        return result
    assert sheet["B2"].value == sheet["B3"].value == sheet["B7"].value == "\u7532 & blue \U0001f600"
    assert runs(2) == runs(7) == [("\u7532 & ", None), ("blue", blue), (" \U0001f600", red)]
    assert not runs(3) and sheet["B8"].value is None
    assert runs(4) == [("one", red), ("two", blue)]
    assert runs(5) == [("red", red), ("black", black)]
    assert runs(6) == [("auto", "auto"), ("black", black)]
    assert sheet["B5"].font.color.rgb == sheet["B6"].font.color.rgb == blue


def color_filter(parts, case):
    book = candidate_workbook(parts)
    assert book.sheetnames == ["Fill", "Font"]
    replaced = case["fixture"] == "colored-replaced.xlsx"
    defaults = case["fixture"] == "colored-defaults.xlsx"
    visible = [[8], [5, 6, 8]] if defaults else [[2, 7], [2, 4, 5]] if replaced else [[4, 5, 6], [2, 3, 4, 7]]
    green, blue, red = "FF22CC66", "FF3366FF", "FFDD2233"
    dxfs = E.fromstring(parts["xl/styles.xml"]).find("{*}dxfs")
    assert len(dxfs) == int(dxfs.get("count")) == (2 if replaced else 3)
    for i, sheet in enumerate(book):
        assert sheet.auto_filter.ref == "A1:B8" and sheet.sheet_properties.filterMode
        columns = sheet.auto_filter.filterColumn
        assert len(columns) == 1 and columns[0].colId == 1
        color = columns[0].colorFilter
        fill = not i or replaced
        assert color and color.cellColor == fill and 0 <= color.dxfId < len(dxfs)
        dxf = dxfs[color.dxfId]
        pattern = dxf.find("{*}fill/{*}patternFill")
        font = dxf.find("{*}font/{*}color")
        if defaults:
            if fill:
                assert pattern is not None and pattern.get("patternType") == "none"
                assert sheet["B3"].fill.fgColor.rgb == "FFFFFFFF"
            else:
                assert font is not None and font.get("auto") == "1"
                assert sheet["B2"].font.color.rgb == "FF000000"
        else:
            expected = blue if not fill else red if replaced and i == 0 else green
            assert pattern is not None and pattern.get("patternType") == "solid"
            assert [node.get("rgb") for node in pattern] == [expected, expected]
            if not fill:
                assert font is not None and font.get("rgb") == blue
        rules = sheet.conditional_formatting["B2:B8"]
        assert len(rules) == 1 and rules[0].operator == "greaterThan" and rules[0].formula == ["50"]
        assert rules[0].dxf.fill.fgColor.rgb == red
        assert [c.value for c in sheet["B"][1:]] == ([10,20,30,None,60,70,40] if i else [90,20,30,None,45,70,40])
        assert [c.row for c in sheet["B"] if c.fill.fgColor.rgb == green] == [2, 4, 5, 6]
        assert [c.row for c in sheet["B"] if c.font.color and c.font.color.rgb.upper() == blue] == (
            [2, 3, 4, 7] if i and not defaults else [3, 4, 7]
        )
        assert [r for r in range(2, 9) if not sheet.row_dimensions[r].hidden] == visible[i]


def date_groups(parts, case):
    book = candidate_workbook(parts)
    assert book.epoch.year == (1904 if "1904" in case["fixture"] else 1899)
    sheet = book.active
    assert [cell.value for cell in sheet["B"]] == [
        "When", datetime(2024, 2, 2), datetime(2024, 2, 1), datetime(2024, 3, 1), datetime(2024, 3, 1),
        datetime(2025, 1, 1, 9, 30, 20), datetime(2025, 1, 1, 9, 31), None, "Later", "2024-02-01",
        datetime(2023, 2, 1),
    ]
    regrouped = case["fixture"].endswith("-regrouped.xlsx")
    assert sheet.auto_filter.ref == "A1:B11" and sheet.sheet_properties.filterMode
    columns = sheet.auto_filter.filterColumn
    assert len(columns) == 1 and columns[0].colId == 1
    filters = columns[0].filters
    assert filters and bool(filters.blank) == (not regrouped)
    assert filters.filter == ([] if regrouped else ["Later"])
    groups = {(g.dateTimeGrouping, g.year, g.month, g.day, g.hour, g.minute, g.second)
              for g in filters.dateGroupItem}
    assert len(filters.dateGroupItem) == 2 and groups == (
        {("day", 2024, 2, 1, None, None, None), ("year", 2025, None, None, None, None, None)}
        if regrouped else {("month", 2024, 2, None, None, None, None), ("minute", 2025, 1, 1, 9, 30, None)}
    )
    assert [r for r in range(2, 12) if not sheet.row_dimensions[r].hidden] == (
        [3, 6, 7] if regrouped else [2, 3, 6, 8, 9]
    )


def rank_filter(parts, case):
    sheet = candidate_workbook(parts).active
    bottom = case["fixture"] == "ranked-bottom.xlsx"
    assert sheet.sheet_properties.filterMode and sheet.auto_filter.ref == "B2:C10"
    assert [sheet[f"C{i}"].value for i in range(3, 11)] == [80, 70, 90, 70, 25, 5, 10, 10]
    assert [sheet[f"B{i}"].value for i in range(3, 11)] == [f"ITEM{i}" for i in range(3, 11)]
    columns = sheet.auto_filter.filterColumn
    assert len(columns) == 1 and columns[0].colId == 1
    rank = columns[0].top10
    assert rank is not None
    assert (rank.top, rank.percent, rank.val, rank.filterVal) == (
        (False, True, 25, 10) if bottom else (True, False, 2, 80)
    )
    visible = [i for i in range(3, 11) if not sheet.row_dimensions[i].hidden]
    assert visible == ([8, 9, 10] if bottom else [3, 5]), visible


def worksheet_filter(parts, case):
    sheet = candidate_workbook(parts).active
    cleared = case["fixture"] == "filtered-cleared.xlsx"
    hidden = [n for n, row in sheet.row_dimensions.items() if row.hidden]
    assert hidden == ([7, 12] if cleared else [5, 6, 7, 10, 12]), hidden
    assert [sheet[f"E{n}"].value for n in range(4, 11)] == [
        "PASSA", "BYVALUE", "BYLOW", "MANUAL", "PASSB", "BLANK", "BYHIGH"
    ]
    assert sheet["D11"].value == "=SUM(D4:D10)"
    assert candidate_workbook(parts, data_only=True).active["D11"].value == 133
    reserved = [node for node in E.fromstring(parts["xl/workbook.xml"]).iterfind(".//{*}definedName")
                if node.get("name") == "_xlnm._FilterDatabase"]
    if cleared:
        assert not reserved and not sheet.auto_filter.ref and not sheet.sheet_properties.filterMode
        return
    assert sheet.sheet_properties.filterMode and sheet.auto_filter.ref == "B3:E10"
    assert len(reserved) == 1 and reserved[0].text == "'Data'!$B$3:$E$10"
    assert reserved[0].get("localSheetId") == "0" and reserved[0].get("hidden") == "1"
    columns = sheet.auto_filter.filterColumn
    assert [col.colId for col in columns] == [0, 2]
    values, custom = columns[0].filters, columns[1].customFilters
    assert values and values.blank and values.filter == ["East"]
    assert custom and custom._and and [(p.operator, p.val) for p in custom.customFilter] == [
        ("greaterThanOrEqual", "10"), ("lessThan", "30")
    ]


def visibility(parts, case):
    book = candidate_workbook(parts)
    assert book.sheetnames == ["Inputs", "Notes", "Overview", "Internal"]
    assert [sheet.sheet_state for sheet in book] == ["hidden", "visible", "visible", "veryHidden"]
    assert book.active.title == "Notes"
    assert book["Inputs"]["B1"].value == 7 and book["Internal"]["B2"].value == 11
    assert book["Overview"]["B1"].value == "=Inputs!B1+Internal!B2"
    assert list(book.defined_names["SecretInput"].destinations) == [("Internal", "$B$2")]
    assert candidate_workbook(parts, data_only=True)["Overview"]["B1"].value == 18


def scoped_names(parts, case):
    source = openpyxl.load_workbook(folder / case["source"], data_only=True)
    assert source.sheetnames == ["West", "East", "Report"]
    assert all(sheet["B1"].value == -1 for sheet in source) and source["West"]["C1"].value == -1
    book = candidate_workbook(parts)
    assert book.sheetnames == ["East", "West", "Report"]
    east, west, report = book.worksheets
    assert set(book.defined_names) == {"Rates"} and not report.defined_names
    assert set(east.defined_names) == {"Rates"} and set(west.defined_names) == {"Rates", "OffsetValue"}
    for owner, name, target, address in [
        (book, "Rates", "Report", "$A$1:$A$2"),
        (east, "Rates", "East", "$A$2:$A$3"),
        (west, "Rates", "West", "$A$1:$A$2"),
        (west, "OffsetValue", "East", "$A$2"),
    ]:
        assert list(owner.defined_names[name].destinations) == [(target, address)]
    cached = candidate_workbook(parts, data_only=True)
    for sheet, address, value in [(east, "B2", 18), (west, "B1", 5), (report, "B1", 72), (west, "C1", 8)]:
        assert sheet[address].value == ("=OffsetValue+1" if address == "C1" else "=SUM(Rates)")
        assert cached[sheet.title][address].value == value


def print_settings(parts, case):
    book = candidate_workbook(parts)
    sheet = book.worksheets[1]
    assert sheet.title == "O'Brien, FY"
    assert (sheet.print_area or "").endswith("!$C$4:$E$93")
    assert sheet.print_title_rows == "$1:$1" and sheet.print_title_cols == "$A:$A"
    if case["fixture"] == "print-edited.xlsx":
        assert sheet.sheet_format.defaultRowHeight == 18
    else:
        xml = E.fromstring(parts["xl/worksheets/sheet2.xml"])
        assert xml.find("{*}sheetFormatPr") is None
        if case["fixture"] == "print-default-edited.xlsx":
            assert "xl/styles.xml" not in parts
            assert all("s" not in cell.attrib for cell in xml.iter("{*}c"))
        else:
            assert sheet["C4"].font.sz == 12 and sheet["E92"].font.sz == 12
    assert sheet.row_dimensions[5].hidden and sheet.row_dimensions[5].height == 24
    assert sheet.column_dimensions["D"].hidden and sheet.column_dimensions["D"].width == 15
    assert not book.worksheets[0].print_area
    assert sheet["E92"].value == "=A3+D5"
    assert candidate_workbook(parts, data_only=True).worksheets[1]["E92"].value == 7123
    assert [sheet[key].value for key in ("C1", "C3", "C5", "D7", "E93", "C94")] == [
        "REPEAT", "OUTSIDE", "ID002", "HIDDEN_COL", "LAST", "AFTER"
    ]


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


def split_history(parts, case):
    _, axis, state = case["fixture"].removesuffix(".xlsx").split("-")
    target, locations = {
        ("row", "undo"): ("F9", ("B3", "B4", "B5")),
        ("row", "redo"): ("F13", ("B4", "B6", "B8")),
        ("col", "undo"): ("I6", ("C2", "D2", "E2")),
        ("col", "redo"): ("M6", ("D2", "F2", "H2")),
    }[axis, state]
    sheet = candidate_workbook(parts).active
    values = {c.coordinate: c.value for row in sheet for c in row if c.value is not None}
    assert values == {"A1": f"={target}+2", target: 40, **dict(zip(locations, (3, 5, 7)))}
    assert candidate_workbook(parts, data_only=True).active["A1"].value == 42


def fixed_history(parts, case):
    redo = case["fixture"] == "fixed-redo.xlsx"
    expected = ({"A2": 40, "A3": 10, "A4": 60, "B2": 9876, "C1": "=A4+2"} if redo else
                {"A2": 10, "A3": 20, "A4": 40, "A5": 60, "B4": 9876, "C1": "=A5+2"})
    sheet = candidate_workbook(parts).active
    assert {c.coordinate: c.value for row in sheet for c in row if c.value is not None} == expected
    assert candidate_workbook(parts, data_only=True).active["C1"].value == 62


def sorted_history(parts, case):
    redo = case["fixture"] == "sorted-redo.xlsx"
    sheet = candidate_workbook(parts).active
    first = 3 if redo else 2
    total = f"D{first-1}"
    values = {cell.coordinate: cell.value for row in sheet for cell in row if cell.value is not None}
    assert values == {f"B{first}": 333 if redo else 222,
                      f"B{first+1}": 222 if redo else 333,
                      "C3": 9876, total: f"=SUM(B{first}:B{first+1})"}
    assert candidate_workbook(parts, data_only=True).active[total].value == 555


def sheet_layout(parts, case):
    book = candidate_workbook(parts)
    edited = case["fixture"] != "layout-swapped.xlsx"
    shifted = case["fixture"] in ("layout-axis.xlsx", "layout-redo.xlsx", "layout-peer-redo.xlsx")
    source = "Sales FY" if edited else "Source"
    assert book.sheetnames == ([source, "Summary", "Limit"] if edited else ["Summary", source, "Limit"])
    sheet = book[source]
    if case["fixture"].startswith("layout-peer-"):
        assert sheet["C21" if shifted else "B20"].value == 9876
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
    assert list(book.defined_names["SalesArea"].destinations) == [(source, dest)]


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


def trigger(parts, case):
    root = E.fromstring(parts["ppt/slides/slide1.xml"])
    ids = [n.get("id") for n in root.findall(".//{*}cTn")]
    assert None not in ids and len(ids) == len(set(ids))
    shapes = {s.find("{*}spPr/{*}solidFill/{*}srgbClr").get("val"):s.find("{*}nvSpPr/{*}cNvPr").get("id")
              for s in root.findall(".//{*}spTree/{*}sp")}
    red, blue = shapes["EE1122"], shapes["1133EE"]
    main, listener = root.findall(".//{*}cTn[@nodeType='tmRoot']/{*}childTnLst/{*}seq/{*}cTn")
    assert main.get("nodeType") == "mainSeq"
    assert [n.get("spid") for n in main.findall(".//{*}spTgt")] == [blue]
    assert main.find("{*}childTnLst/{*}par/{*}cTn/{*}stCondLst/{*}cond").get("delay") == "indefinite"
    assert listener.get("nodeType") == "interactiveSeq"
    assert listener.get("restart") == "whenNotActive" and listener.get("evtFilter") == "cancelBubble"
    click, = listener.findall("{*}stCondLst/{*}cond")
    assert click.attrib == {"evt":"onClick", "delay":"0"}
    assert click.find("{*}tgtEl/{*}spTgt").get("spid") == blue
    gate, = listener.findall("{*}childTnLst/{*}par/{*}cTn")
    assert gate.find("{*}stCondLst/{*}cond").attrib == {"delay":"0"}
    assert [n.get("spid") for n in gate.findall(".//{*}spTgt")] == [red, red]
    move, scale = gate.findall(".//{*}cTn[@presetClass]")
    assert move.find(".//{*}animMotion").get("path") == "M 0 0 L 0.4 0 E"
    assert scale.find(".//{*}animScale/{*}by").attrib == {"x":"200000","y":"150000"}
    end, = scale.findall("{*}stCondLst/{*}cond")
    assert end.attrib == {"evt":"end","delay":"350"} and end.find("{*}tn").get("val") == move.get("id")


def check_marker(parts):
    deck = E.fromstring(parts["ppt/presentation.xml"])
    size = deck.find("{*}sldSz")
    assert len(deck.find("{*}sldIdLst")) == 2
    marker, = E.fromstring(parts["ppt/slides/slide2.xml"]).findall(".//{*}spTree/{*}sp/{*}spPr")
    assert marker.find("{*}solidFill/{*}srgbClr").get("val") == "11EE22"
    assert marker.find("{*}xfrm/{*}off").attrib == {"x":"0", "y":"0"}
    assert marker.find("{*}xfrm/{*}ext").attrib == {k:size.get(k) for k in ("cx","cy")}
    return float(size.get("cx")),float(size.get("cy"))


def nested_motion(parts, case, root, motion):
    # Use the serialized group boxes to map actual points, independently
    # of the Rust projection (which only composes linear transforms).
    from math import cos, sin, radians, dist
    def pair(element, a="x", b="y"):
        return float(element.get(a)), float(element.get(b))

    def box(transform, child=False):
        off, ext = ("chOff","chExt") if child else ("off","ext")
        return (*pair(transform.find("{*}"+off)), *pair(transform.find("{*}"+ext), "cx","cy"))

    outer, = root.findall(".//{*}spTree/{*}grpSp")
    inner, = outer.findall("{*}grpSp")
    shape, = inner.findall("{*}sp")
    assert shape.find("{*}spPr/{*}solidFill/{*}srgbClr").get("val") == "EE1122"
    shape_id = shape.find("{*}nvSpPr/{*}cNvPr").get("id")
    assert [t.get("spid") for t in root.findall(".//{*}spTgt")] == [shape_id]
    assert not root.findall(".//{*}animScale")
    assert motion.find("{*}cBhvr/{*}cTn").get("dur") == "1200"
    transforms = [g.find("{*}grpSpPr/{*}xfrm") for g in (inner, outer)]
    page = check_marker(parts)

    def on_slide(x,y):
        for t in transforms:
            l,top,w,h = box(t)
            u,v,cw,ch = box(t, True)
            dx,dy = ((x-u)/cw-.5)*w, ((y-v)/ch-.5)*h
            if t.get("flipH") == "1":
                dx = -dx
            if t.get("flipV") == "1":
                dy = -dy
            angle = radians(int(t.get("rot","0"))/60000)
            x = l+w/2+cos(angle)*dx-sin(angle)*dy
            y = top+h/2+sin(angle)*dx+cos(angle)*dy
        return x/page[0], y/page[1]

    l,top,w,h = box(shape.find("{*}spPr/{*}xfrm"))
    cx,cy = l+w/2,top+h/2
    centre = on_slide(cx,cy)
    assert dist(centre,(.2,.5)) < 1e-7
    u,v,cw,ch = box(transforms[0], True)
    if case["fixture"] == "nested_by.pptx":
        start,end = centre,on_slide(cx-.36*cw,cy+.45*ch)
        tags = ["by"]
    else:
        start,end = on_slide(u+.106*cw,v+.39*ch),on_slide(u+.61*cw,v+.90*ch)
        tags = ["from","to"]
    assert [n.tag.split("}")[-1] for n in motion[1:]] == tags
    move,x0,y0,line,x1,y1,stop = motion.get("path").split()
    assert (move,line,stop) == ("M","L","E")
    for p,xy in ((start,(x0,y0)),(end,(x1,y1))):
        assert dist(p,[a+float(b) for a,b in zip(centre,xy)]) < 1e-7
    for node,point in zip(motion[1:],[end] if tags == ["by"] else [start,end]):
        assert pair(node) == tuple(round((a-b)*100000) for a,b in zip(point,centre))


def vectors(parts, case):
    root = E.fromstring(parts["ppt/slides/slide1.xml"])
    motion, = root.findall(".//{*}animMotion")
    assert motion.get("origin") == "layout"
    if case["fixture"] in ("nested_parent.pptx", "nested_by.pptx"):
        return nested_motion(parts,case,root,motion)
    scale, = root.findall(".//{*}animScale")
    assert scale.get("zoomContents") == "1"
    assert scale.find("{*}by").attrib == {"x": "200000", "y": "150000"}
    assert [b.find("{*}cBhvr/{*}cTn").get("dur") for b in (motion, scale)] == ["1200", "1200"]
    assert motion.find(".//{*}spTgt").get("spid") == scale.find(".//{*}spTgt").get("spid")
    if case["fixture"] in ("dependency.pptx", "repeat.pptx", "fraction.pptx", "limited.pptx"):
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
    limits = {"repeat.pptx":("repeatCount","2000"), "fraction.pptx":("repeatCount","1500"),
              "limited.pptx":("repeatDur","1800")}
    if case["fixture"] in limits:
        key, value = limits[case["fixture"]]
        repeated, = [node for node in root.findall(".//{*}cTn")
                     if "repeatCount" in node.attrib or "repeatDur" in node.attrib]
        assert repeated is motion.find("{*}cBhvr/{*}cTn")
        assert {k:v for k,v in repeated.attrib.items() if k.startswith("repeat")} == {key:value}
        shape, = root.findall(".//{*}spTree/{*}sp")
        assert shape.find("{*}spPr/{*}solidFill/{*}srgbClr").get("val") == "EE1122"
        target = shape.find("{*}nvSpPr/{*}cNvPr").get("id")
        assert [n.get("spid") for n in root.findall(".//{*}spTgt")] == [target, target]
        assert [n.get("val") for n in root.findall(".//{*}tn")] == [first.get("id")]
        assert not root.findall(".//{*}animEffect")
    if case["fixture"] in ("playback.pptx", "dependency.pptx", "repeat.pptx", "fraction.pptx", "limited.pptx"):
        assert motion.get("path") == "M 0 0 L 0.4 0 E"
    else:
        projected = {
            "parent_to.pptx": ("M 0.07 0.08 L 0.325 -0.2 E", [("from",7000,8000), ("to",32500,-20000)]),
            "parent_by.pptx": ("M 0 0 L 0.225 0.2 E", [("by",22500,20000)]),
            "motion_conflict.pptx": ("M -0.03 0.04 L 0.325 -0.25 E", [("from",-3000,4000), ("to",32500,-25000)]),
        }
        if case["fixture"] in projected:
            path, points = projected[case["fixture"]]
            assert motion.get("path") == path
            assert [(node.tag.split("}")[-1], node.attrib) for node in motion[1:]] == [
                (tag, {"x":str(x), "y":str(y)}) for tag,x,y in points]
            return
        assert case["fixture"] == "vectors.pptx"
        assert motion.get("path") == "M -0.03 0.04 L 0.125 -0.25 E"
        assert motion.get("rAng") == "-5400000"
        assert motion.get("pathEditMode") == "fixed"
        assert motion.get("ptsTypes") == "Aa"
        assert motion.find("{*}from").attrib == {"x": "-3000", "y": "4000"}
        assert motion.find("{*}to").attrib == {"x": "12500", "y": "-25000"}
        assert motion.find("{*}rCtr").attrib == {"x": "-5000", "y": "50000"}


def transitions(parts, case):
    p = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
    p14 = "{http://schemas.microsoft.com/office/powerpoint/2010/main}"
    mc = "{http://schemas.openxmlformats.org/markup-compatibility/2006}"
    def slide(i):
        return E.fromstring(parts[f"ppt/slides/slide{i}.xml"])
    def flip(root, navigation):
        assert root.find(p+"transition") is None
        alt, = root.findall(mc+"AlternateContent")
        choice, fallback = alt
        assert choice.tag == mc+"Choice" and choice.attrib == {"Requires":"p14"}
        assert fallback.tag == mc+"Fallback"
        default, = fallback
        assert default.tag == p+"transition" and default.attrib == navigation
        fade, = default
        assert fade.tag == p+"fade" and not fade.attrib and not len(fade)
        node, = choice
        assert node.tag == p+"transition"
        return node

    name = case["fixture"].removesuffix(".pptx")
    if name != "transitions":
        if case["fixture"] == "timed_push.pptx":
            timer, = slide(1).findall(p+"transition")
            assert timer.attrib == dict(advClick="0", advTm="4000")
            assert [e.tag for e in timer] == [p+"cut"] and not timer[0].attrib
        else:
            assert slide(1).find(p+"transition") is None
        if name in ("flip_l", "flip_r"):
            node = flip(slide(2), {"spd":"slow"})
            assert node.attrib == {"spd":"slow", p14+"dur":"1600"}
            effect, = node
            assert effect.tag == p14+"flip" and effect.attrib == {"dir":name[-1]}
            return
        if name.endswith(("_u","_d")):
            for index in (1,2):
                transform, = slide(index).findall(".//{*}sp/{*}spPr/{*}xfrm")
                assert transform.find("{*}off").attrib == dict(x="0",y="4686300")
                assert transform.find("{*}ext").attrib == dict(cx="18288000",cy="914400")
        node, = slide(2).findall(p+"transition")
        assert node.attrib == {"spd":"slow", p14+"dur":"1600", mc+"Ignorable":"p14"}
        effect, = node
        if name in ("push", "timed_push"):
            kind, attrs = "push", {"dir":"l"}
        elif name in ("circle", "diamond", "plus", "wedge", "fade", "newsflash", "dissolve", "random"):
            kind, attrs = name, {}
        elif name.startswith("split_"):
            kind, axis, direction = name.split("_")
            attrs = dict(orient=axis,dir=direction)
        else:
            kind, direction = name.split("_")
            if kind == "wheel":
                assert direction in ("1", "2", "3", "4", "8")
                attrs = dict(spokes=direction)
            else:
                directions = {"strips": ("lu", "ru", "ld", "rd"), "zoom": ("in", "out"),
                              **dict.fromkeys(("push", "cover", "pull", "wipe"), ("l", "r", "u", "d")),
                              **dict.fromkeys(("checker", "blinds", "randomBar", "comb"), ("horz", "vert"))}
                assert direction in directions[kind]
                attrs = dict(dir=direction)
        assert effect.tag == p+kind and effect.attrib == attrs
        return
    timer, = slide(1).findall(p+"transition")
    assert timer.attrib == dict(advClick="0", advTm="0") and [n.tag for n in timer] == [p+"cut"]
    expected = [
        ("fade",dict(thruBlk="1")), ("wipe",dict(dir="u")), ("zoom",dict(dir="out")),
        ("flip",dict(dir="r")), ("push",dict(dir="l")), ("dissolve",{}),
        ("cover",dict(dir="rd")), ("pull",dict(dir="d")), ("cut",{}),
        ("blinds",dict(dir="horz")), ("checker",dict(dir="horz")), ("circle",{}),
        ("comb",dict(dir="horz")), ("diamond",{}), ("newsflash",{}), ("plus",{}),
        ("random",{}), ("randomBar",dict(dir="horz")), ("split",dict(orient="vert",dir="in")),
        ("strips",dict(dir="lu")), ("wedge",{}), ("wheel",dict(spokes="8")),
    ]
    for i, (kind, attrs) in enumerate(expected, 2):
        root = slide(i)
        navigation = dict(spd="med",advClick="0",advTm="3900")
        if kind == "flip":
            node = flip(root, navigation)
        else:
            node, = root.findall(p+"transition")
            navigation[mc+"Ignorable"] = "p14"
        assert node.attrib == {**navigation, p14+"dur":"725"}
        effect, = node
        assert effect.tag == (p14 if kind == "flip" else p)+kind and effect.attrib == attrs


def cascade(parts, case):
    root = E.fromstring(parts["ppt/slides/slide1.xml"])
    gates = root.findall(".//{*}cTn[@nodeType='mainSeq']/{*}childTnLst/{*}par/{*}cTn")
    tree = root.find(".//{*}spTree")
    shapes = tree.findall(".//{*}sp")
    grouped = case["fixture"] == "grouped.pptx"
    if grouped:
        check_marker(parts)
    count = 1 if case["fixture"] == "cascade.pptx" else 2
    assert len(gates) == count and len(shapes) == 2 * count
    for tag in ("cTn", "cNvPr"):
        ids = [node.attrib["id"] for node in root.findall(".//{*}" + tag)]
        assert len(ids) == len(set(ids))
    groups = tree.findall("{*}grpSp")
    assert len(groups) == (2 if grouped else 0)
    for i, gate in enumerate(gates):
        pair = shapes[2*i:2*i+2]
        if grouped:
            assert groups[i].findall("{*}sp") == pair
            transform = groups[i].find("{*}grpSpPr/{*}xfrm")
            assert transform.find("{*}off").attrib == dict(x="2743200", y=str(4114800-i*3291840))
            assert transform.find("{*}chOff").attrib == dict(x="2743200", y="4114800")
            for tag in ("ext", "chExt"):
                assert transform.find("{*}"+tag).attrib == dict(cx="12344400", cy="2057400")
        for shape, color, x, y in zip(pair, ("EE1122", "1133EE"), (2743200, 14173200), (4114800, 4629150)):
            assert shape.find(".//{*}srgbClr").get("val") == color
            offset = shape.find(".//{*}off")
            assert int(offset.attrib["x"]) == x
            # Single-precision shape coordinates can lose one EMU on export.
            assert abs(int(offset.attrib["y"]) - (y if grouped else y-i*3291840)) <= 1
        cascade_gate(gate, *(shape.find("{*}nvSpPr/{*}cNvPr") for shape in pair))


def cascade_gate(gate, red, blue):
    assert gate.find("{*}stCondLst/{*}cond").attrib == {"delay": "indefinite"}
    group, = gate.findall("{*}childTnLst/{*}par/{*}cTn")
    effects = group.findall("{*}childTnLst/{*}par/{*}cTn")
    assert [e.get("nodeType") for e in effects] == ["clickEffect", "afterEffect", "afterEffect"]
    for previous, effect, delay in zip(effects, effects[1:], ("350", "250")):
        cond, = effect.findall("{*}stCondLst/{*}cond")
        assert cond.attrib == {"evt": "end", "delay": delay}
        assert cond.find("{*}tn").get("val") == previous.get("id")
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
    if case.get("mutation") == "remove_deletion":
        name = "word/document.xml"
        document = E.fromstring(parts[name])
        paragraph = document.find(".//{*}p")
        paragraph.remove(paragraph.find("{*}del"))
        changed = E.tostring(document)
    elif "edit_workbook" in case:
        name=case["edit_workbook"]
        changed = (embedded_cases.corrupt(parts[name], case["mutation"]) if case["check"] == "embedded"
                   else media_cases.change_source(parts[name]))
    elif "swap_groups" in case:
        name = case["swap_groups"]
        root = E.fromstring(parts[name])
        outer = root.find("{*}cSld/{*}spTree/{*}grpSp")
        inner = outer.find("{*}grpSp")
        a, b = outer.find("{*}grpSpPr"), inner.find("{*}grpSpPr")
        # Swap the complete transforms, retaining the shape tree, pixel data and z order.
        a[0], b[0] = b[0], a[0]
        changed = E.tostring(root)
    elif "swap_effects" in case:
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
    if case["check"] != "fields" and "edit_workbook" not in case:
        E.fromstring(changed)  # Require syntactically valid mutations.
    try:
        verify({**parts, name: changed}, case)
    except AssertionError:
        return {"mutated_part": name, "expected_corruption_detected": True}
    raise AssertionError(f"Undetected corruption: {case['id']}")


def strict_units(parts, case):
    extension = Path(case["fixture"]).suffix
    if extension == ".docx":
        document = Document(candidate_package(parts))
        section, = document.sections
        assert [length.twips for length in (
            section.page_width, section.page_height, section.top_margin, section.right_margin,
            section.bottom_margin, section.left_margin, section.header_distance, section.footer_distance
        )] == [10205, 13890, -1080, 1200, 720, 1080, 480, 360]
        paragraph, = document.paragraphs
        assert paragraph.text == "Strict 修改" and paragraph.runs[0].font.size.pt == 10.5
        fmt = paragraph.paragraph_format
        assert [length.twips for length in (
            fmt.left_indent, fmt.right_indent, fmt.first_line_indent, fmt.space_before,
            fmt.space_after, fmt.line_spacing, fmt.tab_stops[0].position
        )] == [720, -120, -360, 120, 240, 360, 2880]
    elif extension == ".xlsx":
        sheet = candidate_workbook(parts).active
        assert sheet["A1"].value == 11 and sheet["B1"].value == "=A1*3"
        assert candidate_workbook(parts, data_only=True).active["B1"].value == 33
        image, = sheet._images
        anchor = image.anchor
        start = anchor._from
        assert (start.col, start.row, start.colOff, start.rowOff) == (2, 3, 228600, 76200)
        assert (anchor.ext.cx, anchor.ext.cy) == (457200, 304800)
        crop = anchor.pic.blipFill.srcRect
        assert (crop.l, crop.t, crop.r, crop.b) == (12500, 5000, 0, 0)
    else:
        assert extension == ".pptx"
        shape, = Presentation(candidate_package(parts)).slides[0].shapes
        assert (shape.left, shape.top, shape.width, shape.height) == (952500, 476250, 3810000, 952500)
        frame = shape.text_frame
        assert frame.text == "Strict 修改" and frame.paragraphs[0].line_spacing == 1.25
        assert (frame.margin_left, frame.margin_right, frame.margin_top, frame.margin_bottom) == (
            228600, 152400, 19050, 45720)


validators = {"logical_indents": lambda parts, case: writer_logical.check(candidate_package(parts).getvalue()),
              "strict_units": strict_units,
              "extended_properties": lambda parts, case: properties.check(
                  candidate_package(parts), True, Path(case["fixture"]).suffix),
              "sounds": lambda parts, case: transition_sounds.check(parts, True),
              "threads": lambda parts, case: thread_cases.check(parts, Path(case["fixture"]).stem),
              "notes": lambda parts, case: note_cases.check(candidate_workbook(parts), True),
              "writer_citations": lambda parts, case: writer_citations.check_docx(candidate_package(parts).getvalue(), edited=True),
              "writer_columns": lambda parts, case: writer_columns.check_docx(candidate_package(parts).getvalue(), edited=True),
              "writer_anchors": lambda parts, case: writer_anchors.check_docx(candidate_package(parts).getvalue(), edited=True),
              "writer_pictures": lambda parts, case: writer_pictures.check_docx(candidate_package(parts).getvalue(), edited=True),
              "writer_numbering": writer_numbering.check,
              "writer_rows": lambda parts, case: writer_rows.check(candidate_package(parts).getvalue()),
              "vertical_tabs": lambda parts, case: vertical_tabs.check(candidate_package(parts).getvalue()),
              "writer_tabs": lambda parts, case: writer_tabs.check(candidate_package(parts).getvalue(), edited=True),
              "writer_grid": lambda parts, case: writer_grid.check_docx(candidate_package(parts).getvalue(), edited=True),
              "writer_boundaries": lambda parts, case: boundary_cases.check(candidate_package(parts).getvalue(), case["fixture"]),
              "writer_review": lambda parts, case: writer_cases.check(candidate_package(parts).getvalue(), case["fixture"]),
              "spill": lambda parts, case: dynamic_cases.check(candidate_package(parts), case["fixture"]),
              "pivot": lambda parts, case: pivot_cases.check(candidate_package(parts), case["fixture"]),
              "chart_labels": lambda parts, case: label_cases.check(candidate_package(parts), "-edited" in case["fixture"]),
              "embedded": lambda parts, case: embedded_cases.check(candidate_package(parts), "-edited" in case["fixture"]),
              "scatter": lambda parts, case: scatter_cases.check(candidate_package(parts), case["fixture"]),
              "named_order":named_order, "linked_series":linked_series, "media": lambda parts, case: media_cases.check_package(candidate_package(parts), "-edited" in case["fixture"]),
              "paint": lambda parts, case: paint_cases.check_package(candidate_package(parts), "-edited" in case["fixture"]),
              "bands": lambda parts, case: geometry_cases.check_package(candidate_package(parts), "-edited" in case["fixture"], bands=True),
              "geometry": lambda parts, case: geometry_cases.check_package(candidate_package(parts), "-edited" in case["fixture"]),
              **{kind: lambda parts, case: background_cases.CASES[case["check"]].check(candidate_package(parts).getvalue())
                 for kind in background_cases.CASES},
              "local_text": lambda parts, case: local_text_cases.check(candidate_package(parts).getvalue()),
              "pages": page_inheritance, "arrays": lambda parts, case: formula_cases.check_arrays(parts, case, candidate_workbook),
              "formula_errors": lambda parts, case: formula_cases.check_errors(parts, candidate_workbook),
              "functions": lambda parts, case: formula_cases.check_package(parts, case, folder, candidate_workbook), "rich_colors": rich_colors, "drawing_areas": drawing_areas, "color_filter": color_filter, "date_groups": date_groups, "rank_filter": rank_filter, "worksheet_filter": worksheet_filter, "visibility": visibility, "scopes": scoped_names, "print_settings": print_settings, "fixed": fixed_history, "split": split_history, "sorted": sorted_history, "rules": sheet_rules, "layout": sheet_layout, "values": cell_values, "fields": fields, "cascade": cascade, "transitions": transitions, "trigger": trigger, "vectors": vectors, "timeline": timeline, "sections": sections, "revisions": revisions, "formula": formula, "shared_strings": shared_strings, "dates": dates, "chart": chart}
assert len({case["id"] for case in cases}) == len(cases)
assert {case["check"] for case in cases} == validators.keys()
root = manifest.parents[2]
fixtures = Path(__file__).parent / "fixtures"
def revision():
    if not (root / ".git").exists():
        return {"commit": None, "dirty": None}
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=root).strip()
    return {"commit": git("rev-parse", "HEAD").decode("ascii"),
            "dirty": bool(git("status", "--porcelain"))}


report = {
    **revision(),
    "scope": "Generated standard parts and CSV, independent readers and corruption controls",
    "script_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
    "os": platform.platform(),
    "manifest_sha256": hashlib.sha256(manifest.read_bytes()).hexdigest(),
    "formulas_sha256": hashlib.sha256(formula_cases.catalog.read_bytes()).hexdigest(),
    "citations_validator_sha256": writer_cases.digest(Path(writer_citations.__file__)),
    "columns_validator_sha256": writer_cases.digest(Path(writer_columns.__file__)),
    "anchors_validator_sha256": writer_cases.digest(Path(writer_anchors.__file__)),
    "pictures_validator_sha256": writer_cases.digest(Path(writer_pictures.__file__)),
    "grid_validator_sha256": writer_cases.digest(Path(writer_grid.__file__)),
    "properties_validator_sha256": writer_cases.digest(Path(properties.__file__)),
    "logical_validator_sha256": writer_cases.digest(Path(writer_logical.__file__)),
    "rows_validator_sha256": writer_cases.digest(Path(writer_rows.__file__)),
    "vertical_validator_sha256": writer_cases.digest(Path(vertical_tabs.__file__)),
    "tabs_validator_sha256": writer_cases.digest(Path(writer_tabs.__file__)),
    "numbering_validator_sha256": writer_cases.digest(Path(writer_numbering.__file__)),
    "boundaries_validator_sha256": writer_cases.digest(Path(boundary_cases.__file__)),
    "writer_validator_sha256": writer_cases.digest(Path(writer_cases.__file__)),
    "writer_inspector_sha256": writer_cases.digest(writer_cases.INSPECTOR),
    "background_validator_sha256": hashlib.sha256(Path(background_cases.__file__).read_bytes()).hexdigest(),
    "local_text_validator_sha256": hashlib.sha256(Path(local_text_cases.__file__).read_bytes()).hexdigest(),
    "spill_validator_sha256": hashlib.sha256(Path(dynamic_cases.__file__).read_bytes()).hexdigest(),
    "pivot_validator_sha256": hashlib.sha256(Path(pivot_cases.__file__).read_bytes()).hexdigest(),
    "sounds_validator_sha256": writer_cases.digest(Path(transition_sounds.__file__)),
    "threads_validator_sha256": writer_cases.digest(Path(thread_cases.__file__)),
    "notes_validator_sha256": writer_cases.digest(Path(note_cases.__file__)),
    "series_validator_sha256": hashlib.sha256(Path(series_cases.__file__).read_bytes()).hexdigest(),
    "labels_validator_sha256": hashlib.sha256(Path(label_cases.__file__).read_bytes()).hexdigest(),
    "embedded_validator_sha256": hashlib.sha256(Path(embedded_cases.__file__).read_bytes()).hexdigest(),
    "scatter_validator_sha256": hashlib.sha256(Path(scatter_cases.__file__).read_bytes()).hexdigest(),
    "media_validator_sha256": media_cases.sha(Path(media_cases.__file__)),
    "paint_validator_sha256": paint_cases.sha(Path(paint_cases.__file__)),
    "geometry_validator_sha256": geometry_cases.sha(Path(geometry_cases.__file__)),
    "formula_validator_sha256": hashlib.sha256(Path(formula_cases.__file__).read_bytes()).hexdigest(),
    "readers": {"python": sys.version.split()[0], "openpyxl": openpyxl.__version__,
                "python-pptx": sys.modules["pptx"].__version__},
    "result": "incomplete",
    "cases": []
}


def save_report():
    output.write_text(json.dumps(report, indent=2), encoding="utf-8")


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
    assert run.font.name is None and run.font.bold
    assert title._element.find("{*}txBody/{*}p/{*}pPr/{*}defRPr/{*}latin").get("typeface") == "+mj-lt"
    assert run._r.find("{*}rPr/{*}solidFill/{*}schemeClr").get("val") == "accent1"
    theme, = [r.target_part for r in slide.slide_layout.slide_master.part.rels.values() if r.reltype.endswith("/theme")]
    colors = E.fromstring(theme.blob)
    assert colors.find(".//{*}majorFont/{*}latin").get("typeface") == "Georgia"
    assert colors.find(".//{*}accent1/{*}srgbClr").get("val") == "336699"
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
        source = entry.get("source")
        if source and source != "generated":
            base = fixtures if source.startswith(("external-", "strict-", "strict.")) else folder
            entry["source_sha256"] = hashlib.sha256((base / source).read_bytes()).hexdigest()
        entry.update(verify() or {}, result="passed")
    except Exception:
        entry.update(result="failed", reason=traceback.format_exc())
        report["result"] = "failed"
    entry["elapsed_ms"] = round((time.perf_counter() - start) * 1000, 3)
    save_report()


output = folder / "evidence.json"
extra = [
    ("openpyxl", "imported-standard.xlsx", read_workbook),
    ("python-pptx", "imported-standard.pptx", read_presentation),
]
if args.browser_pages:
    output = folder / "browser-pages.json"
    prefix = f"pages-{args.browser_pages}"
    source = prefix + ".pptx"
    report.update(scope="Browser PPTX export before and after UI edits", source=source)
    cases = [case for case in cases if case["check"] == "pages" and case["source"] == source]
    extra = []
    save_report()
    assert {c["fixture"] for c in cases} == {prefix + "-saved.pptx", prefix + "-edited.pptx"}
    assert (folder/source).read_bytes() == (fixtures/source).read_bytes()

save_report()
for case in cases:
    entry = {field: case[field] for field in ("id", "fixture", "check", "source", "operation", "module")}
    record(entry, lambda case=case: check(case))

for reader, fixture, verify in extra:
    record({"id": reader, "fixture": fixture, "check": "reader"}, verify)

failed = [entry["id"] for entry in report["cases"] if entry["result"] == "failed"]
if failed:
    raise SystemExit(f"Failed checks: {', '.join(failed)}. See {output}")
report["result"] = "passed"
save_report()
print(f"Verified {len(cases)} cases with negative controls and {len(extra)} additional reader checks")
