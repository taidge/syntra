"""Check the complete DOCX, XLSX and PPTX fixture and export inventories."""
import argparse
import hashlib
import json
import subprocess
import sys
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile, ZipInfo

from lxml import etree as ET

if __package__:
    from . import links, measures, properties
else:
    import links, measures, properties

HERE = Path(__file__).resolve().parent
if not __package__:
    sys.path.insert(0, str(HERE.parent))
import browser_inputs
FIXTURES = HERE.parents[2]/"crates/export/tests/fixtures"
HASHES = {
    "ecma-1.zip": "9d0bcad9cf06054785b03762fcfadbf6bab7e54a5f9d69434e34b7fd464d4129",
    "ecma-4.zip": "bd25da1109f73762356596918bf5ff8b74a1331642dba5f1c1d1dfc6bed34ecd",
    "xml.xsd": "61960fb3131e38022caad5360e2f33a3382578ab3c80cd58bd74320ede61b20c",
}
MAIN = {"docx":"word/document.xml", "pptx":"ppt/presentation.xml", "xlsx":"xl/workbook.xml"}
TARGETS = ("Office2016", "Office2019", "Office2021", "Microsoft365")
STRICT = {"strict." + ext for ext in MAIN} | measures.SOURCES | {"strict-logical.docx"}
MIXED = {f"grouped-{year}{suffix}.xlsx" for year in (1900, 1904) for suffix in ("", "-edited")}
SHEET = "xl/worksheets/sheet1.xml"
XML = "{http://www.w3.org/2001/XMLSchema}"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def standards(folder):
    folder.mkdir(parents=True, exist_ok=True)
    for name, checksum in HASHES.items():
        path = folder/name
        if not path.exists():
            url = ("https://www.w3.org/2001/xml.xsd" if name == "xml.xsd" else
                   "https://ecma-international.org/wp-content/uploads/ECMA-376-"+name[5]+"_5th_edition_december_2016.zip")
            subprocess.run(["curl", "-fsSL", "--max-time", "180", "--retry", "2", "-o", path, url], check=True)
        assert digest(path) == checksum, f"Unexpected standards archive: {path}"


def load_schemas(folder, work, kind):
    strict = kind == "Strict"
    with ZipFile(folder/("ecma-1.zip" if strict else "ecma-4.zip")) as archive:
        raw = archive.read(f"OfficeOpenXML-XMLSchema-{kind}.zip")
    base = work/kind
    base.mkdir()
    with ZipFile(BytesIO(raw)) as schemas:
        for name in schemas.namelist():
            if name.endswith(".xsd") and Path(name).name == name:
                (base/name).write_bytes(schemas.read(name))
    parser = ET.XMLParser(no_network=True, resolve_entities=False)
    # The XML namespace import has no location. The 2016 Strict WML
    # schema also defaults three xs:boolean attributes to the token "off".
    # Bind the import and normalize only those defaults, never input XML.
    (base/"xml.xsd").write_bytes((folder/"xml.xsd").read_bytes())
    for file in ("wml.xsd","shared-math.xsd"):
        tree = ET.parse(str(base/file), parser)
        tree.find(XML+'import[@namespace="http://www.w3.org/XML/1998/namespace"]').set("schemaLocation","xml.xsd")
        if strict and file == "wml.xsd":
            defaults = tree.findall(".//"+XML+'attribute[@default="off"]')
            assert {a.get("name") for a in defaults} == {"beforeAutospacing","afterAutospacing","nlCheck"}
            for attr in defaults:
                assert attr.get("type") == "s:ST_OnOff"
                attr.set("default","false")
        tree.write(str(base/file))
    names = ("sml", "wml", "pml", "dml-main", "dml-spreadsheetDrawing") if strict else ("sml", "wml")
    return {name: ET.XMLSchema(ET.parse(str(base/(name+".xsd")), parser))
            for name in (*names, "shared-documentPropertiesExtended")}


def strict_parts(file, schemas):
    base = "http://purl.oclc.org/ooxml/"
    namespaces = {base + ns: schema for ns, schema in (
        ("wordprocessingml/main", "wml"), ("spreadsheetml/main", "sml"),
        ("presentationml/main", "pml"), ("drawingml/main", "dml-main"),
        ("drawingml/spreadsheetDrawing", "dml-spreadsheetDrawing"),
        ("officeDocument/extendedProperties", "shared-documentPropertiesExtended"),
    )}
    parts = []
    with ZipFile(file) as package:
        for name in package.namelist():
            if name == "[Content_Types].xml" or not name.endswith(".xml"):
                continue
            root = ET.fromstring(package.read(name))
            ns = ET.QName(root).namespace
            assert ns in namespaces, (name, ns)
            schemas[namespaces[ns]].assertValid(root)
            parts.append(name)
    assert MAIN[file.suffix[1:]] in parts
    return parts


def check_edit(file, changed):
    ext = file.suffix[1:]
    with ZipFile(file) as package:
        root = ET.fromstring(package.read(SHEET if ext == "xlsx" else
                                         "ppt/slides/slide1.xml" if ext == "pptx" else MAIN[ext]))
    if file.name.startswith("strict-logical"):
        assert [t.text for t in root.findall(".//{*}t")] == [
            "BaseL", "BaseR", "LeadL", "LeadREdit" if changed else "LeadR", "TailR", "TailL", "Zero", "First"]
        return
    if ext == "xlsx":
        cells = {c.get("r"): c for c in root.findall(".//{*}c")}
        assert cells["A1"].findtext("{*}v") == ("11" if changed else "7")
        assert cells["B1"].findtext("{*}f") == "A1*3"
        assert cells["B1"].findtext("{*}v") == ("33" if changed else "21")
    else:
        run, = root.findall(".//{*}r")
        assert run.findtext("{*}t") == ("Strict 修改" if changed else "Strict 原文")
        props = run.find("{*}rPr")
        if ext == "docx":
            assert props.find("{*}b") is not None
        else:
            assert props.get("b") == "1"


def corrupt(source, path, part, transform):
    with ZipFile(source) as original, ZipFile(path, "w") as copy:
        assert part in original.namelist()
        for entry in original.infolist():
            data = original.read(entry)
            if entry.filename == part:
                root = ET.fromstring(data)
                transform(root)
                data = ET.tostring(root, encoding="utf-8")
            copy.writestr(entry, data)


def move_last(element):
    element.getparent().append(element)


def remove(element):
    element.getparent().remove(element)


def bad_statistic(node):
    if ET.QName(node).localname == "vector":
        node.set("size", "NaN")
    else:
        node.text = "NaN"


def bad_conformance(node):
    node.set(next(k for k in node.attrib if k.endswith("conformance")), "broken")


def overflowing_note_start(node):
    node.set(next(k for k in node.attrib if k.endswith("}val")), "65536")


def broken_link(node):
    node.set(next(k for k in node.attrib if k.endswith(("}id","}embed"))), "absent")


def percent_coordinate(node):
    node.set("x", "15.5%")


def negative_axis(node):
    node.set("val", "-2113994440")


def obsolete_pivot_list(node):
    parts = ET.SubElement(node, node.tag.replace("worksheet", "pivotTableParts"), count="1")
    item = ET.SubElement(parts, node.tag.replace("worksheet", "pivotTablePart"))
    item.set("{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id", "pt")


# Negative package -> source, part, selector, change. Broken references are
# schema-valid XML and must be detected by a separate semantic constraint.
CONTROLS = {
    **{"strict-invalid-statistic."+ext: ("strict."+ext, "metadata/properties.xml", selector, bad_statistic)
       for ext, selector in (("docx","{*}Pages"), ("xlsx","{*}TitlesOfParts/{*}vector"), ("pptx","{*}Slides"))},
    "missing-table-properties.docx": ("writer-grid.docx", MAIN["docx"], ".//{*}tc/{*}tbl/{*}tblPr", remove),
    "overflowing-note-start.docx": ("citations-edited.docx", MAIN["docx"], ".//{*}endnotePr/{*}numStart", overflowing_note_start),
    "misplaced-note-font.docx": ("citations-edited.docx", "word/footnotes.xml", ".//{*}rPr/{*}rFonts", move_last),
    "misplaced-shading.docx": ("render-audit.docx", MAIN["docx"], ".//{*}tcPr/{*}shd", move_last),
    "negative-axis.pptx": ("schemes.pptx", "ppt/charts/chart1.xml", ".//{*}barChart/{*}axId", negative_axis),
    "notes-size.pptx": ("reused-large-background.pptx", MAIN["pptx"], "{*}notesSz", remove),
    "picture-frame.pptx": ("external-slide-order.pptx", "ppt/slides/slide1.xml", ".//{*}pic/{*}nvPicPr", remove),
    "missing-cache.xlsx": ("external-rich.xlsx", "xl/pivotTables/_rels/pivotTable1.xml.rels", "{*}Relationship", remove),
    "pivot-list.xlsx": ("external-shared-rich.xlsx", "xl/worksheets/sheet2.xml", ".", obsolete_pivot_list),
    "chart-title.xlsx": ("linked-series.xlsx", "xl/charts/chart1.xml", ".//{*}rich/{*}bodyPr", remove),
    "master-map.pptx": ("external-rich.pptx", "ppt/slideMasters/slideMaster1.xml", "{*}clrMap", remove),
    "notes-body.pptx": ("external-rich.pptx", "ppt/notesSlides/notesSlide1.xml", ".//{*}txBody/{*}bodyPr", remove),
    "frame-properties.pptx": ("external-rich.pptx", "ppt/slides/slide1.xml", ".//{*}nvGraphicFramePr/{*}cNvGraphicFramePr", remove),
    "leading-tree.pptx": ("external-rich-reordered.pptx", "ppt/slides/slide2.xml", ".//{*}spTree/{*}nvGrpSpPr", remove),
    "motion-percent.pptx": ("motion-offsets.pptx", "ppt/slides/slide1.xml", ".//{*}animMotion/{*}by", percent_coordinate),
    "motion-end.pptx": ("motion-parent.pptx", "ppt/slides/slide1.xml", ".//{*}animMotion/{*}to", percent_coordinate),
    "paragraph.docx": ("strict-edited.docx", MAIN["docx"], ".//{*}pPr/{*}spacing", move_last),
    "margins.docx": ("grid-edited.docx", MAIN["docx"], ".//{*}tcPr/{*}tcMar", move_last),
    "font.xlsx": ("imported-standard.xlsx", "xl/styles.xml", ".//{*}fonts/{*}font/{*}b", move_last),
    "font-face.pptx": ("vectors.pptx", "ppt/theme/theme1.xml", ".//{*}majorFont/{*}ea", remove),
    "style-count.pptx": ("vectors.pptx", "ppt/theme/theme1.xml", ".//{*}lnStyleLst/{*}ln", remove),
    "bad-link.docx": ("pictures-edited.docx", MAIN["docx"], ".//{*}blip", broken_link),
    "bad-link.xlsx": ("strict.xlsx", MAIN["xlsx"], ".//{*}sheet", broken_link),
    "bad-link.pptx": ("strict.pptx", MAIN["pptx"], ".//{*}sldId", broken_link),
    **{"strict-invalid."+ext: ("strict."+ext,part,".",bad_conformance) for ext,part in MAIN.items()},
}


def controls(files, work):
    paths = []
    for name, (source, part, selector, action) in CONTROLS.items():
        target = work/name
        corrupt(files[source], target, part, lambda root: action(root.find(selector)))
        paths.append(target)
    return paths


def check_control(row, errors):
    source, part, _, action = CONTROLS[row["name"]]
    assert len(errors) == 1, row
    error, = errors
    assert row["strict"] == source.startswith("strict.")
    if row["name"] == "missing-cache.xlsx":
        assert error["part"] == "/xl/pivotTables/pivotTable1.xml", row
        assert error["id"] == "Pkg_RequiredPartDoNotExist" and "pivotCacheDefinition" in error["description"], row
        return
    assert error["part"] == "/"+part and error["location"], row
    if action in (percent_coordinate, negative_axis, bad_conformance):
        value = {percent_coordinate:"15.5%", negative_axis:"-2113994440", bad_conformance:"broken"}[action]
        assert error["id"] == "Sch_AttributeValueDataTypeDetailed" and value in error["description"], row
    if action == overflowing_note_start:
        assert error["id"] == "Sch_AttributeValueDataTypeDetailed" and "65536" in error["description"], row
        assert error["location"].endswith("/w:endnotePr[1]/w:numStart[1]"), row
    if action == bad_statistic:
        attribute = source.endswith(".xlsx")
        location = {"strict.docx":"ep:Pages", "strict.xlsx":"ep:TitlesOfParts[1]/vt:vector", "strict.pptx":"ep:Slides"}[source]
        assert error["location"] == "/ep:Properties[1]/" + location + "[1]" and "NaN" in error["description"]
        assert error["id"] == ("Sch_AttributeValueDataTypeDetailed" if attribute else "Sch_ElementValueDataTypeDetailed")
    if action == broken_link:
        assert error["type"] == "Semantic" and error["id"] == "Sem_InvalidRelationshipId", row
    else:
        assert error["type"] == "Schema", row


def reversed_filters(file, schema=None):
    # dotnet/Open-XML-SDK#2128. Require the complete worksheet to validate
    # independently. No other SDK error or location is covered by this check.
    with ZipFile(file) as package:
        root = ET.fromstring(package.read(SHEET))
    if schema is not None:
        schema.assertValid(root)
    criteria, = root.findall(".//{*}filters")
    assert [ET.QName(c).localname for c in criteria] == ["filter","dateGroupItem","dateGroupItem"]
    criteria.append(criteria[0])
    if schema is not None:
        assert not schema.validate(root), "Reversed filter order was accepted"
    # Fix ZIP metadata so the aggregation step can regenerate the negative input.
    data = BytesIO()
    with ZipFile(file) as package, ZipFile(data, "w") as out:
        for name in package.namelist():
            entry = ZipInfo(name)
            entry.create_system = 0
            out.writestr(entry, ET.tostring(root) if name == SHEET else package.read(name))
    return data.getvalue()


def check_difference(errors, element="dateGroupItem"):
    assert isinstance(errors, list) and len(errors) == 1, (element, errors)
    error = errors[0]
    assert error["id"] == "Sch_UnexpectedElementContentExpectingComplex"
    assert error["part"] == "/"+SHEET
    assert error["location"] == "/x:worksheet[1]/x:autoFilter[1]/x:filterColumn[1]/x:filters[1]"
    assert error["description"].endswith(f"/main:{element}'.")


def filter_inputs(folder, files):
    # Original, exported and independently repacked copies must each be checked.
    for name in sorted(MIXED):
        yield files[name]
        if (folder/"repacked"/name).is_file():
            yield folder/"repacked"/name


def check_filter_comparison(folder, files, rows):
    expected = [(f.name, digest(f), False) for f in filter_inputs(folder, files)]
    for name in sorted(MIXED):
        invalid = hashlib.sha256(reversed_filters(files[name])).hexdigest()
        expected.append(("reversed-"+name, invalid, True))
    assert len(rows) == len(expected) == 10
    for row, (name, sha, reversed_order) in zip(rows, expected, strict=True):
        assert row["name"] == name and row["sha256"] == sha, name
        assert row["sdk"] == "3.5.102.0" and not row["strict"], name
        assert row["checks"].keys() == set(TARGETS), name
        for errors in row["checks"].values():
            if reversed_order:
                check_difference(errors, "filter")
            else:
                assert errors == [], (name, errors)


def check_edits(folder, files, transitional=None):
    expected = {}
    for name in sorted(STRICT):
        source = files[name]
        edited = folder / (source.stem+"-edited"+source.suffix)
        check_edit(source, False)
        check_edit(edited, True)
        if name.startswith("strict."):
            properties.check(source, False, source.suffix)
            properties.check(edited, True, edited.suffix, transitional)
        if name in measures.SOURCES:
            expected[name] = measures.check(source, edited)
    return expected


def check_sdk(row, expected=None, *, control=False):
    # A print probe can have the same basename as a deliberately damaged
    # fixture. Only the schema suite knows which inputs it corrupted.
    assert row["sdk"] == "3.5.1.0" and row["checks"].keys() == set(TARGETS), row
    differences = []
    for version, errors in row["checks"].items():
        assert isinstance(errors, list)
        if control:
            check_control(row, errors)
        elif expected is not None and row["name"] in expected:
            # The pinned SDK rejects only these exact fields on the Strict originals.
            # An added, missing or changed error requires a fresh comparison.
            wanted = expected[row["name"]]
            assert len(errors) == len(wanted) and all(e in errors for e in wanted), (row["name"], version, errors)
            differences.append(version)
        elif errors:
            assert row["name"] in MIXED, (row["name"], version, errors)
            check_difference(errors)
            differences.append(version)
    return differences


STYLE_PARTS = ("word/document.xml", "word/styles.xml")
STYLE_PATHS = {"/w:styles[1]/w:style[1]/w:tcPr[1]",
               "/w:styles[1]/w:style[2]/w:tblStylePr[1]/w:tcPr[1]"}


def style_source(work, schema):
    file = work/"rotated-text.docx"
    file.write_bytes(browser_inputs.generated_docx(file.stem))
    links.inspect(file)
    with ZipFile(file) as package:
        for part in STYLE_PARTS:
            root = ET.fromstring(package.read(part))
            schema.assertValid(root)
    # Both the base and conditional style must actually be type checked.
    base, first = root.findall(".//{*}tcPr/{*}textDirection")
    for node in (base, first):
        attr, = node.attrib
        value = node.get(attr)
        node.set(attr, "invalid")
        assert not schema.validate(root)
        node.set(attr, value)
    return file


def check_style_source(row):
    assert row["name"] == "rotated-text.docx" and not row["strict"]
    assert row["sha256"] == hashlib.sha256(browser_inputs.generated_docx("rotated-text")).hexdigest()
    assert row["sdk"] == "3.5.1.0" and row["checks"].keys() == set(TARGETS)
    assert row["xsd_parts"] == list(STYLE_PARTS) and row["result"] == "xsd_valid_sdk_difference"
    for errors in row["checks"].values():
        assert len(errors) == 2 and {e["location"] for e in errors} == STYLE_PATHS
        for error in errors:
            assert error["part"] == "/word/styles.xml" and error["type"] == "Schema"
            assert error["id"] == "Sch_InvalidElementContentExpectingComplex"
            # The SDK varies the suggested alternative child between runs.
            assert error["description"].startswith(
                "The element has invalid child element 'http://schemas.openxmlformats.org/wordprocessingml/2006/main:textDirection'.")


def inventory():
    return {name: digest(HERE/name) for name in ("Schema.csproj","Program.cs","verify.py","links.py","measures.py","properties.py","exports.txt","inputs.txt")}


def packages(folder):
    inputs = (HERE / "inputs.txt").read_text().splitlines()
    exports = (HERE / "exports.txt").read_text().splitlines()
    assert inputs == sorted(p.name for p in FIXTURES.iterdir() if p.suffix[1:].lower() in MAIN)
    assert STRICT <= set(inputs)
    files = {name: FIXTURES / name for name in inputs}
    # Compare the independent inventory with every package from the same Rust run.
    # The print producer stages print-settings.xlsx under its shorter test name.
    rust = json.loads((folder/"rust-tests.json").read_bytes())
    assert rust["result"] == "passed"
    produced = set()
    for name, row in rust["outputs"].items():
        if Path(name).suffix[1:].lower() not in MAIN:
            continue
        assert Path(name).name == name and digest(folder/name) == row["sha256"], name
        original = "print-settings.xlsx" if name == "print.xlsx" else name
        if original in files:
            assert digest(files[original]) == row["sha256"], name
        else:
            produced.add(name)
    assert exports == sorted(produced), ("SDK inventory mismatch", produced ^ set(exports))
    files.update({name: folder / name for name in exports})
    assert len(files) == len(inputs) + len(exports) and MIXED <= files.keys()
    assert not files.keys() & CONTROLS.keys()
    return files, sorted(set(inputs) - STRICT), len(exports)


def pattern_presets(files):
    """Count complete background declarations, excluding omission controls."""
    def read(path):
        found = []
        with ZipFile(path) as package:
            for part in package.namelist():
                if not part.startswith(("ppt/slides/", "ppt/slideLayouts/", "ppt/slideMasters/")) or not part.endswith(".xml"):
                    continue
                root = ET.fromstring(package.read(part))
                tile = root.find("{*}cSld/{*}bg/{*}bgPr/{*}pattFill")
                if tile is not None and tile.get("prst") and all(
                    tile.find("{*}"+tag) is not None for tag in ("fgClr", "bgClr")
                ):
                    found.append(tile.get("prst"))
        assert len(set(found)) == len(found) == 54, path
        return sorted(found)
    source = read(files["patterns.pptx"])
    assert source == read(files["patterns-edited.pptx"])
    return source


def check_repacked(folder, variants, originals):
    files = folder/"repacked"
    names = (HERE/"inputs.txt").read_text().splitlines()
    assert [v["name"] for v in variants] == sorted(p.name for p in files.iterdir()) == names
    result = {}
    for variant in variants:
        name = variant["name"]
        src = originals[name]
        assert variant["sha256"] == digest(files/name) != src["sha256"], name
        assert variant["strict"] == src["strict"] and variant["sdk"] == src["sdk"]
        # Only the relocated part URI and rewritten namespace prefixes change.
        expected = {v: [links.moved_error(e) for e in errors]
                    for v, errors in src["checks"].items()}
        assert variant["checks"] == expected, (name, variant["checks"])
        result[name] = dict(source_sha256=src["sha256"], sha256=variant["sha256"],
                            **links.compare_repacked(FIXTURES/name, files/name))
    return result


def evidence(folder, report):
    """Rebind SDK results to the exact input and export inventories."""
    assert report["scripts"] == inventory() and report["standards"] == HASHES
    files, transitional, exports = packages(folder)
    assert report["pattern_presets"] == pattern_presets(files), "Incomplete pattern evidence"
    assert report["links"] == links.check(files), "Cross-part evidence changed"
    assert report["exports"] == exports and report["transitional_sources"] == len(transitional)
    assert report["strict_sources"] == len(STRICT) and set(report["strict_parts"]) == STRICT
    rows = {r["name"]:r for r in report["packages"]}
    assert len(rows) == len(report["packages"])
    assert rows.keys() == files.keys() | CONTROLS.keys()
    assert report["controls"] == len(CONTROLS) + len(MIXED) + len(measures.INVALID) + len(STYLE_PATHS)
    assert report["unit_controls"] == measures.controls(files)
    expected = check_edits(folder, files)
    style = report["rotated_text_source"]
    check_style_source(style)
    differences = {target: [style["name"]] for target in TARGETS}
    for name, row in rows.items():
        versions = check_sdk(row, expected, control=name in CONTROLS)
        if name in CONTROLS:
            assert row["result"] == "corruption_detected"
            continue
        assert row["strict"] == (name in STRICT)
        assert row["sha256"] == digest(files[name]), name
        if name in STRICT:
            with ZipFile(files[name]) as package:
                parts = [n for n in package.namelist() if n.endswith(".xml") and n != "[Content_Types].xml"]
                assert report["strict_parts"][name] == parts
        if name in MIXED:
            assert row["control"] == "reversed_filter_order_detected"
        assert row["result"] == ("xsd_valid_sdk_difference" if versions else "passed")
        for version in versions:
            differences[version].append(name)
    assert report["result"] == ("sdk_difference" if any(differences.values()) else "passed")
    repacked = check_repacked(folder, report["repacked"], rows)
    check_filter_comparison(folder, files, report["filter_comparison"])
    assert report["repacked_controls"] == links.repacked_controls(FIXTURES, folder/"repacked")
    return dict(result=report["result"], rotated_text_source=style, pattern_presets=report["pattern_presets"], exports=report["exports"], strict_sources=len(STRICT), repacked=repacked,
                repacked_controls=report["repacked_controls"], filter_comparison=report["filter_comparison"],
                transitional_sources=[rows[name] for name in transitional],
                controls=report["controls"], unit_controls=report["unit_controls"], differences=differences, links=report["links"])


def sdk(dotnet, work, inputs, *, filter_comparison=False):
    assert all(p.is_file() for p in inputs)
    build = work/("filter-build" if filter_comparison else "build")
    subprocess.run([dotnet, "build", HERE, "-c", "Release", "--artifacts-path", build,
                    f"-p:FilterComparison={str(filter_comparison).lower()}",
                    "--source", "https://api.nuget.org/v3/index.json"], check=True)
    # A deep Windows workspace can exceed the command-line limit with 200+ paths.
    paths = "".join(str(file) + "\n" for file in inputs)
    results = subprocess.check_output([dotnet, build/"bin/Schema/release/Schema.dll"], input=paths.encode("utf8"))
    rows = [json.loads(line) for line in results.splitlines()]
    assert len(rows) == len(inputs)
    for file, row in zip(inputs, rows):
        assert row["name"] == file.name and row["sha256"] == digest(file)
    return rows


def semantic_controls(folder, work):
    """Schema-valid packages can still move a picture, change a link or lose a cell reference."""
    import openpyxl
    registry = json.loads((HERE.parent/"capabilities.json").read_text(encoding="utf8"))
    readers = json.loads((folder/"evidence.json").read_text(encoding="utf8"))
    assert readers["result"] == "passed" and readers["manifest_sha256"] == digest(HERE.parent/"capabilities.json")
    for key in ("DOCX.NOTES.FOOT_LINK", "DOCX.NOTES.IMAGE.SCOPE", "XLSX.DRAWING_AREA.ANCHOR", "XLSX.FUNCTIONS.1900.REFERENCE", "XLSX.FUNCTIONS.1904.REFERENCE"):
        case, = [c for c in registry if c["id"] == key]
        observed, = [c for c in readers["cases"] if c["id"] == key]
        source = folder/case["fixture"]
        part, before, after = case["mutation"]
        assert observed["result"] == "passed" and observed["expected_corruption_detected"] is True
        assert observed["sha256"] == digest(source) and observed["mutated_part"] == part
        target = work/(key+source.suffix)
        with ZipFile(source) as package, ZipFile(target, "w") as copy:
            for entry in package.infolist():
                data = package.read(entry)
                if entry.filename == part:
                    assert data.count(before.encode()) == 1
                    data = data.replace(before.encode(), after.encode())
                copy.writestr(entry, data)
        if case["check"] == "writer_citations":
            hyperlink = key == "DOCX.NOTES.FOOT_LINK"
            suffix = "/hyperlink" if hyperlink else "/image"
            with ZipFile(target) as package:
                link, = [rel for rel in ET.fromstring(package.read(part)) if rel.get("Type").endswith(suffix)]
                assert link.get("Target") == ("https://example.org/endnote" if hyperlink else "media/image1.png")
            # A valid internal reference can still point at the wrong picture.
            if not hyperlink:
                images = links.inspect(target)["note_images"]
                assert images["word/footnotes.xml"] == images["word/endnotes.xml"]
            yield target, dict(case=key, source_sha256=observed["sha256"], changed_target=link.get("Target"))
            continue
        sheet = openpyxl.load_workbook(target).active
        if case["check"] == "drawing_areas":
            anchor, = [pic.anchor._from for pic in sheet._images if pic.anchor._from.col == 9]
            assert anchor.row == 41
            effect = dict(original_row=43, changed_row=anchor.row+1)
        else:
            assert sheet["D2"].value == "=SUM($A3:A$6)"
            cached = openpyxl.load_workbook(target, data_only=True).active["D2"].value
            # SUM of a range excludes booleans, text and blanks.
            total = sum(cell.value for cell, in sheet["A3:A6"] if cell.data_type == "n" and cell.value is not None)
            assert (cached, total) == (12, 8)
            effect = dict(cached=cached, changed_sum=total)
        yield target, dict(case=key, source_sha256=observed["sha256"], **effect)


def browser_packages(reports, expected):
    originals = {digest(file) for file in FIXTURES.glob("*.*x")}
    packages = [(name, project, label, data)
                for label, project, _, files in reports for name, data in files.items()
                if Path(name).suffix[1:] in MAIN and hashlib.sha256(data).hexdigest() not in originals]
    check_downloads(packages, expected)
    return packages


def check_downloads(packages, expected):
    from collections import Counter

    assert {project for _, project, _, _ in packages} == expected.keys()
    for project, required in expected.items():
        actual = Counter(name for name, browser, _, _ in packages if browser == project)
        assert actual == required, (project, "missing", required-actual, "unexpected", actual-required)


def download_controls(packages, expected):
    # Keep totals and both browsers identical. Counting extensions or comparing
    # one browser to the other would accept each of these substitutions.
    rejected = []
    for source, replacement in (("row-heights-edited.docx", "vertical-tabs-edited.docx"),
                                ("threads-edited.xlsx", "spill-grown.xlsx"),
                                ("edited.pptx", "saved.pptx")):
        changed = [(replacement if n == source else n, *rest) for n, *rest in packages]
        try:
            check_downloads(changed, expected)
        except AssertionError:
            rejected.append("substituted-download-"+source)
        else:
            raise AssertionError("Accepted substituted download: " + source)
    return rejected


def validate_packages(dotnet, packages, folder):
    """Validate the downloads, readback inputs and semantic probes in one SDK run."""
    samples = []
    with TemporaryDirectory(dir=folder.parent) as directory:
        work = Path(directory)
        for name, project, label, data in packages:
            path = work / f"{len(samples)}{Path(name).suffix}"
            path.write_bytes(data)
            samples.append((path, project, label, name))
        scopes = sorted((folder / "scope-fixtures").glob("*.xlsx"))
        assert len(scopes) == 13
        ownership = [links.inspect(path) for path, *_ in samples]
        trials = list(semantic_controls(folder, work))
        saved = [folder / (stem + "-lo.xlsx") for stem in ("sparse-structure", "notes-edited", "threads", "threads-edited", "threads-direct")]
        cases = json.loads((Path(__file__).resolve().parents[1]/"writer-pagination.json").read_bytes())
        pagination = [folder / (stem + ".docx") for stem in ("flow", "reflow", *cases)]
        import writer_folios
        sources = {"break_source": folder/"break-readback/source-pending.docx",
                   "font_source": folder/"font-readback/source.docx"}
        for stem in browser_inputs.GENERATED_DOCX:
            if stem == "rotated-text":  # Covered with the original Transitional WML schema.
                continue
            path = work/(stem + ".docx")
            path.write_bytes(browser_inputs.generated_docx(stem))
            sources[stem.replace("-", "_") + "_source"] = path
        for key, stem in (("tables_source","folio-tables"), ("flow_source","folio-flow"), ("inline_break_source","folio-break-flow")):
            path = work/(stem + ".docx")
            path.write_bytes(writer_folios.source(stem))
            sources[key] = path
        results = sdk(dotnet, work, [path for path, *_ in samples] + scopes + saved + pagination +
                      [path for path, _ in trials] + list(sources.values()))
    for row in results:
        assert not check_sdk(row) and not row["strict"], row
    rows = results[:len(samples)]
    for row, (_, project, label, name), graph in zip(rows, samples, ownership, strict=True):
        row.update(project=project, report=label, name=name, links=graph)
    switches = [r for r in rows if r["name"]=="fonts-switch.docx"]
    downloads = [r for r in rows if r["name"]!="fonts-switch.docx"]
    scope_end = len(rows) + len(scopes)
    saved_end = scope_end + len(saved)
    page_end = saved_end + len(pagination)
    source_rows = dict(zip(sources, results[-len(sources):], strict=True))
    semantic = results[page_end:-len(sources)]
    for row, (_, effect) in zip(semantic, trials, strict=True):
        row.update(effect)
    return dict(downloads=downloads, font_switches=switches, **source_rows, scope_fixtures=results[len(rows):scope_end],
                note_resaves=results[scope_end:saved_end], pagination=results[saved_end:page_end], semantic_controls=semantic)


def verify(args, report, work):
    standards(args.standards)
    strict = load_schemas(args.standards, work, "Strict")
    transitional = load_schemas(args.standards, work, "Transitional")
    files, originals, exports = packages(args.folder)
    presets = ET.parse(str(work/"Transitional"/"dml-main.xsd")).findall(
        "{*}simpleType[@name='ST_PresetPatternVal']/{*}restriction/{*}enumeration")
    report["pattern_presets"] = pattern_presets(files)
    assert report["pattern_presets"] == sorted(p.get("value") for p in presets)
    report["links"] = links.check(files)
    negatives = controls(files, work)
    expected = check_edits(args.folder, files, transitional["shared-documentPropertiesExtended"])
    for name in sorted(STRICT):
        report["strict_parts"][name] = strict_parts(files[name], strict)
    report["unit_controls"] = measures.controls(files, strict)
    inputs = list(files.values()) + negatives
    variants = [args.folder/"repacked"/name for name in sorted(STRICT | set(originals))]
    source = style_source(work, transitional["wml"])
    results = sdk(args.dotnet, work, inputs + variants + [source])
    style = report["rotated_text_source"] = results.pop()
    style.update(xsd_parts=list(STYLE_PARTS), result="xsd_valid_sdk_difference")
    check_style_source(style)
    rows = report["packages"] = results[:len(inputs)]
    report["repacked"] = results[len(inputs):]
    check_repacked(args.folder, report["repacked"], {r["name"]: r for r in rows})
    report["repacked_controls"] = links.repacked_controls(FIXTURES, args.folder/"repacked")
    for file, row in zip(inputs, rows):
        assert row["name"] == file.name
        differences = check_sdk(row, expected, control=file in negatives)
        if file in negatives:
            if CONTROLS[file.name][-1] in (bad_conformance, bad_statistic):
                try:
                    strict_parts(file, strict)
                except ET.DocumentInvalid:
                    pass
                else:
                    raise AssertionError(file.name)
            elif row["strict"]:
                strict_parts(file, strict)
            row["result"] = "corruption_detected"
        else:
            if file.name in MIXED:
                (work/("reversed-"+file.name)).write_bytes(reversed_filters(file, transitional["sml"]))
                row["control"] = "reversed_filter_order_detected"
            row["result"] = "xsd_valid_sdk_difference" if differences else "passed"
    # The fork models CT_Filters as a sequence. Keep its evidence separate
    # and leave the official --require-sdk result unchanged.
    trials = list(filter_inputs(args.folder, files)) + [work/("reversed-"+name) for name in sorted(MIXED)]
    report["filter_comparison"] = sdk(args.dotnet, work, trials, filter_comparison=True)
    check_filter_comparison(args.folder, files, report["filter_comparison"])
    report.update(result="sdk_difference" if any(row["result"] == "xsd_valid_sdk_difference" for row in [*rows, style])
                  else "passed", exports=exports, strict_sources=len(STRICT),
                  transitional_sources=len(originals), controls=len(negatives)+len(MIXED)+len(measures.INVALID)+len(STYLE_PATHS))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Schema checks require assertions")
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--standards", type=Path)
    parser.add_argument("--require-sdk", action="store_true")
    args = parser.parse_args()
    args.folder = args.folder.resolve(strict=True)
    args.standards = args.standards or args.folder.parent/"office-standards"
    output = args.folder/"schema-results.json"
    report = dict(result="incomplete", strict_parts={}, standards=HASHES, scripts=inventory(),
                  strict_word_boolean_defaults=["beforeAutospacing","afterAutospacing","nlCheck"])
    output.write_text(json.dumps(report), encoding="utf8")
    try:
        with TemporaryDirectory(dir=args.folder.parent) as work:
            verify(args, report, Path(work))
    finally:
        output.write_text(json.dumps(report, indent=2), encoding="utf8")
    summary = evidence(args.folder, report)
    summary.pop("rotated_text_source")
    for key in ("transitional_sources", "repacked", "repacked_controls", "filter_comparison"):
        summary[key] = len(summary[key])
    summary["links"] = {key:len(value) for key,value in summary["links"].items()}
    print(summary)
    if args.require_sdk and report["result"] != "passed":
        raise SystemExit(2)
