"""Join first-run Playwright attachments to the independently generated Office evidence."""
import base64
from copy import deepcopy
from functools import lru_cache
import hashlib
from scatter_pixels import scatter_pixels, check_positions
import io
import subprocess
from zipfile import ZipFile
from xml.etree import ElementTree as ET
import json
from pathlib import Path
import sys

import browser_inputs
import libreoffice_inputs
import repacked_pages
import numbering_pages
import probe_list_tabs
import probe_parity_fields
import pdf_fonts
import reader_coverage
import run_rust_tests as rust
import run_checks
import rust_requirements
from schema.verify import browser_packages, download_controls, validate_packages, evidence as schema_evidence


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT/"e2e/tests"))
sys.path.insert(0, str(ROOT/"crates/export/tests"))
PAGES = ("pages-portrait", "pages-standard")
GEOMETRY = "nested-geometry"
BANDS = "merged-bands"
PAINT = "paint-limits"
MEDIA = "media-turns"
VISUAL = {GEOMETRY: "geometry", BANDS: "bands", PAINT: "paint", MEDIA:"media"}
VISUAL_REPORTS = {f"browser-{kind}.json":prefix for prefix,kind in VISUAL.items()}
SAMPLES = {PAINT:36, MEDIA:11}
BROWSERS = browser_inputs.BROWSERS
NOTE_REPORTS = {"browser-"+stem+".json": stem for stem in ("note-tables", "note-fields")}
TEXT_FLOW_REPORTS = {"browser-"+stem+".json": stem for stem in ("vertical-flow", "rotated-text")}
REVIEW_COUNTS = {"writer": 7, "boundaries": 7, "transitions": 4, "edges": 5}
REFERENCE_REPORTS = {f"browser-{name}.json": name for name in ("references","ranges","crossrefs")}
REVIEW_REPORTS = {f"browser-{name}.json": name for name in REVIEW_COUNTS}
BACKGROUND_COUNTS = {"patterns": 15, "gradients": 8, "tiles": 11, "maps": 8, "formats": 6, "schemes": 14}
BACKGROUND_REPORTS = {f"browser-{kind}.json": kind for kind in BACKGROUND_COUNTS}
PDFS = {"writer", "slides", "calc", "whiteboard"}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def load(path):
    return json.loads(path.read_bytes())


PDF_WORKFLOWS = {
    "PDF saves enforce permissions and ETag conflicts without losing the original",
    "password-protected PDF can be read while editing remains disabled",
    "PDF background conversion exports DOCX and preserves original PDF bytes",
    "scanned PDF converts with local OCR and keeps the source unchanged",
}


def template_pdf(data):
    """Require each template drawing once, in paint order, including the overlap."""
    import pymupdf
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == 2
        for page, bg in zip(doc, [(40,116,178), (224,239,250)], strict=True):
            expected = [((0,0,540,720), bg), ((30,465,150,495), (18,125,168))]
            if page.number:
                expected.extend([((135,465,255,495), (205,101,59)),
                                 ((330,562.5,360,577.5), (37,147,78)),
                                 ((375,607.5,405,630), (113,57,187))])
            assert abs(page.rect.width-540) < .1 and abs(page.rect.height-720) < .1
            layers = [g for g in page.get_drawings() if g["fill"] and g["rect"].y1 > 455]
            for drawing, (rect, rgb) in zip(layers, expected, strict=True):
                assert all(abs(a-b) < .1 for a,b in zip(drawing["rect"], rect, strict=True))
                assert tuple(round(v*255) for v in drawing["fill"]) == rgb
            pixmap = page.get_pixmap()
            for x,y in [(141,480),(345,570),(390,619),(330,590)]:
                # Sample interior points only. Background must remain visible on Alpha.
                color = next(rgb for (l,t,r,b),rgb in reversed(expected) if l<=x<r and t<=y<b)
                assert all(abs(a-b) <= 1 for a,b in zip(pixmap.pixel(x,y),color,strict=True))
    return sha(data)


def attachments(browser, runs, inputs):
    workflows = set()
    templates = set()
    for path in sorted(browser.rglob("first-run.json")):
        raw = path.read_bytes()
        report = json.loads(raw)
        stats = report["stats"]
        # A failed export can leave no attachment. Do not fill that gap with
        # one successful case from a second run of the same project.
        assert not report["errors"] and stats["unexpected"] == stats["flaky"] == 0, (path, stats)
        passed = []
        runs.append(dict(sha256=sha(raw), stats=stats, pdf_workflows=passed, pdf_fonts=[]))
        for spec, test, parents in browser_inputs.tests(report):
            inputs.collect(runs[-1], report["config"], spec, test, parents)
            title = spec["title"]
            if test["projectName"] == "ui-tests" and Path(spec["file"]).name == "pdf.ui.spec.ts" and title in PDF_WORKFLOWS:
                assert title not in workflows and len(test["results"]) == 1
                first = test["results"][0]
                assert first["status"] == "passed" and first.get("retry", 0) == 0, title
                passed.append(title)
                workflows.add(title)
            for result in test["results"]:
                files = result.get("attachments", [])
                for attachment in files:
                    if not attachment["name"].endswith(".pdf"):
                        continue
                    assert len(test["results"]) == 1 and result["status"] == "passed" and result.get("retry", 0) == 0
                    project = test["projectName"]
                    data = base64.b64decode(attachment["body"], validate=True)
                    runs[-1]["pdf_fonts"].append(dict(project=project, spec=spec["file"], title=title,
                                                      file=attachment["name"], **pdf_fonts.inspect(data)))
                    if attachment["name"] != "master-backgrounds.pdf":
                        continue
                    assert project not in templates
                    assert Path(spec["file"]).name == "pptx-fidelity.ui.spec.ts"
                    templates.add(project)
                    runs[-1].setdefault("template_pdf", {})[project] = template_pdf(data)
                for record in (*REFERENCE_REPORTS, "browser-tables.json", "browser-flow.json", "browser-region.json", "browser-logical.json", "browser-tabs.json", "browser-section-downloads.json", "browser-row-heights.json", *TEXT_FLOW_REPORTS, *NOTE_REPORTS, "browser-vertical-tabs.json", "browser-list.json", "browser-fonts.json", "browser-breaks.json", "browser-folios.json", "browser-body-count.json", "browser-overflow.json", *BACKGROUND_REPORTS, "browser-local-text.json", "browser-animation.json", "browser-pages.json", *VISUAL_REPORTS, "pdf-evidence.json", "browser-pdf-edit.json", "browser-ocr.json", "browser-layered.json", "browser-series.json", "browser-embedded.json", *REVIEW_REPORTS, "browser-text.json", "browser-paths.json", "browser-grid.json", "browser-pictures.json", "browser-anchors.json", "browser-columns.json", "browser-citations.json", "browser-spill.json", "browser-pivots.json", "browser-labels.json", "browser-scatter.json", "browser-notes.json", "browser-threads.json", "browser-sounds.json"):
                    if not any(a["name"] == record for a in files):
                        continue
                    assert result["status"] == "passed" and result.get("retry", 0) == 0
                    assert len(test["results"]) == 1
                    # Reports must be portable. Never follow paths from a different runner.
                    values = {a["name"]: base64.b64decode(a["body"], validate=True)
                              for a in files if "body" in a}
                    assert len(values) == sum("body" in a for a in files)
                    yield record, test["projectName"], json.loads(values.pop(record)), values
    assert workflows == PDF_WORKFLOWS, PDF_WORKFLOWS - workflows
    assert templates == {"ui-tests","firefox-smoke"}, templates


def checked_value_copies(office, calc, printed):
    from verify_calc_print import check_value_readback, value_differences
    assert calc["values_sha256"] == sha((ROOT/"e2e/tests/worksheet_values.py").read_bytes())
    assert printed["inputs"]["calc-evidence.json"] == sha((office/"calc-evidence.json").read_bytes())
    assert {"stale_date_style", "stale_date_serial", "missing_text_zeroes", "wrong_empty_type",
            "stale_value_copy"} <= set(printed["rejected_controls"])
    assert {(c["mode"], c["cell"], c["field"]) for c in printed["changed_copies_rejected"]} == {
        ("dates-1904","B5","serial"), ("dates-1900","B5","formula"),
        ("dates-1900","A5","changed format"), ("values","C1","text")}
    modes = {"values", "values-roundtrip", "dates-1900", "dates-1904"}
    copies = {}
    for item in calc["checks"]:
        mode = item["mode"]
        if mode in modes:
            assert mode not in copies and item["fixture"] == mode + ".xlsx"
            check_value_readback(office, item)
            copies[mode] = item["saved_sha256"]
    assert copies.keys() == modes
    assert printed["value_differences"] == value_differences(calc["checks"])
    return dict(saved=copies, differences=printed["value_differences"])


def calc_series(office, registry, readers):
    observed = load(office/"calc-evidence.json")
    printed = load(office/"print-evidence.json")
    assert observed["result"] == printed["result"] == "passed"
    assert printed["comparison_sha256"] == sha((ROOT/"e2e/tests/office_comparison.py").read_bytes())
    assert observed["version"] == printed["libreoffice"]
    assert printed["script_sha256"] == sha((ROOT/"crates/export/tests/verify_calc_print.py").read_bytes())
    assert observed["script_sha256"] == sha((ROOT/"e2e/tests/check-writer-revisions-lo.py").read_bytes())
    assert observed["observation_sha256"] == sha((ROOT/"e2e/tests/office_observation.py").read_bytes())
    assert "stale_cross_sheet_series" in printed["rejected_controls"]
    import series_cases
    assert readers["series_validator_sha256"] == sha(Path(series_cases.__file__).read_bytes())
    assert "stale_named_series" in printed["rejected_controls"]
    entries = {stem: series_observations(office,registry,readers,observed,printed,stem)
               for stem in ("linked-series","named-series","dynamic-series","index-series")}
    refresh = {}
    for stem in ("dynamic-series","index-series"):
        dynamic = entries[stem]
        dynamic["refresh"] = {key:series_cases.check_calc(item) for key,item in dynamic["charts"].items()}
        refresh.update(dynamic["refresh"])
    assert refresh == printed["dynamic_chart"]
    assert all(f"wrong_series_binding_{phase}" in printed["rejected_controls"]
               for phase in ("opened", "before", "after"))
    assert {"cross_sheet_note","lost_reopened_note","stale_note_resave","wrong_name_probe","missing_both_union_series","missing_dynamic_input","wrong_local_reference","duplicated_local_values"} <= set(printed["rejected_controls"])
    import series_probe
    import series_scope
    scopes = dict(series_scope.cases(office/"named-series.xlsx"))
    assert len(scopes) == 13 and scopes.keys() == printed["scope_fixtures"].keys()
    for key, data in scopes.items():
        fixture = office/"scope-fixtures"/(key.replace("/", "-") + ".xlsx")
        assert printed["scope_fixtures"][key] == sha(data) == sha(fixture.read_bytes())
    entries["name_probes"] = series_probe.verify(office,observed)
    assert entries["name_probes"] == printed["name_probes"]
    named = entries["named-series"]
    order, = [c for c in readers["cases"] if c["check"]=="named_order"]
    mode = "named-series-last"
    assert order["source_sha256"] == named["source_sha256"] and order["expected_corruption_detected"]
    path = mode + ".xlsx"
    assert order["sha256"] == sha((office/path).read_bytes()) == sha((ROOT/"crates/export/tests/fixtures"/path).read_bytes())
    sample, = [c for c in observed["checks"] if c["mode"] == mode]
    assert sample["sha256"] == order["sha256"] and sample["result"] == "passed"
    assert printed["capabilities_by_mode"][mode] == [order["id"]]
    named["charts"][mode] = sample
    summary = {key:series_cases.check_calc(item) for key,item in named["charts"].items()}
    assert summary == printed["named_chart"]
    named["scope_comparison"] = summary
    return entries


def series_observations(office,registry,readers,observed,printed,stem):
    source = stem + ".xlsx"
    digest = sha((ROOT/"crates/export/tests/fixtures"/source).read_bytes())
    assert digest == sha((office/source).read_bytes())
    cases = [c for c in registry if c["check"] == "linked_series" and c["source"] == source]
    ids = sorted(c["id"] for c in cases)
    assert ids
    entries = [c for c in readers["cases"] if c["id"] in ids]
    assert sorted(c["id"] for c in entries) == ids
    for entry in entries:
        assert entry["source_sha256"] == digest and entry["result"] == "passed"
        assert entry["expected_corruption_detected"] and entry["fixture"] == stem + "-edited.xlsx"
        assert entry["sha256"] == sha((office/entry["fixture"]).read_bytes())
    charts = {}
    for mode in (stem, stem + "-edited"):
        observation, = [i for i in observed["checks"] if i["mode"] == mode]
        assert observation["result"] == "passed" and observation["sha256"] == sha((office/(mode+".xlsx")).read_bytes())
        expected = [c["id"] for c in registry if mode+".xlsx" in (c["source"],c["fixture"])]
        assert sorted(printed["capabilities_by_mode"][mode]) == sorted(expected)
        charts[mode] = observation
        if stem in ("dynamic-series","index-series"):
            continue
        changed = observation["changed_chart"]
        assert changed["series"] == ["Adjusted","Returns"] and changed["categories"][1] == "Other"
        assert changed["values"][1][1] == -4.5 and changed != observation["chart"]
    return dict(source_sha256=digest, capabilities=ids, charts=charts, calc=observed["version"],
                evidence_sha256=sha((office/"print-evidence.json").read_bytes()))


def verify_browser_series(data, stem):
    import openpyxl
    import series_cases
    series_cases.check(openpyxl.load_workbook(io.BytesIO(data)), stem, browser=True)


def verify_scatter(files, ext):
    images = {"slide.png":10, "thumbnail.png":10} if ext == "pptx" else {
        "source.png":10, "edited.png":4, "saved.png":4}
    images["scatter.pdf"] = 10 if ext == "pptx" else 4
    samples = {}
    for name, x in images.items():
        pts = samples[name] = scatter_pixels(files[name], name.endswith(".pdf"))
        check_positions(pts, name, x)
    return samples


def verify_paths(files):
    """All original vertices, then independent pixel probes on the actual PNG."""
    from xml.etree import ElementTree
    import pymupdf
    board = ElementTree.fromstring(files["path.svg"])
    assert board.get("viewBox") == "0 0 320 144"
    assert board.find("{*}rect").get("fill") == "transparent"
    main, tap = board.findall("{*}g")
    assert float(main.get("opacity")) == 0.5 and float(tap.get("opacity")) == 1
    path = main.find("{*}path")
    assert path.get("stroke-width") == "8"
    top = "".join(f" L {16 + n / 16:.8g} 24" for n in range(1, 4097))
    assert path.get("d") == "M 16 24" + top + " L 272 120 L 16 120 Z"
    assert tap.find("{*}path").get("d") == "M 300 72 l 0 0"
    pixels = pymupdf.Pixmap(files["path.png"])
    assert (pixels.width, pixels.height, pixels.alpha) == (320, 144, 1)
    for x, y in [(16, 72), (144, 24), (272, 72), (144, 120)]:
        red, green, blue, alpha = pixels.pixel(x, y)
        assert green == blue == 0 and red == alpha and 126 <= alpha <= 129
    assert pixels.pixel(300, 72) == (255, 0, 0, 255)
    assert all(pixels.pixel(x, y)[3] == 0 for x, y in [(11, 72), (276, 72), (144, 19), (144, 124), (144, 72)])


@lru_cache(maxsize=32)
def slide_masters(data):
    """Follow package links. Do not infer layout identity from names or positions."""
    from pptx import Presentation
    deck = Presentation(io.BytesIO(data))
    def declaration(node):
        if node is not None:
            return dict(tag=node.tag, attributes=dict(node.attrib), children=[declaration(child) for child in node])
    def slots(shapes):
        return [dict(idx=s.placeholder_format.idx, kind=int(s.placeholder_format.type),
                     inherited=s._element.spPr.xfrm is None,
                     levels=declaration(s._element.find("{*}txBody/{*}lstStyle")),
                     paragraphs=[dict(style=declaration(p.find("{*}pPr")),
                                      runs=[declaration(r.find("{*}rPr")) for r in p.findall("{*}r")])
                                 for p in s._element.findall("{*}txBody/{*}p")],
                     rect=[s.left, s.top, s.width, s.height]) for s in shapes]
    def background(obj):
        bg = obj._element.find("{*}cSld/{*}bg")
        if bg is None:
            return None
        color = bg.find("{*}bgPr/{*}solidFill/{*}srgbClr")
        assert color is not None
        return color.get("val")
    def drawing(s):
        obj = dict(rect=[s.left,s.top,s.width,s.height], rotation=s.rotation)
        if not hasattr(s, "shapes"):
            return dict(obj, color=str(s.fill.fore_color.rgb))
        transform = s._element.find("{*}grpSpPr/{*}xfrm")
        return dict(obj, flip=[transform.get(key,"0") for key in ("flipH","flipV")],
                    child=[dict(transform.find("{*}"+key).attrib) for key in ("chOff","chExt")],
                    elements=[drawing(child) for child in s.shapes])
    def drawings(layer):
        return dict(hidden=layer._element.get("showMasterSp","1") == "0",
                    objects=[drawing(s) for s in layer.shapes if not s.is_placeholder])
    owners = []
    layout_ids = {}
    for ref, owner in zip(deck._element.sldMasterIdLst, deck.slide_masters, strict=True):
        layouts = []
        refs = owner._element.sldLayoutIdLst
        for key, layout in zip(refs, owner.slide_layouts, strict=True):
            assert layout.slide_master is owner and layout.part.partname not in layout_ids
            number = layout_ids[layout.part.partname] = int(key.get("id"))
            layouts.append(dict(id=number, name=layout.name, background=background(layout), drawings=drawings(layout), slots=slots(layout.placeholders)))
        theme, = [r.target_part for r in owner.part.rels.values() if r.reltype.endswith("/theme")]
        accent = ET.fromstring(theme.blob).find(".//{*}accent2/{*}srgbClr").get("val")
        owners.append(dict(id=int(ref.get("id")), name=owner.name, accent2=accent, background=background(owner),
                           styles=declaration(owner._element.find("{*}txStyles")),
                           drawings=drawings(owner), slots=slots(owner.placeholders), layouts=layouts))
    pages = [dict(layout=layout_ids[p.slide_layout.part.partname], background=background(p), drawings=drawings(p), slots=slots(p.placeholders)) for p in deck.slides]
    return dict(owners=owners, pages=pages)


def slide_sections(data):
    # A copied slide gets a fresh number in each editor. Compare its
    # position within the deck, retaining section GUIDs and empty lists.
    with ZipFile(io.BytesIO(data)) as deck:
        root = ET.fromstring(deck.read("ppt/presentation.xml"))
    order = [item.attrib["id"] for item in root.find("{*}sldIdLst")]
    assert len(order) == len(set(order))
    p14 = "{http://schemas.microsoft.com/office/powerpoint/2010/main}"
    lists = root.findall("{*}extLst/{*}ext/"+p14+"sectionLst")
    assert len(lists) == 1
    sections = []
    cursor = 0
    for section in lists[0].findall(p14+"section"):
        ids = [page.attrib["id"] for page in section.find(p14+"sldIdLst")]
        end = cursor+len(ids)
        assert ids == order[cursor:end]
        sections.append(dict(id=section.attrib["id"], name=section.attrib["name"],
                             pages=list(range(cursor+1,end+1))))
        cursor = end
    assert cursor == len(order)
    return sections


def verify_geometry_downloads(office, prefix, files, checks):
    from tempfile import TemporaryDirectory
    import geometry_cases

    assert prefix in (GEOMETRY, BANDS)
    names = {prefix + "-saved.pptx"}
    for stem in (prefix, prefix + "-edited"):
        names.update(stem + suffix for suffix in (".pptx", ".pdf", "-thumbnail.png", "-canvas.png"))
    with TemporaryDirectory(dir=office) as folder:
        for name in names:
            (Path(folder)/name).write_bytes(files[name])
        assert geometry_cases.verify_folder(Path(folder), browser=True, bands=prefix == BANDS) == checks
    return names


@lru_cache(maxsize=16)
def browser_paint(data, pdf, edited):
    import paint_cases
    import pymupdf
    if pdf:
        with pymupdf.open(stream=data, filetype="pdf") as doc:
            assert len(doc) == 1
            page = doc[0]
            assert abs(page.rect.width-720) < .2 and abs(page.rect.height-540) < .2
            image = page.get_pixmap(matrix=pymupdf.Matrix(4/3,4/3))
    else:
        image = pymupdf.Pixmap(data)
    # Compare in the same JSON representation as the browser attachment
    # (PyMuPDF returns RGB tuples).
    samples = json.loads(json.dumps(paint_cases.raster(image, edited)))
    return dict(sha256=sha(data), **samples)


def check(office, reports):
    readers = load(office/"evidence.json")
    observed = load(office/"impress-pages.json")
    rendered = load(office/"page-evidence.json")
    assert readers["result"] == rendered["result"] == "passed"
    assert rendered["comparison_sha256"] == sha((ROOT/"e2e/tests/office_comparison.py").read_bytes())
    assert observed["result"] == "collected"
    assert rendered["observations_sha256"] == sha((office/"impress-pages.json").read_bytes())
    assert observed["script_sha256"] == sha((ROOT/"e2e/tests/impress_pages.py").read_bytes())
    assert observed["observation_sha256"] == sha((ROOT/"e2e/tests/office_observation.py").read_bytes())
    assert observed["uno_sha256"] == sha((ROOT/"e2e/tests/check-writer-revisions-lo.py").read_bytes())
    manifest = ROOT/"tests/office/capabilities.json"
    assert readers["manifest_sha256"] == sha(manifest.read_bytes())
    for kind in set(VISUAL.values()) - {"bands"}:
        assert readers[kind+"_validator_sha256"] == sha((ROOT/f"crates/export/tests/{kind}_cases.py").read_bytes())
    registry = load(manifest)
    decks = {}
    sections = {}
    masters = {}

    def verify_cases(prefix, report, files):
        source = prefix + ".pptx"
        deck = decks[prefix]
        assert source in files and sha(files[source]) == deck["source_sha256"]
        entries = [c for c in report["cases"] if c.get("source") == source]
        assert sorted(c["id"] for c in entries) == sorted(deck["capabilities"])
        for case in entries:
            assert case["result"] == "passed" and case["expected_corruption_detected"] is True
            assert case["source_sha256"] == deck["source_sha256"]
            assert case["fixture"] == deck["capabilities"][case["id"]]
            assert case["sha256"] == sha(files[case["fixture"]])
        if prefix in PAGES:
            for filename in set(deck["capabilities"].values()):
                tree = slide_masters(files[filename])
                if filename in masters:
                    assert tree == masters[filename], filename
                else:
                    masters[filename] = tree

    for prefix in (*PAGES, *VISUAL):
        source = prefix + ".pptx"
        kind = VISUAL.get(prefix,"pages")
        cases = {c["id"]: c["fixture"] for c in registry if c["source"] == source and c["check"] == kind}
        assert set(cases.values()) == {prefix + "-saved.pptx", prefix + "-edited.pptx"}
        decks[prefix] = dict(source_sha256=sha((ROOT/"crates/export/tests/fixtures"/source).read_bytes()),
                             capabilities=cases)
        files = {name: (office/name).read_bytes() for name in set(cases.values()) | {source}}
        verify_cases(prefix, readers, files)
        if prefix in PAGES:
            before = slide_sections(files[source])
            assert before == slide_sections(files[prefix+"-saved.pptx"])
            sections[prefix] = dict(original=before, edited=slide_sections(files[prefix+"-edited.pptx"]))
        for name, data in files.items():
            stem = Path(name).stem
            seen = observed["checks" if prefix in PAGES else kind][stem]
            assert seen["sha256"] == sha(data)
            assert seen["pdf_sha256"] == sha((office/(stem+".pdf")).read_bytes())
            if prefix in PAGES:
                ids = [key for key, value in cases.items() if name == source or name == value]
                assert sorted(ids) == sorted(rendered["capabilities"][stem])
            elif prefix != BANDS:
                item = rendered[kind][stem]
                assert item["sha256"] == seen["sha256"] and item["pdf"]["sha256"] == seen["pdf_sha256"]

    from impress_pages import verify_bands
    bands = verify_bands(office, observed["bands"], readers)
    assert bands == rendered["bands"]
    decks[BANDS]["impress"] = bands

    for prefix,kind in VISUAL.items():
        if prefix == BANDS:
            continue
        assert set(rendered[kind]) == set(observed[kind]) == {prefix, prefix+"-saved", prefix+"-edited"}
        if prefix != GEOMETRY:
            decks[prefix]["impress"] = {name:entry["pdf"]["differences"] for name,entry in rendered[kind].items()}
    from impress_pages import verify_charts, verify_transitions
    transitions = verify_transitions(office, observed["transitions"], readers)
    assert transitions == rendered["transitions"]
    decks[MEDIA]["charts"] = {}
    for stem, entry in rendered["media"].items():
        charts = observed["media"][stem]["charts"]
        assert entry["charts"] == charts
        decks[MEDIA]["charts"][stem] = verify_charts(office, stem, charts)
    import embedded_cases, label_cases
    labels = dict(libreoffice=label_cases.verify_impress(
        office, observed["labels"], readers, lambda path:sha(path.read_bytes())))
    assert rendered["labels"] == labels["libreoffice"]
    embedded = dict(libreoffice=embedded_cases.verify_observations(
        office, observed["embedded"], readers, lambda path: sha(path.read_bytes())))
    assert rendered["embedded"] == embedded["libreoffice"]
    series = calc_series(office, registry, readers)
    import pivot_cases
    assert readers["pivot_validator_sha256"] == sha(Path(pivot_cases.__file__).read_bytes())
    printed = load(office/"print-evidence.json")
    assert "stale_pivot_refresh" in printed["rejected_controls"]
    pivots = dict(libreoffice={}, source_sha256=sha((ROOT/"crates/export/tests/fixtures/report-pivots.xlsx").read_bytes()))
    calc = load(office/"calc-evidence.json")
    worksheet_values = checked_value_copies(office, calc, printed)
    checks = calc["checks"]
    import writer_cases
    import boundary_cases
    assert readers["writer_inspector_sha256"] == writer_cases.digest(writer_cases.INSPECTOR)
    assert readers["writer_validator_sha256"] == writer_cases.digest(Path(writer_cases.__file__))
    assert readers["boundaries_validator_sha256"] == writer_cases.digest(Path(boundary_cases.__file__))
    import make_writer_numbering, writer_numbering, writer_tabs, writer_logical
    assert readers["logical_validator_sha256"] == writer_cases.digest(Path(writer_logical.__file__))
    import vertical_tabs, writer_rows
    assert readers["rows_validator_sha256"] == writer_cases.digest(Path(writer_rows.__file__))
    assert readers["vertical_validator_sha256"] == writer_cases.digest(Path(vertical_tabs.__file__))
    assert readers["tabs_validator_sha256"] == writer_cases.digest(Path(writer_tabs.__file__))
    assert readers["numbering_validator_sha256"] == writer_cases.digest(Path(writer_numbering.__file__))
    assert (numbering_pages.FIXTURES/"writer-list-overrides.docx").read_bytes() == make_writer_numbering.mixed()
    assert numbering_pages.inputs(office)[0].read_bytes() == make_writer_numbering.build()
    import writer_grid, writer_pictures, writer_anchors, writer_columns, writer_citations
    import make_writer_grid, make_writer_pictures, make_writer_anchors, make_writer_columns, make_writer_citations
    observations = boundary_cases.verify(office)
    visual = {}
    writers = {"citations": (writer_citations,make_writer_citations), "grid": (writer_grid,make_writer_grid), "pictures": (writer_pictures,make_writer_pictures),
               "anchors": (writer_anchors,make_writer_anchors), "columns": (writer_columns,make_writer_columns)}
    for key,(oracle,generator) in writers.items():
        assert oracle.SOURCE.read_bytes() == generator.build(), oracle.SOURCE
        results = visual[key] = dict(libreoffice={}, browsers={}, oracle_sha256=sha(Path(oracle.__file__).read_bytes()))
        assert results["oracle_sha256"] == readers[key+"_validator_sha256"]
        original, changed = "writer-"+key, key+"-edited"
        samples = observations.pop(key)
        assert samples.keys() == {original,changed}
        for stem, sample in samples.items():
            docx = (office/(stem+".docx")).read_bytes()
            pdf = (office/(stem+".pdf")).read_bytes()
            assert sample["sha256"] == sha(docx) and sample["pdf_sha256"] == sha(pdf)
            if stem == original:
                assert docx == oracle.SOURCE.read_bytes()
            if key == "citations":
                assert sample["tables"] == 1 and sample["pictures"] == 2
                differences = writer_citations.check_anchors(sample,stem==changed)
                if stem == original:
                    results["source_anchor_differences"] = differences
            elif key == "grid":
                assert sample["tables"] == 2
            else:
                assert sample["pictures"] == (len(writer_anchors.SHAPES) if key=="anchors" else 2)
            oracle.check_docx(docx,stem==changed)
            options = {"libreoffice":True} if key=="anchors" else {}
            results["libreoffice"][stem] = dict(sample, **oracle.check_pdf(pdf,stem==changed,**options))
        cases = [c for c in readers["cases"] if c["check"] == "writer_"+key]
        results["capabilities"] = [c["id"] for c in cases]
        assert cases and results["capabilities"] == [c["id"] for c in registry if c["check"] == "writer_"+key]
        for case in cases:
            assert case["result"] == "passed" and case["expected_corruption_detected"]
            assert case["source_sha256"] == samples[original]["sha256"]
            assert case["sha256"] == samples[changed]["sha256"]
    cases_by_family = observations.pop("cases")
    separators = observations.pop("missing_inserted_separators")
    table_differences = observations.pop("table_differences", {})
    reviews = {name: dict(libreoffice=dict(observations, cases=entries)) for name, entries in cases_by_family.items()}
    reviews["boundaries"]["libreoffice"]["missing_inserted_separators"] = separators
    reviews["edges"]["libreoffice"]["table_differences"] = table_differences
    reviews["writer"] = dict(libreoffice=writer_cases.verify_observations(office))
    assert reviews.keys() == REVIEW_COUNTS.keys()
    for key, group in reviews.items():
        suite = "writer_review" if key == "writer" else "writer_boundaries"
        source = writer_cases.SOURCE if key == "writer" else f"review-{key}.docx"
        group["source"] = source
        group["source_sha256"] = writer_cases.digest(office/source)
        cases = [c for c in readers["cases"] if c["check"] == suite and c["source"] == source]
        assert [c["id"] for c in cases] == [c["id"] for c in registry if c["check"] == suite and c["source"] == source]
        assert len(cases) == REVIEW_COUNTS[key]
        for c in cases:
            assert c["result"] == "passed" and c["expected_corruption_detected"]
            assert c["source_sha256"] == group["source_sha256"]
            assert c["sha256"] == writer_cases.digest(office/c["fixture"])

    import dynamic_cases
    assert readers["spill_validator_sha256"] == sha(Path(dynamic_cases.__file__).read_bytes())
    assert {"stale_spill", "wrong_spill_anchor"} <= set(printed["rejected_controls"])
    spills = dict(libreoffice={}, source_sha256=sha((ROOT/"crates/export/tests/fixtures/spill.xlsx").read_bytes()))
    for mode in ("report-pivots", "report-pivots-edited", *dynamic_cases.ROWS):
        sample, = [c for c in checks if c["mode"] == mode]
        fixture = mode + ".xlsx"
        assert sample["sha256"] == sha((office/fixture).read_bytes())
        assert sample["result"] == "passed"
        if mode in dynamic_cases.ROWS:
            group = spills
            assert dynamic_cases.check_calc(sample, calc["version"]) == printed["spills"][mode]
        else:
            group = pivots
            pivot_cases.check_calc(sample)
        group["libreoffice"][mode] = sample
        ids = [c["id"] for c in registry if fixture in (c["source"],c["fixture"])]
        assert sorted(printed["capabilities_by_mode"][mode]) == sorted(ids)
        entries = [c for c in readers["cases"] if c["fixture"] == fixture]
        assert entries and all(c["expected_corruption_detected"] and c["result"]=="passed"
                               and c["source_sha256"] == group["source_sha256"]
                               and c["sha256"] == sample["sha256"] for c in entries)
    assert spills["libreoffice"]["spill"]["sha256"] == spills["source_sha256"]
    spills["differences"] = printed["spills"]
    assert pivots["libreoffice"]["report-pivots"]["sha256"] == pivots["source_sha256"]
    assert readers["scatter_validator_sha256"] == sha((ROOT/"crates/export/tests/scatter_cases.py").read_bytes())
    scatter = dict(libreoffice=observed["scatter"], pixels={})
    assert rendered["scatter"] == observed["scatter"]
    assert rendered["scatter_script_sha256"] == sha((ROOT/"tests/office/scatter_pixels.py").read_bytes())
    for file, item in observed["scatter"].items():
        assert item["sha256"] == sha((office/file).read_bytes())
        pdf = (office/(file+".pdf")).read_bytes()
        assert item["pdf_sha256"] == sha(pdf)
        check_positions(scatter_pixels(pdf, True), file, 4 if "-edited" in file else 10)
    cases = [c for c in readers["cases"] if c["check"]=="scatter"]
    assert len(cases) == 12
    for c in cases:
        assert c["result"] == "passed" and c["expected_corruption_detected"]
        assert c["source_sha256"] == observed["scatter"][c["source"]]["sha256"]
        assert c["sha256"] == observed["scatter"][c["fixture"]]["sha256"]
    import background_cases
    import local_text_cases

    def check_notes_edit(kind, source, filename, count):
        source_hash = sha(source.read_bytes())
        edited = (office/filename).read_bytes()
        cases = [c for c in readers["cases"] if c["check"] == kind]
        assert len(cases) == count
        assert [c["id"] for c in cases] == [c["id"] for c in registry if c["check"] == kind]
        for case in cases:
            assert case["result"] == "passed" and case["expected_corruption_detected"]
            assert case["source"] == source.name and case["fixture"] == filename
            assert case["source_sha256"] == source_hash and case["sha256"] == sha(edited)
        return edited

    assert readers["background_validator_sha256"] == sha(Path(background_cases.__file__).read_bytes())
    assert background_cases.CASES.keys() == BACKGROUND_COUNTS.keys()
    for kind, count in BACKGROUND_COUNTS.items():
        suite = background_cases.CASES[kind]
        suite.check(check_notes_edit(kind, suite.source, suite.edited, count))
    assert readers["local_text_validator_sha256"] == sha(Path(local_text_cases.__file__).read_bytes())
    edited = check_notes_edit("local_text", local_text_cases.SOURCE, local_text_cases.EDITED, 7)
    assert local_text_cases.check(edited) == [4,2,2,3]
    assert rendered["local_text"]["shapes"] == 4 and rendered["local_text"]["spans"] > 0
    import mixed_pdf
    import verify_pdf_exports
    pdf_edits = {}
    ocr = {}
    note_downloads = {stem: {} for stem in NOTE_REPORTS.values()}

    def inspect(name, project, report, files, *, collect):
        # Run the same validators on controls without altering the evidence
        # already recorded for the real browser downloads.
        def record(target, field, value):
            if collect:
                target[field] = value

        browser = report["browser"]
        assert browser == BROWSERS[project]
        assert report["result"] == "passed" and report["browser_version"]
        if name in BACKGROUND_REPORTS:
            kind = BACKGROUND_REPORTS[name]
            suite = background_cases.CASES[kind]
            key = kind + "-" + browser
            pdf = kind + "-edited.pdf"
            filenames = {suite.edited, pdf}
            assert set(files) == filenames
            suite.check(files[suite.edited])
            suite.verify_colors(report["canvas"])
            suite.verify_colors(suite.pixels(files[pdf]))
            if kind == "maps":
                errors = suite.text_differences(suite.text_colors(files[pdf]))
                assert not errors, errors
        elif name == "browser-local-text.json":
            key = "local-text-" + browser
            filenames = {local_text_cases.EDITED}
            assert set(files) == filenames
            assert report["counts"] == local_text_cases.check(files[local_text_cases.EDITED])
            base = dict(font_family="Microsoft YaHei", color="#16324F")
            assert report["levels"] == [dict.fromkeys(map(str, range(10)), dict(base, **item)) for item in [
                dict(font_size=30, bold=True), dict(font_size=21),
                dict(font_size=22.5, alignment="center"), dict(font_size=21, alignment="right", bold=True)]]
        elif name == "browser-pages.json":
            prefix = Path(report["source"]).stem
            assert prefix in PAGES and report["source"] == prefix + ".pptx"
            key = prefix + "-" + browser
            for field in ("commit", "manifest_sha256", "script_sha256"):
                assert report[field] == readers[field]
            verify_cases(prefix, report, files)
            assert slide_sections(files[prefix+"-saved.pptx"]) == sections[prefix]["original"]
            assert slide_sections(files[prefix+"-edited.pptx"]) == sections[prefix]["edited"]
            filenames = set(decks[prefix]["capabilities"].values()) | {report["source"]}
        elif name == "browser-animation.json":
            key = "animation-" + browser
            filenames = {"external-rich.pptx", "renumbered.pptx", "group-copy.pptx",
                         "motion-offsets.pptx", "motion-copy.pptx", "motion-parent.pptx", "parent-copy.pptx", "parent-grouped.pptx"}
            for source, exported in (("motion-offsets", "motion-copy"),
                                     ("motion-parent", "parent-copy"),
                                     ("motion-parent", "parent-grouped")):
                original = source + ".pptx"
                assert files[original] == (ROOT/"crates/export/tests/fixtures"/original).read_bytes()
                with ZipFile(io.BytesIO(files[exported+".pptx"])) as deck:
                    root = ET.fromstring(deck.read("ppt/slides/slide1.xml"))
                    size = ET.fromstring(deck.read("ppt/presentation.xml")).find("{*}sldSz")
                motions = root.findall(".//{*}animMotion")
                targets = [m.find(".//{*}spTgt").attrib["spid"] for m in motions]
                tree = root.find(".//{*}spTree")
                if exported == "parent-grouped":
                    tree, = [g for g in tree.findall("{*}grpSp") if len(g.findall("{*}sp")) == 2]
                    transform = tree.find("{*}grpSpPr/{*}xfrm")
                    assert not transform.attrib or transform.attrib == {"rot":"0"}
                    for a,b in (("off","chOff"),("ext","chExt")):
                        assert transform.find("{*}"+a).attrib == transform.find("{*}"+b).attrib
                shapes = {s.find("{*}nvSpPr/{*}cNvPr").attrib["id"]:s.find("{*}spPr/{*}xfrm")
                          for s in tree.findall("{*}sp")}
                assert len(motions) == len(set(targets)) == 2
                # Top-level p:sp also includes the title. Inside the new
                # group the two selected shapes must be the only targets.
                assert set(targets) <= shapes.keys()
                if exported == "parent-grouped":
                    assert len(shapes) == 2
                for axis in ("x","y"):
                    origins = [int(shapes[i].find("{*}off").attrib[axis]) for i in targets]
                    assert origins[1]-origins[0] == 24*9525
                for motion, target in zip(motions, targets, strict=True):
                    if source == "motion-parent":
                        # Verify absolute positions from the actual XML geometry,
                        # independently of the editor's rounded integer offsets.
                        command,x,y,line,u,w,end = motion.attrib["path"].split()
                        assert (command,line,end) == ("M","L","E")
                        shape = shapes[target]
                        for axis, start, finish, a, b in (("x",.27,.525,x,u),("y",.58,.30,y,w)):
                            left = int(shape.find("{*}off").attrib[axis])
                            width = int(shape.find("{*}ext").attrib["c"+axis])
                            center = (left + width/2) / int(size.attrib["c"+axis])
                            assert abs(center+float(a)-start) <= .000005
                            assert abs(center+float(b)-finish) <= .000005
                            for point_tag, offset in (("from",a),("to",b)):
                                assert int(motion.find("{*}"+point_tag).attrib[axis]) == round(float(offset)*100000)
                        assert motion.find("{*}by") is None
                        path = motion.attrib["path"]
                    else:
                        path = "M -0.03 0.04 L 0.125 -0.25 E"
                        assert motion.find("{*}by").attrib == dict(x="15500", y="-29000")
                        assert motion.find("{*}from").attrib == dict(x="-3000", y="4000")
                        assert motion.find("{*}to") is None
                    assert motion.attrib == dict(origin="layout", path=path,
                                                 pathEditMode="relative", rAng="2700000", ptsTypes="Af")
                    assert motion.find("{*}rCtr").attrib == dict(x="-5000", y="50000")
            assert files["external-rich.pptx"] == (ROOT/"crates/export/tests/fixtures/external-rich.pptx").read_bytes()
            with ZipFile(io.BytesIO(files["renumbered.pptx"])) as deck:
                root = ET.fromstring(deck.read("ppt/slides/slide1.xml"))
            # Midnight changed the theme. The paragraph font and first run's
            # accent must still be references, even if replacing them looks identical.
            from pptx import Presentation
            owner = Presentation(io.BytesIO(files["renumbered.pptx"])).slides[0].slide_layout.slide_master
            theme, = [r.target_part for r in owner.part.rels.values() if r.reltype.endswith("/theme")]
            palette = ET.fromstring(theme.blob)
            assert palette.find(".//{*}majorFont/{*}latin").get("typeface") == "Aptos Display"
            assert palette.find(".//{*}accent1/{*}srgbClr").get("val") == "38BDF8"
            paragraph = root.find(".//{*}spTree/{*}sp/{*}txBody/{*}p")
            defaults = paragraph.find("{*}pPr/{*}defRPr")
            assert defaults.find("{*}latin").get("typeface") == "+mj-lt"
            assert palette.find(".//{*}dk1/{*}srgbClr").get("val") == "020617"
            assert owner._element.find("{*}clrMap").get("tx1") == "dk1"
            assert defaults.find("{*}solidFill/{*}schemeClr").get("val") == "tx1"
            first, second = paragraph.findall("{*}r/{*}rPr")
            assert first.find("{*}solidFill/{*}schemeClr").get("val") == "accent1"
            assert second.find("{*}solidFill") is None
            assert all(run.find("{*}latin") is None for run in [first, second])
            picture, = root.findall(".//{*}spTree/{*}pic")
            target = picture.find("{*}nvPicPr/{*}cNvPr").get("id")
            assert target == "3"
            effect, = root.findall(".//{*}animEffect")
            assert effect.get("filter") == "fade" and effect.get("transition") == "in"
            assert effect.find("{*}cBhvr/{*}cTn").get("dur") == "500"
            assert [n.get("spid") for n in root.findall(".//{*}spTgt")] == [target]
            assert not root.findall(".//{*}cTn[@nodeType='withEffect']")
            with ZipFile(io.BytesIO(files["group-copy.pptx"])) as deck:
                root = ET.fromstring(deck.read("ppt/slides/slide1.xml"))
            transition, = root.findall("{*}transition")
            split, = transition
            assert split.tag == "{http://schemas.openxmlformats.org/presentationml/2006/main}split"
            assert split.attrib == dict(orient="vert",dir="in")
            for attr, expected in (("advClick","0"),("advTm","4200"),("spd","slow"),
                                   ("{http://schemas.microsoft.com/office/powerpoint/2010/main}dur","1250")):
                assert transition.get(attr) == expected
            groups = root.findall(".//{*}spTree/{*}grpSp")
            assert len(groups) == 2
            ids = [e.attrib["id"] for e in root.findall(".//{*}cNvPr")]
            assert len(ids) == len(set(ids))
            pictures = []
            for i, group in enumerate(groups):
                picture, = group.findall("{*}pic")
                pictures.append(picture.find("{*}nvPicPr/{*}cNvPr").attrib["id"])
                nested, = group.findall("{*}grpSp")
                assert nested.find("{*}sp/{*}spPr/{*}prstGeom").get("prst") == "ellipse"
                transform = group.find("{*}grpSpPr/{*}xfrm")
                outer, inner = (transform.find("{*}"+k) for k in ("off","chOff"))
                for axis in ("x", "y"):
                    assert int(outer.get(axis)) - int(inner.get(axis)) == 24*9525*i
                assert transform.find("{*}ext").attrib == transform.find("{*}chExt").attrib
            assert [n.get("spid") for n in root.findall(".//{*}spTgt")] == pictures
            assert [n.get("filter") for n in root.findall(".//{*}animEffect")] == ["fade","fade"]
        elif name == "browser-labels.json":
            key = "labels-" + browser
            filenames = {label_cases.SOURCE} | {s+"."+ext for s in ("saved","edited") for ext in ("svg","pdf","pptx")}
            assert filenames <= files.keys()
            assert files[label_cases.SOURCE] == (office / label_cases.SOURCE).read_bytes()
            label_cases.verify_browser(files)
        elif name == "browser-embedded.json":
            key = "embedded-" + browser
            filenames = {embedded_cases.SOURCE,"saved.pptx","saved.svg","changed.pptx","edited.pptx","edited.svg"}
            assert filenames <= files.keys()
            assert files[embedded_cases.SOURCE] == (office / embedded_cases.SOURCE).read_bytes()
            embedded_cases.verify_browser(files)
        elif name == "browser-scatter.json":
            source = report["source"]
            assert source in ("scatter-axes.pptx","scatter-axes.xlsx")
            ext = source.split(".")[-1]
            key = "scatter-" + ext + "-" + browser
            assert sha(files[source]) == observed["scatter"][source]["sha256"]
            assert files[source] == (ROOT/"crates/export/tests/fixtures"/source).read_bytes()
            pixels = verify_scatter(files, ext)
            record(scatter["pixels"], key, pixels)
            filenames = {source, *pixels}
        elif name in ("browser-grid.json","browser-pictures.json","browser-anchors.json", "browser-columns.json", "browser-citations.json"):
            family = name[8:-5]
            key = family + "-" + browser
            filenames = {"writer-"+family+".docx", family+"-edited.docx", family+"-reopened.pdf"}
            if family == "anchors":
                filenames.add("anchors-parity.pdf")
            if family == "citations":
                filenames = browser_inputs.CITATION_FILES.copy()
            record(visual[family]["browsers"], browser, writers[family][0].verify(files))
        elif name in NOTE_REPORTS:
            from importlib import import_module
            stem = NOTE_REPORTS[name]
            key = stem + "-" + browser
            filenames = set(files)
            probe = import_module(stem.replace("-", "_"))
            record(note_downloads[stem], browser, probe.verify_downloads(files))
        elif name == "browser-paths.json":
            key = "paths-" + browser
            filenames = {"path.svg", "path.png"}
            verify_paths(files)
        elif name == "browser-text.json":
            import writer_text
            key = "text-" + browser
            filenames = writer_text.verify(office, report, files)
        elif name in REVIEW_REPORTS:
            family = REVIEW_REPORTS[name]
            key, group = family + "-" + browser, reviews[family]
            if family == "writer":
                validator = writer_cases
                filenames = {f"review-{mode}.docx" for mode in writer_cases.MODES}
            else:
                validator = boundary_cases
                filenames = set(boundary_cases.inputs(family))
            assert filenames <= files.keys()
            assert report["hashes"] == {file:sha(files[file]) for file in filenames}
            assert sha(files[group["source"]]) == group["source_sha256"]
            record(group, browser, {file:validator.check(files[file], file) for file in sorted(filenames)})
        elif name == "browser-spill.json":
            key = "spill-" + browser
            filenames = {stem+".xlsx" for stem in dynamic_cases.ROWS}
            assert report["hashes"] == {file:sha(files[file]) for file in filenames}
            assert sha(files["spill.xlsx"]) == spills["source_sha256"]
            record(spills, browser, dynamic_cases.browser(files))
        elif name == "browser-pivots.json":
            key = "pivots-" + browser
            source, saved = "report-pivots.xlsx", "report-pivots-browser.xlsx"
            filenames = {source, saved}
            assert sha(files[source]) == report["source_sha256"] == pivots["source_sha256"]
            assert sha(files[saved]) == report["export_sha256"]
            record(pivots, browser, pivot_cases.check(io.BytesIO(files[saved]), saved))
        elif name == "browser-series.json":
            stem = report["stem"]
            assert stem in ("linked-series","named-series","dynamic-series","index-series")
            key = stem + "-" + browser
            source, saved = stem+".xlsx", stem+"-browser.xlsx"
            filenames = {source,saved}
            assert sha(files[source]) == report["source_sha256"] == series[stem]["source_sha256"]
            assert sha(files[saved]) == report["export_sha256"]
            verify_browser_series(files[saved], stem)
        elif name == "browser-overflow.json":
            import verify_text_edges
            key = "overflow-" + browser
            filenames = verify_text_edges.FILES
            assert report["checks"] == verify_text_edges.verify(files)
        elif name in VISUAL_REPORTS:
            prefix = VISUAL_REPORTS[name]
            kind = VISUAL[prefix]
            key = kind + "-" + browser
            validator = "geometry" if prefix == BANDS else kind
            assert report["script_sha256"] == readers[validator+"_validator_sha256"]
            assert set(report["checks"]) == {prefix, prefix+"-saved", prefix+"-edited"}
            assert sha(files[prefix+".pptx"]) == decks[prefix]["source_sha256"]
            if prefix in (GEOMETRY, BANDS):
                filenames = verify_geometry_downloads(office, prefix, files, report["checks"])
            else:
                filenames = set()
                for stem, item in report["checks"].items():
                    assert item["sha256"] == sha(files[stem+".pptx"])
                    filenames.add(stem+".pptx")
                    if stem.endswith("-saved"):
                        continue
                    for field, suffix in [("pdf",".pdf"),("canvas","-canvas.png"),("thumbnail","-thumbnail.png")]:
                        assert item[field]["sha256"] == sha(files[stem+suffix]) and item[field]["samples"] == SAMPLES[prefix]
                        if prefix == PAINT:
                            assert item[field] == browser_paint(files[stem+suffix], field == "pdf", stem.endswith("-edited"))
                        assert item[field]["result"] == "matched" and item[field]["differences"] == []
                        filenames.add(stem+suffix)
            if prefix == MEDIA:
                workbook = report["workbook"]
                assert set(workbook) == {"worksheet-edited.pptx", "chart-refreshed.pptx"}
                for file, digest in workbook.items():
                    assert digest == sha(files[file])
                    filenames.add(file)
        elif name == "browser-pdf-edit.json":
            assert browser == "chromium"
            key = "pdf-edit-" + browser
            filenames = {"source.pdf", "reordered.pdf"}
            record(pdf_edits, browser, verify_pdf_exports.check_edits(report, files))
        elif name in ("browser-ocr.json", "browser-layered.json"):
            layered = name == "browser-layered.json"
            key = ("layered-" if layered else "ocr-") + browser
            assert report["script_sha256"] == sha((ROOT/"crates/frontend/assets/pdf-ocr.js").read_bytes())
            source = mixed_pdf.LAYERED if layered else mixed_pdf.SOURCE
            filenames = {source.name, "mixed-writer.json"}
            verify = mixed_pdf.check_layered if layered else mixed_pdf.check
            observed_ocr = verify(report, files)
            if collect:
                values = ocr.setdefault(browser, dict(script_sha256=report["script_sha256"]))
                values["layered" if layered else "mixed"] = observed_ocr
        else:
            assert name == "pdf-evidence.json" and browser == "chromium" and set(report["files"]) == PDFS
            assert report["script_sha256"] == sha((ROOT/"e2e/tests/verify_pdf_exports.py").read_bytes())
            assert sorted(report["controls"]) == ["page-count", "page-size", "text-order", "visibility"]
            for kind, entry in report["files"].items():
                assert entry["sha256"] == sha(files[kind+".pdf"])
                assert len(entry["pages"]) == (2 if kind in ("writer", "slides") else 1)
            key = "pdf-chromium"
            filenames = {kind+".pdf" for kind in PDFS}
        item = dict(version=report["browser_version"], exports={f: sha(files[f]) for f in sorted(filenames)})
        if name == "browser-pages.json":
            item.update(os=report["os"], dirty=report["dirty"], readers=report["readers"])
        elif name == "pdf-evidence.json":
            item.update(pymupdf=report["reader"])
        return key, item

    required = {name + "-" + browser for name in (*PAGES, *VISUAL.values(), "overflow", *reviews, *visual, *note_downloads, *background_cases.CASES, "local-text", "animation", "text", "paths", "ocr", "layered", "spill", "pivots", "labels", "embedded", "linked-series", "named-series", "dynamic-series", "index-series", "scatter-pptx", "scatter-xlsx") for browser in BROWSERS.values()}
    # The control set changes browser records only. Scope reuse to this
    # validated Office batch. Match the full payload, including JSON types
    # and attachment bytes, and check uniqueness and coverage every time.
    baseline = {}
    def validate(batch, *, collect=False):
        consumers = {}
        for name, project, report, files in batch:
            identity = (name, project, json.dumps(report), tuple(files.items()))
            if not collect and identity in baseline:
                key, item = baseline[identity]
            else:
                key, item = inspect(name, project, report, files, collect=collect)
                if collect:
                    baseline[identity] = key, item
            assert key not in consumers, key
            consumers[key] = item
        assert set(consumers) == required | {"pdf-chromium", "pdf-edit-chromium"}
        return consumers

    consumers = validate(reports, collect=True)
    for stem, downloads in note_downloads.items():
        for browser, result in downloads.items():
            visual["citations"]["browsers"][browser][stem.replace("-", "_")] = result
    return dict(result="passed", commit=readers["commit"], dirty=readers["dirty"], decks=decks, impress_transitions=transitions,
                readers=readers["readers"], reader_os=readers["os"], impress_os=observed["os"],
                consumers=consumers, masters=masters, sections=sections, text={}, **visual, native={}, ocr=ocr, pdf_edits=pdf_edits, **reviews, spills=spills, pivots=pivots, labels=labels, embedded=embedded, series=series, worksheet_values=worksheet_values, scatter=scatter, impress=observed["version"],
                page_evidence_sha256=sha((office/"page-evidence.json").read_bytes())), validate


def verify_rust(office, summary):
    path = office/"rust-tests.json"
    report = load(path)
    assert report["result"] == "passed" and report["command"] == rust.COMMAND
    assert report["commit"] == summary["commit"] and report["script_sha256"] == rust.digest(Path(rust.__file__))
    log = office/"rust-tests.log"
    assert report["log_sha256"] == rust.digest(log)
    suites = rust.parse(log.read_text(encoding="utf8"))
    assert suites == report["suites"] and rust.linked_tests(suites) == report["fixtures"]
    rust.verify_outputs(office, suites, report["outputs"])
    assert rust.repacked(office, suites) == report["repacked"]
    assert report["repacked"] == {name: {k: info[k] for k in ("source_sha256", "sha256")}
                                  for name, info in summary["schema"]["repacked"].items()}
    sources = {c["source"] for c in load(ROOT/"tests/office/capabilities.json")
               if (rust.FIXTURES/c["source"]).is_file()}
    assert sources == report["fixtures"].keys(), "Link every registered external input to a Rust test"
    for item in load(office/"evidence.json")["cases"]:
        source = item.get("source")
        assert item["sha256"] == report["outputs"][item["fixture"]]["sha256"], item["id"]
        if source in sources:
            assert item["source_sha256"] == report["fixtures"][source]["source_sha256"], item["id"]
        elif source and source != "generated":
            assert item["source_sha256"] == report["outputs"][source]["sha256"], item["id"]
    for prefix, deck in summary["decks"].items():
        entry = report["fixtures"][prefix+".pptx"]
        assert deck["source_sha256"] == entry["source_sha256"]
        deck["rust"] = dict(target=entry["target"], test=entry["test"])
    requirements = rust_requirements.verify(suites)
    for group, names in requirements.items():
        summary[group]["rust"] = names
    results = [status for suite in suites for status in suite["tests"].values()]
    summary["rust"] = dict(passed=results.count("ok"), ignored=results.count("ignored"),
                           rustc=report["rustc"], report_sha256=rust.digest(path), fixtures=report["fixtures"], outputs=report["outputs"])
    controls = []
    case = requirements["pagination"][0]
    for label in ("missing", "ignored", "duplicate"):
        changed = deepcopy(suites)
        tests = next(s["tests"] for s in changed if case in s["tests"])
        if label == "missing":
            del tests[case]
        elif label == "ignored":
            tests[case] = "ignored"
        else:
            changed.append({"tests": {case: "ok"}})
        try:
            rust_requirements.verify(changed)
        except ValueError as error:
            assert f"pagination/{case}:" in str(error)
            controls.append(f"rust-required-{label}")
        else:
            raise AssertionError(f"Accepted {label} required test")
    outputs = report["outputs"]

    def reject(label, changed, runs=suites):
        try:
            rust.verify_outputs(office, runs, changed)
            rust.repacked(office, runs)
        except AssertionError:
            controls.append(label)
        else:
            raise AssertionError(f"Rust evidence accepted {label}")

    missing = outputs.copy()
    del missing["layout-axis.xlsx"]
    reject("missing-history-output", missing)
    for label, filename, patch in (
        ("stale-generated-output", "dates-1904.xlsx", {"sha256": "0"*64}),
        ("stale-intermediate-input", "before-delete.pptx", {"sha256": "0"*64}),
        ("incorrect-office-producer", "values.xlsx", {"test": "worksheet_date_systems"}),
    ):
        reject(label, outputs | {filename: outputs[filename] | patch})
    skipped = deepcopy(suites)
    case = outputs["sorted-undo.xlsx"]["test"]
    next(s for s in skipped if case in s["tests"])["tests"][case] = "ignored"
    reject("skipped-history-producer", outputs, skipped)
    skipped = [s for s in suites if s["target"] != "tests/office_package_paths.rs"]
    reject("missing-package-paths-suite", outputs, skipped)

    # Even a successful workspace run cannot supply evidence for a skipped case.
    link = report["fixtures"][GEOMETRY+".pptx"]
    suite = next(s for s in suites if s["target"] == link["target"])
    suite["tests"][link["test"]] = "ignored"
    try:
        rust.linked_tests(suites)
    except AssertionError:
        return controls
    raise AssertionError("Ignored Rust case was counted as passing")


def screen_poster(doc, rect, edited):
    """Compare the page painting beneath Screen with its actual hit area."""
    import pymupdf
    page = doc[0]
    box = pymupdf.Rect(rect) * page.transformation_matrix
    assert page.rect.contains(box) and not box.is_empty
    images = [image["bbox"] for image in page.get_image_info()
              if pymupdf.Rect(image["bbox"]).intersects(box)]
    aligned = any(all(abs(a-b) <= 1 for a,b in zip(bounds, box, strict=True)) for bounds in images)
    pm = page.get_pixmap(annots=False)
    def samples(n, m):
        return [list(pm.pixel(int(box.x0 + (i+.5)*box.width/n), int(box.y0 + (j+.5)*box.height/m))[:3])
                for j in range(m) for i in range(n)]
    def close(colors, target):
        return all(abs(a-b) <= 5 for pixel, expected in zip(colors,target,strict=True)
                   for a,b in zip(pixel,expected,strict=True))
    # Probe the middle of each stripe in both orientations. At 1/4 and
    # 3/4 width the unrotated poster lands exactly on a colour boundary.
    rows, columns = samples(4,3), samples(4,2)
    expected = [[64,255,64],[64,64,255],[255,255,64]]
    if not edited:
        expected.reverse()
    correct = close(rows,[color for color in expected for _ in range(4)])
    full = close(columns,[[255,0,0],[0,255,0],[0,0,255],[255,255,0]]*2)
    result = "matched" if correct else "uncropped_rgb_yellow" if full else "absent" if not images else "diverged"
    return dict(result=result, aligned=aligned, image_bounds=[list(b) for b in images],
                screen_top_left=list(box), horizontal_samples=columns, vertical_samples=rows)


def verify_movie(office, reports):
    """Only decode the known, byte-identical test clip. Static PDF and playback are separate checks."""
    import pymupdf
    source = (ROOT/"crates/export/tests/fixtures/motion.mp4").read_bytes()
    files = {}
    def record(name, payload):
        assert payload == source, f"Unexpected movie bytes in {name}"
        assert name not in files
        files[name] = sha(payload)
    def package(name, data):
        with ZipFile(io.BytesIO(data)) as z:
            path, = [p for p in z.namelist() if p.startswith("ppt/media/") and p.endswith(".mp4")]
            assert z.getinfo(path).file_size == len(source)
            record(name, z.read(path))
    for suffix in ("", "-saved", "-edited"):
        stem = MEDIA + suffix
        package("office/"+stem+".pptx", (office/(stem+".pptx")).read_bytes())
        for name, project, _, attachments in reports:
            if name == "browser-media.json":
                package(project+"/"+stem+".pptx", attachments[stem+".pptx"])
    for name, project, report, attachments in reports:
        if name == "browser-media.json":
            for file in report["workbook"]:
                package(project+"/"+file, attachments[file])
    assert len(files) == 13

    # Some Impress versions write a Screen annotation instead of painting the
    # poster. Report missing streams and placement separately from pixel checks.
    # A 240 x 144 px shape at (100,110), rotated about its center, has
    # bounds (148,62)-(292,302) px. PDF uses points from the lower left.
    expected = [111, 313.5, 219, 493.5]
    annotations = {}
    for suffix in ("", "-saved", "-edited"):
        stem = MEDIA + suffix
        with pymupdf.open(office/(stem+".pdf")) as doc:
            clips = []
            for xref, _, _ in doc.page_annot_xrefs(0):
                if doc.xref_get_key(xref, "Subtype")[1] != "/Screen":
                    continue
                kind, ref = doc.xref_get_key(xref, "A/R/C/D/EF/F")
                rect = [float(v) for v in doc.xref_get_key(xref, "Rect")[1].strip("[]").split()]
                assert len(rect) == 4
                item = dict(rect=rect, embedded=kind == "xref",
                            bounds_match=all(abs(a-b) <= 1 for a, b in zip(rect, expected, strict=True)))
                item["poster"] = screen_poster(doc, rect, suffix == "-edited")
                if item["poster"]["result"] == "uncropped_rgb_yellow":
                    assert item["poster"]["aligned"]
                    # Impress places the untransformed poster immediately to
                    # the right or below the rotated shape, depending on flip.
                    misplaced = [111,205.5,291,313.5] if suffix == "-edited" else [219,385.5,399,493.5]
                    assert item["bounds_match"] or all(abs(a-b) <= 1 for a,b in zip(rect,misplaced,strict=True))
                clips.append(item)
                if kind == "xref":
                    blob = doc.xref_stream(int(ref.split()[0]))
                    record("impress/"+stem+".pdf", blob)
                    item["sha256"] = sha(blob)
            annotations[stem] = dict(expected=expected, clips=clips,
                                     result="absent" if not clips else "matched" if len(clips) == 1
                                     and clips[0]["embedded"] and clips[0]["bounds_match"]
                                     and clips[0]["poster"]["result"] == "matched" else "diverged")
    assert annotations[MEDIA] == annotations[MEDIA+"-saved"]
    args=["ffmpeg","-v","error","-xerror","-protocol_whitelist","pipe","-i","pipe:0",
          "-map","0:v:0","-frames:v","5","-pix_fmt","yuv420p","-f","rawvideo","pipe:1"]
    data=subprocess.run(args,input=source,stdout=subprocess.PIPE,timeout=20,check=True).stdout
    size=160*96*3//2
    assert len(data)==4*size
    frames=[sha(data[i:i+size]) for i in range(0,len(data),size)]
    assert len(set(frames))==4
    version=subprocess.check_output(["ffmpeg","-version"],text=True,timeout=10).splitlines()[0]
    return dict(streams=files,impress_screen=annotations,frame_sha256=frames,decoder=version)


def verify_animation_edit(office):
    """Check the imported branches independently of the exporter and GUI."""
    def read(stem):
        with ZipFile(office/(stem+".pptx")) as deck:
            return ET.fromstring(deck.read("ppt/slides/slide1.xml"))

    def targets(root):
        return [n.get("spid") for n in root.findall(".//{*}spTgt")]

    def shapes(root):
        return {shape.find("{*}spPr/{*}solidFill/{*}srgbClr").get("val"):
                shape.find("{*}nvSpPr/{*}cNvPr").get("id") for shape in root.findall(".//{*}spTree/{*}sp")}

    before, after = read("before-delete"), read("repeat")
    red, blue = "EE1122", "1133EE"
    ids = shapes(before)
    assert targets(before) == [ids[red], ids[red], ids[blue], ids[red]]
    assert [n.get("val") for n in before.findall(".//{*}tn")] == ["50", "60", "70"]
    assert shapes(after) == {red:ids[blue]}
    assert targets(after) == [ids[blue], ids[blue]]
    assert [n.get("val") for n in after.findall(".//{*}tn")] == ["50"]
    for root in (before, after):
        assert root.find(".//{*}animMotion/{*}cBhvr/{*}cTn").get("repeatCount") == "2000"

    def check_join(root):
        gate, = root.findall(".//{*}cTn[@nodeType='mainSeq']/{*}childTnLst/{*}par/{*}cTn")
        assert gate.find("{*}stCondLst/{*}cond").attrib == {"delay":"indefinite"}
        group, = gate.findall("{*}childTnLst/{*}par/{*}cTn")
        fork, scale = group.findall("{*}childTnLst/{*}par/{*}cTn")
        branches = fork.findall("{*}childTnLst/{*}par/{*}cTn")
        assert [branch.get("nodeType") for branch in branches] == ["clickEffect", "withEffect"]
        assert scale.get("nodeType") == "afterEffect"
        assert scale.find(".//{*}animScale") is not None
        assert [node.find(".//{*}animMotion/{*}cBhvr/{*}cTn").get("dur")
                for node in branches] == ["1200","800"]
        ids = shapes(root)
        assert targets(root) == [ids[red], ids[blue], ids[red]]
        condition, = scale.findall("{*}stCondLst/{*}cond")
        assert condition.attrib == {"evt":"end", "delay":"350"}
        link, = condition.findall("{*}tn")
        assert link.get("val") == fork.get("id")
        return [branch.get("id") for branch in branches]

    joined = read("join")
    for id_ in check_join(joined):
        broken = deepcopy(joined)
        broken.find(".//{*}tn").set("val", id_)
        try:
            check_join(broken)
        except AssertionError:
            continue
        raise AssertionError("Scale started from one branch instead of the container")
    expected = {
        "nested_parent": 6, "nested_by": 4, "parent_to": 3, "parent_by": 2, "motion_conflict": 3, "vectors": 7,
        "timed_push": 1, "push": 1, "transitions": 12, "copies": 2,
        **{f"{kind}_{side}": 1 for kind in ("push","wipe","cover","pull") for side in "ud"},
        "push_r": 1, "cover_l": 1, "cover_r": 1, "pull_l": 1, "pull_r": 1,
        "circle": 1, "diamond": 1, "plus": 1, "wedge": 1,
        "flip_l": 1, "flip_r": 1, "fade": 1, "zoom_in": 1, "zoom_out": 1, "newsflash": 1, "dissolve": 1, "random": 1,
        **{f"strips_{corner}": 1 for corner in ("lu","ru","ld","rd")},
        **{f"wheel_{count}": 1 for count in (1,2,3,4,8)},
        **{f"{kind}_{axis}": 1 for kind in ("blinds","checker","randomBar","comb") for axis in ("horz","vert")},
        **{f"split_{axis}_{direction}": 1 for axis in ("horz","vert") for direction in ("in","out")},
        "grouped": 3, "trigger": 6, "fraction": 1, "limited": 2, "repeat": 3,
    }
    hashes = {name:sha((office/(name+".pptx")).read_bytes()) for name in (*expected, "join", "before-delete")}
    cases = load(office/"evidence.json")["cases"]
    for name, count in expected.items():
        group = [c for c in cases if c["fixture"] == name+".pptx"]
        assert len(group) == count and len({c["id"] for c in group}) == count
        for c in group:
            assert c["result"] == "passed" and c["expected_corruption_detected"]
            assert c["sha256"] == hashes[name]
            if name == "repeat":
                assert c["source_sha256"] == hashes["before-delete"]
    return hashes


def verify_lists(office, reports):
    import writer_numbering as numbering

    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        assert report["stages"].keys() == report["geometry"].keys() == numbering.MIXED.keys()
        assert files.keys() == ({f"list-{stage}.docx" for stage in numbering.MIXED}
                                | {"list-accepted.pdf", "list-rejected.pdf"})
        stages = {}
        for stage, lines in report["stages"].items():
            rows = numbering.contents(stage)
            assert lines == [label + text for label, text in rows], (browser, stage)
            geometry = report["geometry"][stage]
            assert len(geometry) == len(rows)
            for (label, text), row in zip(rows, geometry, strict=True):
                width, gap, y0, y1, top, bottom, rtl, weight, italic, suffix, body_weight, body_italic = row
                assert width > 0 and gap >= -0.1 and y1 > y0 and abs(y0+y1-top-bottom) < bottom-top
                assert (rtl, weight, italic, body_weight, body_italic) == (
                    int(text=="item9"), 700 if "-" in label else 400, int("-" in label), 400, 0)
                assert suffix == (0 if label=="•" else 32 if label.endswith(".") else 9)
                numbering_pages.check_gap(label, text, width*0.75, gap*0.75)
            name = f"list-{stage}.docx"
            with ZipFile(io.BytesIO(files[name])) as package:
                numbering.check({p: package.read(p) for p in package.namelist()}, {"fixture": name})
            stages[stage] = dict(lines=lines, geometry=geometry, docx_sha256=sha(files[name]))
            if stage != "pending":
                data = files[f"list-{stage}.pdf"]
                page = numbering_pages.printed(data, rows, (browser, stage))
                assert not page["differences"], page
                stages[stage].update(pdf_sha256=sha(data), **page)
        browsers[browser] = dict(version=report["browser_version"], stages=stages)
    assert set(browsers) == set(BROWSERS.values())
    return browsers


def verify_breaks(office, reports):
    import pymupdf
    import writer_folios as f

    source = f.source("folio-breaks")
    f.break_document(source, "pending")
    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        assert report["stages"].keys() == f.BREAK_STAGES.keys()
        assert set(files) == {f"breaks-{stage}.{ext}" for stage in f.BREAK_STAGES for ext in ("pdf","docx")}
        stages = {}
        for stage, pages in report["stages"].items():
            package = files[f"breaks-{stage}.docx"]
            printed = files[f"breaks-{stage}.pdf"]
            marks = f.break_document(package, stage)
            with pymupdf.open(stream=printed, filetype="pdf") as pdf:
                sheets = f.break_pages(pdf, stage)["sheets"]
            assert pages == [[s["header"], s["body"]] for s in sheets], (browser, stage)
            stages[stage] = dict(revisions=marks, pages=pages, docx_sha256=sha(package), pdf_sha256=sha(printed))
        browsers[browser] = dict(version=report["browser_version"], stages=stages)
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(source), browsers=browsers)


def verify_body_counts(office, reports):
    import pymupdf
    import writer_folios

    browsers = {}
    source = (office/"parity-fields/body.docx").read_bytes()
    assert source == writer_folios.source("folio-body")
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        assert report["result"] == "passed"
        assert report["stages"] == dict(original=["06","VI"], short=["04","IV"],
                                         reloaded=["04","IV"], reopened=["04","IV"])
        assert report["bands"].keys() == report["stages"].keys()
        for stage, rows in report["bands"].items():
            short = stage != "original"
            plan = probe_parity_fields.expected("body-short" if short else "body")
            assert rows == [[["Atlas\tNΩ文Z\tEast", "left", "rgb(140, 36, 56)", 13, "700", "normal", 20, 3, 16, 18, -6],
                             ["Ledger", "right", "rgb(32, 73, 130)", 11, "400", "italic", 20, 4, 14, 12, 0],
                             str(len(plan)), "rgb(23, 108, 66)", "700", [54, 162, 282, 306], s[0], s[2],
                             list(writer_folios.MIXED.values()), 10, "700", [102,162]] for s in plan if s]
        assert set(files) == {"body-count-original.pdf", "body-count-edited.docx", "body-count-reopened.pdf"}
        with ZipFile(io.BytesIO(files["body-count-edited.docx"])) as doc:
            parts = probe_parity_fields.check_bands(doc)
            probe_parity_fields.check_saved(parts["document"], edited=True)
        pages = {}
        for stage, name in (("original", "body"), ("reopened", "body-short")):
            with pymupdf.open(stream=files[f"body-count-{stage}.pdf"], filetype="pdf") as pdf:
                expected = probe_parity_fields.expected(name, edited=stage == "reopened")
                pages[stage] = writer_folios.check_pages(pdf, expected, False, fields=True, bands=True)["sheets"]
        browsers[browser] = dict(version=report["browser_version"], labels=report["stages"], bands=report["bands"], pages=pages,
                                 sha256={name:sha(raw) for name, raw in files.items()})
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(source), browsers=browsers)


def verify_flow(reports):
    import writer_folios
    browsers = {}
    w = "{" + writer_folios.W + "}"
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        stages = report["stages"]
        assert set(stages) == {"original", "edited", "reloaded", "reopened"}
        assert stages["original"]["count"] > stages["edited"]["count"]
        assert stages["edited"] == stages["reloaded"] == stages["reopened"]
        for stage in ("original", "edited"):
            sample = stages[stage]
            count, rows, fields = sample["count"], sample["rows"], sample["fields"]
            assert not sample["faults"] and len(sample["bounds"]) == count
            assert all(79 <= top < bottom <= 401 for top, bottom in sample["bounds"])
            assert len(rows) == 32 and rows[19] == 0 and rows[7] == rows[8] == rows[9]
            whole = rows[:19] + rows[20:]
            assert whole == sorted(whole) and 2 <= whole[0] < whole[-1] <= count
            assert sample["headers"] == list(range(rows[0]+1, rows[-1]+1))
            assert len(fields) == 34 and 2 <= fields[0] <= rows[0] and fields[1] == count
            assert fields[2:20] == rows[1:19] and fields[22:] == rows[20:]
            assert rows[18] <= fields[20] < fields[21] <= rows[20]
        assert set(files) == {"flow-saved.docx"}
        data = files["flow-saved.docx"]
        with ZipFile(io.BytesIO(data)) as archive:
            body = ET.fromstring(archive.read("word/document.xml")).find(w+"body")
        assert [e.tag for e in body] == [w+s for s in ("p","tbl","p","sectPr")]
        assert body.find(".//"+w+"br") is None
        text = lambda node: "".join(t.text or "" for t in node.iter(w+"t"))
        assert text(body[0]) == " ".join(f"W{i:03}" for i in range(160,320)) + "/"
        assert text(body[2]) == "Closing"
        rows = body[1].findall(w+"tr")
        assert len(rows) == 32 and text(rows[0]) == "HeadingNumber"
        assert [i for i,r in enumerate(rows) if r.find(".//"+w+"tblHeader") is not None] == [0]
        assert [i for i,r in enumerate(rows) if r.find(".//"+w+"vMerge") is not None] == [7,8,9]
        for i, row in enumerate(rows[1:], 1):
            key = "" if i in (8,9) else f"Key{i:02}"
            assert text(row) == key + f"Line{i:02}=" + (" long"*216 if i == 19 else "")
        assert [f.attrib[w+"instr"].strip() for f in body.iter(w+"fldSimple")] == ["PAGE","NUMPAGES"] + ["PAGE"]*32
        browsers[browser] = dict(report, sha256=sha(data))
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(writer_folios.source("folio-flow")), browsers=browsers)


def flow_controls(reports):
    import writer_folios
    overlap, missing, stale, wrong_file = (deepcopy(reports) for _ in range(4))
    overlap[0][2]["stages"]["original"]["bounds"][0][1] = 409
    missing[0][2]["stages"]["original"]["headers"].pop()
    stale[0][2]["stages"]["reopened"] = stale[0][2]["stages"]["original"]
    wrong_file[0][3]["flow-saved.docx"] = writer_folios.source("folio-flow")
    for name, bad in (("margin",overlap), ("header",missing), ("reload",stale),
                      ("unedited",wrong_file), ("browser",reports[1:])):
        try:
            verify_flow(bad)
        except AssertionError:
            yield "flow-" + name
        else:
            raise AssertionError("Accepted invalid flow evidence " + name)


def verify_region(office, reports):
    import writer_folios
    source = (office/"folio-fallback.docx").read_bytes()
    writer_folios.check_fields(source, False, "folio-fallback")
    automatic = dict(symbols=dict(decimal=",",list=";"),
                     heads=["H1.235,25","H1.236,25","H1.237,25","H1.238,25","H1.239,25"],
                     feet=["Early/05,0"]*2 + ["Late/05,0"]*3)
    custom = dict(symbols=dict(decimal=".",list=","),
                  heads=["D(0.50)","D(0.25)","Dzero","D+0.25","D+0.50"],
                  feet=["R0.20/0.4","R0.40/0.4","R0.60/0.4","R0.80/0.3","R1.00/0.3"])
    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        assert report["automatic"] == report["unchanged"] == report["reopened"] == automatic
        assert report["custom"] == custom
        assert set(files) == {"fallback-saved.docx"}
        data = files["fallback-saved.docx"]
        writer_folios.check_fields(data, False, "folio-fallback", resaved=True)
        browsers[browser] = dict(report,sha256=sha(data))
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(source), browsers=browsers)


def verify_references(office, reports, sample):
    import writer_folios
    case = "folio-" + sample
    source = (office/(case+".docx")).read_bytes()
    writer_folios.check_fields(source, False, case)
    browsers = {}
    if sample=="crossrefs":
        original = split = ["Part 2.a) below","a) below","a) above","Part 2.a) above","2.a)","Leaf"]
        edited = [*original[:-1],"Lea"]
    elif sample=="references":
        original = ["Three","Orange","High","Double","3"]
        split = ["Other","Orange","High","Double","4"]
        edited = ["Other","Orange","High","Changed","4"]
        index,expected = 0,"120"
    else:
        assert sample=="ranges"
        original = split = ["below","5","20","6","4","14","above","14","4","10","92","5"]
        edited = ["below","23","20","24","4","32","above","32","40","46","92","23"]
        index,expected = 3,"20"
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        assert report["stages"] == dict(original=original, split=split,
                                        edited=edited, reloaded=edited, reopened=edited)
        name = sample+"-edited.docx"
        assert set(files) == {name}
        data = files[name]
        writer_folios.check_fields(data, True, case)
        with ZipFile(io.BytesIO(data)) as z:
            doc = ET.fromstring(z.read("word/document.xml"))
            w = "{"+writer_folios.W+"}"
            assert [br.get(w+"type") for br in doc.iter(w+"br")] == ["page"]*3
            if sample=="crossrefs":
                target, = [p for p in doc.iter(w+"p") if p.find(w+"bookmarkStart") is not None]
                assert target.find(".//"+w+"t").text == "Lea"
            else:
                cell = list(doc.iter(w+"tc"))[index]
                assert "".join(t.text or "" for t in cell.iter(w+"t")) == expected
        browsers[browser] = dict(version=report["browser_version"], stages=report["stages"], sha256=sha(data))
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(source), browsers=browsers)


def verify_folios(office, reports):
    import pymupdf
    import writer_folios

    browsers = {}
    source = (office/"folios.docx").read_bytes()
    assert source == writer_folios.source()
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        pages = report["pages"]
        assert set(pages) == {"original", "split", "reloaded", "reopened"}
        assert pages["reloaded"] == pages["reopened"] == pages["split"]
        stages = ("original", "split", "reopened")
        assert set(files) == {"folios-split.docx", *(f"folios-{s}.pdf" for s in stages)}
        writer_folios.check_source(files["folios-split.docx"], False, split=True)
        for stage in stages:
            with pymupdf.open(stream=files[f"folios-{stage}.pdf"], filetype="pdf") as pdf:
                expected = writer_folios.contents(pdf, False, split=stage != "original")
            assert pages[stage] == expected["sheets"], (browser, stage)
        browsers[browser] = dict(version=report["browser_version"], pages=pages, sha256={name:sha(raw) for name, raw in files.items()})
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(source), browsers=browsers)


def verify_transition_sounds(office, reports):
    import transition_sounds as suite
    from impress_pages import verify_sounds

    source = (office/suite.SOURCE).read_bytes()
    assert source == (ROOT/"crates/export/tests/fixtures"/suite.SOURCE).read_bytes()
    saved = verify_sounds(office, load(office/"impress-pages.json")["sounds"], load(office/"evidence.json"))
    assert saved == load(office/"page-evidence.json")["sounds"]
    original = suite.unpack(io.BytesIO(source))
    wave, = [data for name,data in original.items() if name.endswith(".wav")]
    start = dict(kind="start", name=suite.LABEL, looped=False, built_in=False,
                 url="data:audio/wav;base64,"+base64.b64encode(wave).decode())
    stop = dict(kind="stop")

    def fade(sound, timer=3000):
        return dict(effect=dict(kind="fade", through_black=False), speed=None, duration_ms=None,
                    advance_on_click=True, advance_after_ms=timer, sound=sound)

    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser
        assert report["browser_version"] and report["source"] == suite.SOURCE and report["result"] == "passed"
        assert set(files) == {suite.SOURCE, suite.EDITED} and files[suite.SOURCE] == source
        data = files[suite.EDITED]
        clip = suite.check(suite.unpack(io.BytesIO(data)), True, browser=True)
        assert report["reopened"] == [fade(start,4500), None, fade(stop), fade(start)]
        assert report["after_stop"] == fade(stop,4500)
        browsers[browser] = dict(version=report["browser_version"], sha256=sha(data), **clip)
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(source), impress=saved, browsers=browsers)


def verify_threads(office, reports):
    import thread_cases as tc
    from verify_calc_print import check_threads

    def parts(data):
        with ZipFile(io.BytesIO(data)) as z:
            assert len(z.namelist()) == len(set(z.namelist()))
            return {name:z.read(name) for name in z.namelist()}

    source, edited = "threads.xlsx", "threads-edited.xlsx"
    files = {mode+".xlsx":(office/(mode+".xlsx")).read_bytes() for mode in tc.MODES}
    assert files[source] == (ROOT/"crates/export/tests/fixtures"/source).read_bytes()
    for name, data in files.items():
        tc.check(parts(data), Path(name).stem)
    # Only the last reply's parent may change in this experiment.
    normal = parts(files[edited])
    path = "xl/threadedComments/comments1.xml"
    normal[path] = normal[path].replace(('parentId="'+tc.guid(11)).encode(), ('parentId="'+tc.guid(10)).encode())
    assert parts(files["threads-direct.xlsx"]) == normal

    readers = load(office/"evidence.json")
    assert readers["threads_validator_sha256"] == sha(Path(tc.__file__).read_bytes())
    cases = [c for c in readers["cases"] if c["check"] == "threads"]
    assert len(cases) == 12 and {c["fixture"] for c in cases} == {edited, "threads-direct.xlsx"}
    for case in cases:
        assert case["result"] == "passed" and case["expected_corruption_detected"]
        assert case["source_sha256"] == sha(files[source]) and case["sha256"] == sha(files[case["fixture"]])
    calc = load(office/"calc-evidence.json")
    saved = {item["mode"]:check_threads(office, item, calc["version"]) for item in calc["checks"]
             if item["mode"] in tc.MODES}
    assert set(saved) == set(tc.MODES) and saved == load(office/"print-evidence.json")["threads"]

    def uid(n):
        return tc.guid(n)[1:-1].lower()
    people = {uid(i):dict(display_name=name, user_id=f"user-{i}", provider_id="None")
              for i, name in tc.PEOPLE.items()}
    def message(i, person, parent=None, done=None):
        return dict(id=uid(i), person_id=uid(person), text=tc.TEXT[i], done=done,
                    created=None if parent else tc.WHEN, parent_id=uid(parent) if parent else None)
    root = message(10,1,done=True)
    root["mentions"] = [dict(id=uid(31), person_id=uid(2), start=4, length=2)]
    expected = [[dict(row=2,col=1,messages=[root, message(11,2,10), message(12,3,11)])],
                [dict(row=59,col=26,messages=[message(20,1,done=False)])]]
    browsers = {}
    for _, project, report, data in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser
        assert report["result"] == "passed" and report["browser_version"]
        assert report["people"] == people and report["threads"] == expected
        assert set(data) == {source, edited} and data[source] == files[source]
        tc.check(parts(data[edited]), "threads-edited")
        browsers[browser] = dict(version=report["browser_version"], sha256=sha(data[edited]))
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(files[source]), libreoffice=saved, browsers=browsers)


def verify_notes(office, reports):
    import note_cases
    import openpyxl
    from schema import links

    source = "sparse-structure.xlsx"
    original = (office/source).read_bytes()
    assert original == (ROOT/"crates/export/tests/fixtures"/source).read_bytes()
    note_cases.check(openpyxl.load_workbook(io.BytesIO(original)), False)
    readers = load(office/"evidence.json")
    assert readers["notes_validator_sha256"] == sha(Path(note_cases.__file__).read_bytes())
    cases = [c for c in readers["cases"] if c["check"] == "notes"]
    assert {c["id"] for c in cases} == {"XLSX.NOTES."+key for key in ("AUTHOR","ADDRESS","BLANK","PEER")}
    for case in cases:
        assert case["result"] == "passed" and case["expected_corruption_detected"]
        assert case["source_sha256"] == sha(original) and case["sha256"] == sha((office/"notes-edited.xlsx").read_bytes())

    saved = {}
    for item in load(office/"calc-evidence.json")["checks"]:
        mode = item["mode"]
        if mode in ("sparse-structure", "notes-edited"):
            assert item["sha256"] == sha((office/(mode+".xlsx")).read_bytes())
            path = office/(mode+"-lo.xlsx")
            assert item["saved_sha256"] == sha(path.read_bytes())
            note_cases.check_calc(item)
            note_cases.check(openpyxl.load_workbook(path), mode == "notes-edited")
            saved[mode] = dict(reopened=item["reopened_notes"], links=links.inspect(path), sha256=item["saved_sha256"])
    assert set(saved) == {"sparse-structure", "notes-edited"}

    actions = {"Insert row": (1, 0), "Delete row": (-1, 0),
               "Insert column": (0, 1), "Delete column": (0, -1)}
    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert report["browser"] == browser and report["browser_version"] and report["result"] == "passed"
        action = report["action"]
        assert action in actions and action not in browsers.setdefault(browser, {})
        download = action.replace(" ", "-")+".xlsx"
        assert set(files) == {source, download} and report["name"] == download and files[source] == original
        dr, dc = actions[action]
        expected = [
            [[1+dr, 1+dc, {"author":"周", "text":" 空白格\n第二行 "}],
             [59+dr, 26+dc, {"author":"Lin & Co.", "text":"Keep <0007> & text"}]],
            [[59, 26, {"author":"Pat", "text":"Same address"}]],
        ]
        if dr + dc > 0:
            expected[0].insert(0, [dr, dc, {"author":"Lin & Co.", "text":"Remove with origin"}])
        assert all(note["kind"] == "note" for sheet in report["notes"] for _, _, note in sheet)
        assert [[[row, col, dict(author=note["author"], text=note["text"])] for row, col, note in sheet]
                for sheet in report["notes"]] == expected
        book = openpyxl.load_workbook(io.BytesIO(files[download]))
        assert book.sheetnames == ["Sparse", "Unchanged"]
        actual = [[[cell.row-1,cell.column-1,dict(author=cell.comment.author,text=cell.comment.text)]
                   for row in sheet for cell in row if cell.comment] for sheet in book]
        assert actual == expected, (browser, action, actual)
        browsers[browser][action] = dict(version=report["browser_version"], sha256=sha(files[download]), notes=actual)
    assert set(browsers) == set(BROWSERS.values())
    assert all(results.keys() == actions.keys() for results in browsers.values())
    return dict(source_sha256=sha(original), libreoffice=saved, browsers=browsers)


def check_pattern_geometry(office):
    """Check strokes beyond the patch and lost detail between fixed probes."""
    from impress_pages import pattern_patches
    from office_comparison import Difference
    import background_cases
    import pymupdf
    from tempfile import TemporaryDirectory
    original = office/"patterns.pdf"
    edited = office/"patterns-edited.pdf"
    geometry = background_cases.pattern_geometry(original)
    assert geometry == background_cases.pattern_geometry(edited), "Changed Impress pattern strokes"
    with TemporaryDirectory(dir=office.parent) as work:
        changed = Path(work)/"extra-line.pdf"
        with pymupdf.open(edited) as pdf:
            pdf[0].draw_line((140,130), (203,219), color=(1,0,0))
            pdf.save(changed)
        sample = background_cases.CASES["patterns"].pixels
        baseline = sample(edited.read_bytes())
        assert sample(changed.read_bytes()) == baseline
        altered = background_cases.pattern_geometry(changed)
        assert altered[0]["line_sha256"] != geometry[0]["line_sha256"]
        assert altered[1:] == geometry[1:]
        for number, fill in ((1, (0, 0, 1)), (55, (1, 1, 1))):
            masked = Path(work)/f"masked-{number}.pdf"
            with pymupdf.open(edited) as pdf:
                pdf[number-1].draw_rect((19, 19, 93, 93), color=None, fill=fill)
                pdf.save(masked)
            if number == 1 and all(rgb == [0, 0, 255] for rgb in baseline[0]):
                # On Impress 26.8 every point was already blue on this page.
                assert sample(masked.read_bytes()) == baseline
            try:
                pattern_patches(masked)
            except Difference as error:
                expected = (dict(field="solid fill", expected=False, actual=True) if number == 1
                            else dict(field="RGB", expected=(0,0,255), actual=(255,255,255)))
                assert error.details == dict(file=masked.name, stage="pixels", page=number,
                                             clip_pt=[20,20,92,92], **expected), error
            else:
                raise AssertionError(f"Accepted masked pattern {number}")
    return geometry


def chart_title_fonts(office, samples):
    """Follow only the title glyphs, not other charts or the slide's own title."""
    import pymupdf
    evidence = {}
    for name, item in samples.items():
        deck, pdf = (office / (name + ext) for ext in (".pptx", ".pdf"))
        assert rust.digest(deck) == item["sha256"] and rust.digest(pdf) == item["pdf_sha256"]
        with ZipFile(deck) as archive:
            part, = [n for n in archive.namelist() if n.endswith("/charts/chart1.xml")]
            chart = ET.fromstring(archive.read(part))
            title = chart.find("{*}chart/{*}title/{*}tx/{*}rich")
            text = "".join(t.text for t in title.findall(".//{*}t"))
            assert text == "收入对比 Revenue"
            defaults = {t.tag.split("}")[-1]: t.attrib["typeface"]
                        for t in title.findall(".//{*}defRPr/*") if "typeface" in t.attrib}
            assert defaults == ({"latin": "Arial", "ea": "Arial"} if name.endswith("-edited") else {})
        with pymupdf.open(pdf) as doc:
            # Impress can emit spaces separately before the Chinese glyphs.
            chars = [(c, s["font"]) for b in doc[2].get_text("dict")["blocks"]
                     for line in b.get("lines", []) for s in line["spans"]
                     for c in s["text"] if not c.isspace()]
        rendered = "".join(c for c, _ in chars)
        title_text = text.replace(" ", "")
        assert rendered.count(title_text) == 1, (name, rendered)
        start = rendered.index(title_text)
        runs = []
        for c, face in chars[start:start+len(title_text)]:
            assert face
            script = "latin" if c.isascii() else "ea"
            if not runs or (runs[-1]["script"], runs[-1]["pdf_face"]) != (script, face):
                runs.append(dict(script=script, pdf_face=face, text=""))
            runs[-1]["text"] += c
        evidence[name] = dict(page=3, part=part, title=text, explicit_defaults=defaults, runs=runs)
    return evidence


def verify(office, browser, dotnet, *, uno_python=None, soffice=None):
    # Reject stale SDK inputs before starting any Writer readback session.
    schema = load(office/"schema-results.json")
    checked_schema = schema_evidence(office, schema)
    coverage, reader_controls = reader_coverage.verify(office)
    sessions = run_checks.lifecycle_evidence(office)
    import verify_filters
    filters, controls = verify_filters.verify_archive(office)
    reader_controls.extend(controls)
    events = [json.loads(line) for line in (office/"uno-calc.jsonl").read_bytes().splitlines()]
    for label, change in (
        ("clock", dict(elapsed_ms=-1)), ("launcher", dict(launcher=-1)),
        ("child", dict(members=[1])), ("status", dict(status=1)),
        ("unsignalled", dict(children=[*events[-1].get("children", []), dict(pid=-1, signalled=False)])),
        ("stage", dict(stage="accepted")),
        ("application", dict(children=[*events[-1].get("children", []),
                                      dict(pid=-1, name="soffice.bin", code=1, signalled=True)]))
    ):
        try:
            run_checks.verify_lifecycle("calc", [*events[:-1], dict(events[-1], **change)])
        except ValueError:
            reader_controls.append("uno-"+label)
        else:
            raise AssertionError("Undetected UNO trace change: " + label)
    runs = []
    reports, notes, threads, sounds = [], [], [], []
    folios, breaks, font_reports, lists = [], [], [], []
    body_reports, count_reports, logical_reports = [], [], []
    special = {
        **{record: [] for record in REFERENCE_REPORTS},
        "browser-tables.json": [],
        "browser-flow.json": [],
        "browser-region.json": [],
        "browser-body-count.json": count_reports,
        "browser-tabs.json": body_reports,
        "browser-section-downloads.json": [],
        "browser-row-heights.json": [],
        "browser-vertical-tabs.json": [],
        **{record: [] for record in TEXT_FLOW_REPORTS},
        "browser-logical.json": logical_reports,
        "browser-list.json": lists,
        "browser-fonts.json": font_reports, "browser-breaks.json": breaks, "browser-folios.json": folios,
        "browser-notes.json": notes, "browser-threads.json": threads, "browser-sounds.json": sounds,
    }
    inputs = browser_inputs.Inputs()
    for entry in attachments(browser, runs, inputs):
        special.get(entry[0], reports).append(entry)
    inputs_summary, browser_controls = inputs.verify()
    all_reports = reports + [entry for group in special.values() for entry in group]
    expected_downloads = browser_inputs.package_names()
    packages = browser_packages(all_reports, expected_downloads)
    browser_controls.extend(download_controls(packages, expected_downloads))
    summary, check_reports = check(office, reports)
    summary["schema"] = checked_schema
    summary["browser_inputs"] = inputs_summary
    summary["reader_checks"] = coverage
    summary["uno_sessions"] = sessions
    summary["filter_readback"] = filters
    import font_readback
    summary["fonts"], controls = font_readback.collect(office/"font-readback", font_reports, uno_python, soffice)
    assert summary["fonts"]["source_sha256"] == inputs_summary["fixtures"]["fonts.docx"]["sha256"]
    browser_controls.extend(controls)
    import body_tabs, logical_indents, vertical_readback
    summary["logical_indents"] = logical_indents.verify(office, logical_reports)
    assert summary["logical_indents"]["source_sha256"] == inputs_summary["fixtures"]["strict-logical.docx"]["sha256"]
    import row_heights
    from importlib import import_module
    text_flow_controls = {}
    for record, stem in TEXT_FLOW_REPORTS.items():
        key = stem.replace("-", "_")
        probe = import_module(key)
        group = special[record]
        summary[key] = probe.verify(office, group)
        summary[key]["libreoffice"] = probe.collect(office/(stem+"-readback"), group, uno_python, soffice)
        assert summary[key]["source_sha256"] == inputs_summary["fixtures"][stem+".docx"]["sha256"]
        text_flow_controls.update(probe.controls(group))
    row_reports = special["browser-row-heights.json"]
    summary["row_heights"] = row_heights.verify(office, row_reports)
    assert summary["row_heights"]["source_sha256"] == inputs_summary["fixtures"]["writer-row-heights.docx"]["sha256"]
    vertical_reports = special["browser-vertical-tabs.json"]
    summary["vertical_tabs"] = body_tabs.verify_vertical(office, vertical_reports)
    summary["vertical_tabs"]["libreoffice"] = vertical_readback.verify(office)
    assert summary["vertical_tabs"]["source_sha256"] == inputs_summary["fixtures"]["writer-vertical-tabs.docx"]["sha256"]
    summary["body_tabs"] = body_tabs.verify(office, body_reports)
    assert summary["body_tabs"]["source_sha256"] == inputs_summary["fixtures"]["writer-body-tabs.docx"]["sha256"]
    summary["lists"] = dict(browsers=verify_lists(office, lists))
    lost_italic = deepcopy(lists)
    lost_italic[0][2]["geometry"]["pending"][1][8] = 0
    stray_space = deepcopy(lists)
    stray_space[0][2]["geometry"]["pending"][3][9] = 32
    shifted_rtl = deepcopy(lists)
    shifted_rtl[0][2]["geometry"]["pending"][9][0] -= 8
    skipped_stop = deepcopy(lists)
    lost_origin = deepcopy(lists)
    # Preserve glyph width and non-overlap. Only the selected stop is wrong.
    for broken, i, pt in ((skipped_stop, 10, 60), (lost_origin, 16, 72)):
        row = broken[0][2]["geometry"]["pending"][i]
        row[1] += pt/0.75 - row[0]
        row[0] = pt/0.75
    overlap = deepcopy(lists)
    overlap[0][2]["geometry"]["accepted"][12][1] = -3
    stale_list = deepcopy(lists)
    stale_list[0][2]["stages"]["accepted"].pop()
    early_list = deepcopy(lists)
    early_list[0][3]["list-pending.docx"] = lists[0][3]["list-rejected.docx"]
    wrong_list = deepcopy(lists)
    wrong_list[0][3]["list-accepted.pdf"] = lists[0][3]["list-rejected.pdf"]
    summary["breaks"] = verify_breaks(office, breaks)
    assert summary["breaks"]["source_sha256"] == inputs_summary["fixtures"]["folio-breaks.docx"]["sha256"]
    import break_readback
    summary["breaks"]["libreoffice"], controls = break_readback.collect(
        office/"break-readback", breaks, uno_python, soffice)
    browser_controls.extend(controls)
    summary["inline_breaks"], controls = break_readback.collect_inline(
        office/"inline-break-readback", uno_python, soffice)
    assert summary["inline_breaks"]["source_sha256"] == inputs_summary["fixtures"]["folio-break-flow.docx"]["sha256"]
    browser_controls.extend(controls)
    accepted_early = deepcopy(breaks)
    accepted_early[0][3]["breaks-pending.docx"] = breaks[0][3]["breaks-accepted.docx"]
    wrong_break = deepcopy(breaks)
    wrong_break[0][3]["breaks-rejected.pdf"] = breaks[0][3]["breaks-accepted.pdf"]
    missed_break = deepcopy(breaks)
    missed_break[0][2]["stages"]["accepted"] = breaks[0][2]["stages"]["partial"]
    summary["body_counts"] = verify_body_counts(office, count_reports)
    assert summary["body_counts"]["source_sha256"] == inputs_summary["fixtures"]["folio-body.docx"]["sha256"]
    wrong_total = deepcopy(count_reports)
    wrong_total[0][2]["stages"]["original"] = ["05", "V"]
    missing_bar = deepcopy(count_reports)
    missing_bar[0][2]["bands"]["short"][-1][-1].pop()
    wrong_face = deepcopy(count_reports)
    wrong_face[1][2]["bands"]["reopened"][0][8][2] = "Arial"
    moved_tab = deepcopy(count_reports)
    moved_tab[0][2]["bands"]["reloaded"][0][5][1] += 8
    displaced_band = deepcopy(count_reports)
    displaced_band[0][2]["bands"]["reopened"][-1][1][1] = "left"
    stale_count = deepcopy(count_reports)
    stale_count[0][3]["body-count-reopened.pdf"] = count_reports[0][3]["body-count-original.pdf"]
    import nested_tables, note_fields, note_tables, writer_citations
    for variant in writer_citations.OFFSETS:
        summary["citations"][variant+"_readback"] = writer_citations.floating_readback(
            office/f"note-{variant}-readback", reports, uno_python, soffice, variant)
    field_report, controls = note_fields.collect(office/"note-fields-readback", reports, uno_python, soffice)
    summary["citations"]["note_fields"] = field_report
    browser_controls.extend(controls)
    note_report = note_tables.collect(office/"note-tables-readback", reports, uno_python, soffice)
    summary["citations"]["note_tables"] = note_report
    browser_controls.extend(note_tables.story_controls(note_report["cases"]))
    browser_controls.extend(note_tables.border_controls(office/"note-tables-readback"))
    tables = special["browser-tables.json"]
    nested = summary["nested_tables"] = nested_tables.verify(tables)
    assert nested["source_sha256"] == inputs_summary["fixtures"]["folio-tables.docx"]["sha256"]
    browser_controls.extend(nested_tables.controls(tables))
    nested["libreoffice"] = nested_tables.collect(office/"tables-readback", tables, uno_python, soffice)
    flows = special["browser-flow.json"]
    summary["editor_flow"] = verify_flow(flows)
    assert summary["editor_flow"]["source_sha256"] == inputs_summary["fixtures"]["folio-flow.docx"]["sha256"]
    browser_controls.extend(flow_controls(flows))
    regions = special["browser-region.json"]
    summary["region"] = verify_region(office, regions)
    assert summary["region"]["source_sha256"] == inputs_summary["fixtures"]["folio-fallback.docx"]["sha256"]
    stale = deepcopy(regions)
    stale[0][2]["unchanged"] = stale[0][2]["custom"]
    for fault, evidence in (("missing-browser",regions[1:]),("retroactive-locale",stale)):
        try:
            verify_region(office, evidence)
        except AssertionError:
            browser_controls.append(f"region-{fault}")
        else:
            raise AssertionError(f"Accepted {fault} in Writer field preferences")
    for record, sample in REFERENCE_REPORTS.items():
        records = special[record]
        summary[sample] = verify_references(office, records, sample)
        assert summary[sample]["source_sha256"] == inputs_summary["fixtures"][f"folio-{sample}.docx"]["sha256"]
        replay = deepcopy(records)
        replay[0][2]["stages"]["reopened"] = replay[0][2]["stages"]["split"]
        for fault, evidence in (("missing-browser",records[1:]),("stale-reimport",replay)):
            try:
                verify_references(office, evidence, sample)
            except AssertionError:
                browser_controls.append(f"{sample}-{fault}")
            else:
                raise AssertionError(f"Accepted {fault} for {sample}")
    summary["folios"] = verify_folios(office, folios)
    stale_reload = deepcopy(folios)
    stale_reload[0][2]["pages"]["reloaded"][5]["header"] = "Verso8"
    wrong_paper = deepcopy(folios)
    wrong_paper[0][2]["pages"]["original"][4]["size"] = [432,324]
    wrong_export = deepcopy(folios)
    wrong_export[0][3]["folios-reopened.pdf"] = folios[0][3]["folios-original.pdf"]
    summary["sounds"] = verify_transition_sounds(office, sounds)
    bad_stop = deepcopy(sounds)
    bad_stop[0][2]["reopened"][2]["sound"] = None
    bad_loop = deepcopy(sounds)
    bad_loop[0][3]["transition-sounds-edited.pptx"] = (office/"transition-sounds-edited.pptx").read_bytes()
    summary["threads"] = verify_threads(office, threads)
    stale = deepcopy(threads)
    stale[0][2]["threads"][0][0]["messages"][2]["parent_id"] = None
    swapped = deepcopy(threads)
    swapped[0][3]["threads-edited.xlsx"] = (office/"threads-direct.xlsx").read_bytes()
    summary["notes"] = verify_notes(office, notes)
    stale_notes = deepcopy(notes)
    stale_notes[0][2]["notes"][1][0][2]["author"] = "Wrong author"
    replaced = deepcopy(notes)
    replaced[0][3][notes[0][2]["name"]] = notes[0][3]["sparse-structure.xlsx"]
    import embedded_cases
    def check_embedded(folder, observed):
        return embedded_cases.verify_observations(
            folder, observed, load(folder/"evidence.json"), lambda path:sha(path.read_bytes()))

    bad_row = deepcopy(summary["embedded"]["libreoffice"])
    bad_row["embedded-formulas-edited.pptx"]["selected"][0] = 53
    bad_column = deepcopy(summary["embedded"]["libreoffice"])
    bad_column["embedded-formulas-saved.pptx"]["reselected"][1] = 20
    bad_window = deepcopy(summary["embedded"]["libreoffice"])
    bad_window["embedded-formulas-saved.pptx"]["reselected"][2] = 30
    import impress_pages
    observations = load(office/"impress-pages.json")
    rendered = load(office/"page-evidence.json")
    fonts = {name: impress_pages.check_document(office, name, item)
             for name, item in observations["checks"].items()}
    assert summary["impress_os"] and summary["impress"]

    def verify_faces(office, recorded):
        assert fonts == recorded, "Impress font evidence differs from PDF text"

    verify_faces(office, rendered["fonts"])
    summary["impress_fonts"] = fonts

    def verify_note_anchors(office, observed):
        writer_citations.check_anchors(observed, True)

    stale_notes_anchor = deepcopy(summary["citations"]["libreoffice"]["citations-edited"])
    a, b = stale_notes_anchor["footnotes"]
    a["text"], b["text"] = b["text"], a["text"]
    stale_face = deepcopy(fonts)
    stale_face["pages-portrait-edited"][0][0]["pdf_face"] = "unrelated-face"
    def verify_vertical_native(office, files):
        assert vertical_readback.observations(office) == files

    stale_vertical = deepcopy(summary["vertical_tabs"]["libreoffice"]["files"])
    stale_vertical["vertical-tabs-edited.docx"]["layout"]["anchors_pt"][2][1] += 12
    wrong_cell = deepcopy(summary["vertical_tabs"]["libreoffice"]["files"])
    wrong_cell["writer-vertical-tabs.docx"]["direction_changes"].append(
        dict(cell=1, mode=None, expected="tbRl"))
    evidence_controls = {
        "shifted-native-vertical-stop": (verify_vertical_native, stale_vertical),
        "misplaced-native-cell-direction": (verify_vertical_native, wrong_cell),
        **body_tabs.controls(body_reports),
        **row_heights.controls(row_reports),
        **text_flow_controls,
        **body_tabs.vertical_controls(vertical_reports),
        **logical_indents.controls(logical_reports),
        "stale-pdf-face": (verify_faces, stale_face),
        "transposed-footnotes": (verify_note_anchors, stale_notes_anchor),
        "stale-index-row": (check_embedded, bad_row),
        "stale-index-window": (check_embedded, bad_window),
        "stale-reselected-column": (check_embedded, bad_column),
        "missing-list-browser": (verify_lists, lists[1:]),
        "overlapping-list-label": (verify_lists, overlap),
        "list-label-lost-italic": (verify_lists, lost_italic),
        "list-label-extra-space": (verify_lists, stray_space),
        "list-label-rtl-tab": (verify_lists, shifted_rtl),
        "list-skipped-fourth-stop": (verify_lists, skipped_stop),
        "list-lost-grid-origin": (verify_lists, lost_origin),
        "missing-list-line": (verify_lists, stale_list),
        "premature-list-rejection": (verify_lists, early_list),
        "wrong-list-print": (verify_lists, wrong_list),
        "missing-break-browser": (verify_breaks, breaks[1:]),
        "premature-break-acceptance": (verify_breaks, accepted_early),
        "break-rejected-at-wrong-position": (verify_breaks, wrong_break),
        "missing-accepted-page": (verify_breaks, missed_break),
        "body-count-ignored-blank": (verify_body_counts, wrong_total),
        "body-count-stale-print": (verify_body_counts, stale_count),
        "misaligned-inherited-footer": (verify_body_counts, displaced_band),
        "missing-running-bar": (verify_body_counts, missing_bar),
        "wrong-running-face": (verify_body_counts, wrong_face),
        "moved-running-tab": (verify_body_counts, moved_tab),
        "missing-folio-browser": (verify_folios, folios[1:]),
        "stale-header-on-reload": (verify_folios, stale_reload),
        "wrong-blank-sheet-size": (verify_folios, wrong_paper),
        "unsplit-after-reimport": (verify_folios, wrong_export),
        "missing-sound-browser": (verify_transition_sounds, sounds[1:]),
        "missing-stop-action": (verify_transition_sounds, bad_stop),
        "unchanged-loop": (verify_transition_sounds, bad_loop),
        "missing-threads-browser": (verify_threads, threads[1:]),
        "wrong-reply-parent": (verify_threads, stale),
        "swapped-threads-download": (verify_threads, swapped),
        "missing-notes-action": (verify_notes, notes[1:]),
        "wrong-notes-author": (verify_notes, stale_notes),
        "unshifted-notes": (verify_notes, replaced),
    }
    for label, (validate, changed) in evidence_controls.items():
        try:
            validate(office, changed)
        except AssertionError:
            continue
        raise AssertionError("Accepted inconsistent Office evidence: " + label)
    import background_cases
    for kind, suite in background_cases.CASES.items():
        samples = observations[kind]
        assert samples[kind]["sha256"] == sha(suite.source.read_bytes())
        colors = impress_pages.verify_background(office, suite, samples)
        assert colors == rendered[kind]
        if kind == "patterns":
            colors = colors["samples"]
        summary[kind] = dict(impress_differences=suite.differences(colors),
                             sha256={k:s["sha256"] for k,s in samples.items()})
        if kind == "patterns":
            summary[kind]["impress_patches"] = rendered[kind]["patches"]
            summary[kind]["impress_geometry"] = check_pattern_geometry(office)
            browser_controls.extend(("impress-pattern-extra-line", "impress-pattern-masked",
                                     "impress-pattern-wrong-base"))
        if kind == "schemes":
            before = suite.pixels((office/"schemes.pdf").read_bytes(), original=True)
            summary[kind]["impress_source_differences"] = suite.differences(before, original=True)
            assert not summary[kind]["impress_source_differences"]
        if kind == "formats":
            edited = suite.pixels((office/"formats-edited.pdf").read_bytes())
            summary[kind]["impress_edited_differences"] = suite.differences(edited)
            assert not summary[kind]["impress_edited_differences"]
    maps = background_cases.CASES["maps"]
    colors = impress_pages.verify_map_text(office, maps)
    assert colors == rendered["maps_text"]
    summary["maps"]["impress_text_differences"] = maps.text_differences(colors)
    samples = observations["local_text"]
    local = impress_pages.verify_local_text(office, samples)
    assert local == rendered["local_text"]
    shapes = samples["render-audit"]["first"]["shapes"]
    assert [(s["points"], s["bold"]) for s in shapes] == [(30,True),(21,False),(22.5,False),(21,True)]
    assert all(s["font"] == "Microsoft YaHei" and s["color"] == 0x16324F for s in shapes)
    summary["local_text"] = dict(local, chart_titles=chart_title_fonts(office, samples),
                                 sha256={k:s["sha256"] for k,s in samples.items()})
    altered = deepcopy(samples)
    altered["render-audit-edited"]["first"]["shapes"][0]["points"] = 31
    try:
        impress_pages.verify_local_text(office, altered)
    except AssertionError:
        pass
    else:
        raise AssertionError("Unexpected local font size accepted")
    import writer_pagination
    pagination = writer_pagination.verify(office)
    assert pagination == load(office/"pagination.json")
    for name, digest in pagination["sha256"].items():
        if name.endswith(".docx") and name in inputs_summary["fixtures"]:
            assert digest == inputs_summary["fixtures"][name]["sha256"], ("pagination input", name)
    summary["pagination"] = pagination
    summary["pagination"]["pdf_fonts"] = {
        name: pdf_fonts.inspect((office / name).read_bytes(), digest)
        for name, digest in summary["pagination"]["sha256"].items() if name.endswith(".pdf")
    }
    summary["first_runs"] = runs
    summary["animation"] = verify_animation_edit(office)
    import variant_evidence
    summary["variants"] = variant_evidence.verify(office)
    assert summary["variants"] == load(office/"checks-variants.json")["variants"]
    summary["repacked_pages"] = repacked_pages.evidence(office, summary["schema"]["repacked"])
    summary["numbering_pages"] = numbering_pages.evidence(office)
    tabs = load(office/"numbering-tabs/report.json")
    summary["numbering_tabs"] = probe_list_tabs.evidence(office, tabs)
    shifted = deepcopy(tabs)
    shifted["cases"]["move-direct"]["actual_pt"] += 6
    swapped = deepcopy(tabs)
    swapped["cases"]["move-level"]["sdk"] = tabs["cases"]["baseline"]["sdk"]
    wrong_grid = deepcopy(tabs)
    wrong_grid["cases"]["grid-32"]["item16_pt"] += 1
    replayed = deepcopy(tabs)
    replayed["cases"]["grid-32"]["syntra"]["reopened"] = tabs["cases"]["grid-36"]["syntra"]["reopened"]
    parity = load(office/"parity-fields/report.json")
    summary["parity_fields"] = probe_parity_fields.evidence(office, parity)
    printed = office/"parity-fields/syntra"
    browser_controls.extend(probe_parity_fields.saved_controls(printed/"body.docx"))
    browser_controls.extend(probe_parity_fields.print_controls(printed/"body-reopened.pdf"))
    browser_controls.extend(probe_parity_fields.tab_controls(printed))
    changed_grid = deepcopy(parity)
    changed_grid["cases"]["running-grid72"]["reopened"] = parity["cases"]["running-grid64"]["reopened"]
    replayed_header = deepcopy(parity)
    replayed_header["cases"]["body"]["libreoffice_reopened"] = parity["cases"]["body"]["libreoffice"]
    counted = deepcopy(parity)
    counted["cases"]["odd"]["original"]["sheets"][0]["header"] = "P[III]/6-S4!"
    misplaced = deepcopy(parity)
    misplaced["cases"]["even-short"]["reopened"] = parity["cases"]["even"]["reopened"]
    for name, probe, broken in (
        ("altered-tab-position", probe_list_tabs, shifted),
        ("wrong-tab-package", probe_list_tabs, swapped),
        ("altered-tab-grid", probe_list_tabs, wrong_grid),
        ("wrong-tab-reopen", probe_list_tabs, replayed),
        ("running-grid-substitution", probe_parity_fields, changed_grid),
        ("running-original-as-reopened", probe_parity_fields, replayed_header),
        ("parity-blank-in-count", probe_parity_fields, counted),
        ("parity-wrong-reopen", probe_parity_fields, misplaced),
    ):
        try:
            probe.evidence(office, broken)
        except AssertionError:
            browser_controls.append(name)
        else:
            raise AssertionError("Accepted invalid Writer evidence: " + name)
    summary["schema"].update(validate_packages(dotnet, packages, office))
    assert summary["schema"]["font_source"]["sha256"] == summary["fonts"]["source_sha256"]
    for row in summary["schema"]["font_switches"]:
        assert row["sha256"] == summary["fonts"]["browsers"][BROWSERS[row["project"]]]["switch_sha256"]
    assert summary["schema"]["break_source"]["sha256"] == summary["breaks"]["source_sha256"]
    grid, = [r for r in summary["schema"]["pagination"] if r["name"] == "note-grid-tall.docx"]
    assert grid["sha256"] == inputs_summary["fixtures"][grid["name"]]["sha256"]
    for stem in browser_inputs.GENERATED_DOCX:
        key = stem.replace("-", "_") + "_source"
        assert summary["schema"][key]["sha256"] == inputs_summary["fixtures"][stem+".docx"]["sha256"]
    assert summary["schema"]["tables_source"]["sha256"] == nested["source_sha256"]
    assert summary["schema"]["flow_source"]["sha256"] == summary["editor_flow"]["source_sha256"]
    assert summary["schema"]["inline_break_source"]["sha256"] == inputs_summary["fixtures"]["folio-break-flow.docx"]["sha256"]
    schema_controls = []
    def reject_schema(label, mutate):
        stale = deepcopy(schema)
        mutate(stale)
        try:
            schema_evidence(office, stale)
        except AssertionError:
            schema_controls.append("schema-"+label)
        else:
            raise AssertionError("Accepted corrupt schema evidence: "+label)

    for label, name in (("source", "strict.docx"), ("sheet", "strict-edited.xlsx"),
                        ("slides", "vectors.pptx"), ("standard-input", "motion-parent.pptx")):
        reject_schema(label, lambda data, name=name: next(row for row in data["packages"]
                      if row["name"] == name).update(sha256="0"*64))
    reject_schema("validator", lambda data: data["scripts"].update({"verify.py": "0"*64}))
    reject_schema("repacked", lambda data: data["repacked"][0].update(sha256="0"*64))
    reject_schema("missing-version", lambda data: next(row for row in data["packages"]
                  if row["name"] == "grouped-1904.xlsx")["checks"].pop("Office2021"))
    reject_schema("pattern-preset-missing", lambda data: data["pattern_presets"].pop())
    reject_schema("statistic-path", lambda data: next(row for row in data["packages"]
                  if row["name"] == "strict-invalid-statistic.xlsx")["checks"]["Office2021"][0].update(location="/"))
    reject_schema("style-direction-missing", lambda data: data["rotated_text_source"]["checks"]["Office2016"].pop())
    reject_schema("style-direction-misplaced", lambda data: data["rotated_text_source"]["checks"]["Office2021"][0]
                  .update(part="/word/document.xml"))
    reject_schema("units-missing", lambda data: data["unit_controls"].pop("strict-indent"))
    reject_schema("units-attribute", lambda data: next(row for row in data["packages"]
                  if row["name"] == "strict-units.docx")["checks"]["Office2016"][0].update(location="/w:body[1]"))
    reject_schema("units-prefix", lambda data: next(row for row in data["repacked"]
                  if row["name"] == "strict-units.xlsx")["checks"]["Office2021"][0].update(
                      location="/xdr:wsDr[1]/xdr:oneCellAnchor[1]/xdr:pic[1]/xdr:blipFill[1]/a:srcRect[1]"))
    reject_schema("units-extra", lambda data: next(row for row in data["packages"]
                  if row["name"] == "strict-units.xlsx")["checks"]["Office2021"].append({}))
    reject_schema("units-hidden", lambda data: next(row for row in data["packages"]
                  if row["name"] == "strict-units.pptx")["checks"].update(Office2019=[]))
    reject_schema("filter-input", lambda data: data["filter_comparison"][0].update(sha256="0"*64))
    reject_schema("filter-sdk", lambda data: data["filter_comparison"][0].update(sdk="3.5.1.0"))
    reject_schema("filter-order", lambda data: data["filter_comparison"][-1]["checks"].update(Office2019=[]))
    producer_controls = verify_rust(office, summary)
    summary["libreoffice_inputs"], input_controls = libreoffice_inputs.verify(office, summary["rust"]["outputs"], pagination)
    browser_inputs.link(inputs_summary["fixtures"], summary["rust"]["fixtures"], summary["libreoffice_inputs"]["operations"])
    summary["decks"][MEDIA]["video"]=verify_movie(office,reports)
    # Python considers True == 1. A JSON number cannot certify the control.
    numeric_flag = deepcopy(reports)
    deck = next(r for n, _, r, _ in numeric_flag if n == "browser-pages.json")
    case = next(c for c in deck["cases"] if c["source"] == deck["source"])
    assert case["expected_corruption_detected"] is True
    case["expected_corruption_detected"] = 1
    changed = deepcopy(reports)
    pages = {entry["source"]: files for name, _, entry, files in changed if name == "browser-pages.json"}
    pages["pages-standard.pptx"]["pages-standard.pptx"] = pages["pages-portrait.pptx"]["pages-portrait.pptx"]
    stale_source = deepcopy(reports)
    next(files for name, _, _, files in stale_source if "pages-portrait.pptx" in files)["pages-portrait.pptx"] += b"x"
    stale_pdf = deepcopy(reports)
    next(files for name, _, _, files in stale_pdf if name == "pdf-evidence.json")["writer.pdf"] += b"x"
    stale_bands = deepcopy(reports)
    band_report, band_files = next((r, f) for n, _, r, f in stale_bands if n == "browser-bands.json")
    original = band_files["merged-bands-thumbnail.png"]
    band_files["merged-bands-edited-thumbnail.png"] = original
    band_report["checks"]["merged-bands-edited"]["thumbnail"]["sha256"] = sha(original)
    stale_canvas = deepcopy(reports)
    next(files for name, _, _, files in stale_canvas if name == "browser-geometry.json")["nested-geometry-canvas.png"] += b"x"
    stale_paint = deepcopy(reports)
    next(files for name, _, _, files in stale_paint if name == "browser-paint.json")["paint-limits-edited-thumbnail.png"] += b"x"
    stale_media=deepcopy(reports)
    next(files for name, _, _, files in stale_media if name == "browser-media.json")["media-turns-edited.pptx"] += b"x"
    stale_book = deepcopy(reports)
    next(files for name, _, _, files in stale_book if name == "browser-media.json")["chart-refreshed.pptx"] += b"x"
    # Both series export identical displayed values. Swap the workbook and
    # refresh its hash so that only the independent name/area checks catch it.
    wrong_index = deepcopy(reports)
    project, entry, files = next((proj, meta, data) for _, proj, meta, data in wrong_index
                                 if "index-series-browser.xlsx" in data)
    replacement = next(data["dynamic-series-browser.xlsx"] for _, proj, _, data in wrong_index
                       if proj == project and "dynamic-series-browser.xlsx" in data)
    files["index-series-browser.xlsx"] = replacement
    entry["export_sha256"] = sha(replacement)
    stale_dynamic = deepcopy(reports)
    dynamic = next(files for _, _, _, files in stale_dynamic if "dynamic-series-browser.xlsx" in files)
    dynamic["dynamic-series-browser.xlsx"] = dynamic["dynamic-series.xlsx"]
    stale_series = deepcopy(reports)
    next(files for _, _, _, files in stale_series if "linked-series-browser.xlsx" in files)["linked-series-browser.xlsx"] += b"x"
    stale_names = deepcopy(reports)
    named = next(files for _, _, _, files in stale_names if "named-series-browser.xlsx" in files)
    named["named-series-browser.xlsx"] = named["named-series.xlsx"]
    stale_scatter = deepcopy(reports)
    xlsx = next(files for name, _, report, files in stale_scatter
                if name == "browser-scatter.json" and report["source"].endswith(".xlsx"))
    xlsx["saved.png"] = xlsx["source.png"]
    stale_embedded = deepcopy(reports)
    embedded = next(files for name, _, _, files in stale_embedded if name == "browser-embedded.json")
    embedded["edited.pptx"] = embedded["saved.pptx"]
    stale_labels = deepcopy(reports)
    labels = next(files for name, _, _, files in stale_labels if name=="browser-labels.json")
    labels["edited.svg"] = labels["saved.svg"]
    stale_label_pdf = deepcopy(reports)
    labels = next(files for name, _, _, files in stale_label_pdf if name=="browser-labels.json")
    labels["edited.pdf"] = labels["saved.pdf"]
    stale_pivot = deepcopy(reports)
    report, files = next((r,f) for n,_,r,f in stale_pivot if n=="browser-pivots.json")
    files["report-pivots-browser.xlsx"] = files["report-pivots.xlsx"]
    report["export_sha256"] = report["source_sha256"]
    stale_spill = deepcopy(reports)
    report, files = next((r,f) for n,_,r,f in stale_spill if n=="browser-spill.json")
    files["spill-restored.xlsx"] = files["spill-blocked.xlsx"]
    report["hashes"]["spill-restored.xlsx"] = sha(files["spill-restored.xlsx"])
    def substitute_review(family, prefix, mode):
        changed = deepcopy(reports)
        report, files = next((r, f) for n, _, r, f in changed if n == f"browser-{family}.json")
        name = f"{prefix}-accepted.docx"
        files[name] = files[f"{prefix}-{mode}.docx"]
        report["hashes"][name] = sha(files[name])
        return changed

    stale_writer = substitute_review("writer", "review", "rejected")
    # Identical visible paragraphs, but three unresolved marks in place of zero.
    stale_edges = substitute_review("edges", "edges", "partial")
    moved_anchor = deepcopy(reports)
    report, files = next((r, f) for n, _, r, f in moved_anchor if n == "browser-boundaries.json")
    filename = "boundaries-accepted.docx"
    moved = io.BytesIO()
    with ZipFile(io.BytesIO(files[filename])) as src, ZipFile(moved, "w") as dst:
        for part in src.namelist():
            data = src.read(part)
            if part == "word/document.xml":
                # Preserve author, text, marker counts and all comment IDs.
                # Move just the endpoint from "Be" to the end of "Beta".
                end = b'<w:commentRangeEnd w:id="10"/><w:r><w:commentReference w:id="10"/></w:r>'
                assert data.count(end) == 1 and b">ta</w:t></w:r>" in data
                data = data.replace(end, b"").replace(b">ta</w:t></w:r>", b">ta</w:t></w:r>"+end, 1)
            dst.writestr(part, data)
    files[filename] = moved.getvalue()
    report["hashes"][filename] = sha(files[filename])
    def change_ocr(name, page, change):
        # Change the OCR request and persisted paragraphs in lockstep. The
        # fixture oracle must still detect the error.
        altered = deepcopy(reports)
        report, files = next((r, f) for n, _, r, f in altered if n == name)
        lines = report["pages"][page].splitlines()
        update = change(lines)
        assert update != lines
        report["pages"][page] = "\n".join(update)
        body = json.loads(files["mixed-writer.json"])
        begin = 0
        for i in range(page):
            begin += len(report["pages"][i].splitlines()) + 1
        body[begin:begin+len(lines)] = [
            dict(body[begin], runs=[dict(body[begin]["runs"][0], text=line)]) for line in update
        ]
        files["mixed-writer.json"] = json.dumps(body).encode()
        return altered

    missing_break = deepcopy(reports)
    files = next(f for n, _, _, f in missing_break if n == "browser-ocr.json")
    paragraphs = json.loads(files["mixed-writer.json"])
    assert paragraphs.pop(1)["type"] == "PageBreak"
    files["mixed-writer.json"] = json.dumps(paragraphs).encode()
    displaced = deepcopy(reports)
    report = next(r for n, _, r, _ in displaced if n == "browser-pdf-edit.json")
    report["placements"][1][0] += 30
    unrotated = deepcopy(reports)
    files = next(f for n, _, _, f in unrotated if n == "browser-pdf-edit.json")
    import pymupdf
    with pymupdf.open(stream=files["reordered.pdf"], filetype="pdf") as doc:
        doc[0].set_rotation(0)
        files["reordered.pdf"] = doc.tobytes()
    def change_text(ext, old, new):
        altered = deepcopy(reports)
        report, files = next((r, f) for n, _, r, f in altered if n == "browser-text.json")
        name = "final." + ext
        assert files[name].count(old) == 1
        files[name] = files[name].replace(old, new)
        report["hashes"][name] = sha(files[name])
        return altered

    def change_package(old, new, family="grid", filename=None, *, member=None):
        filename = filename or family+"-edited.docx"
        altered = deepcopy(reports)
        report, files = next((r,f) for n, _, r, f in altered if n == "browser-"+family+".json" and filename in f)
        replaced = io.BytesIO()
        count = 0
        with ZipFile(io.BytesIO(files[filename])) as src, ZipFile(replaced, "w") as dst:
            for part in src.namelist():
                data = src.read(part)
                if member is None or part == member:
                    count += data.count(old)
                    data = data.replace(old, new)
                dst.writestr(part, data)
        assert count > 0
        files[filename] = replaced.getvalue()
        if family == "overflow":
            report["checks"]["digests"][filename] = sha(files[filename])
        if family == "pages":
            # Keep attachment digests consistent to exercise semantic comparison.
            for case in report["cases"]:
                if case["fixture"] == filename:
                    case["sha256"] = sha(files[filename])
        return altered

    def stale_markers(variant, previous):
        altered = deepcopy(reports)
        files = next(f for n, _, _, f in altered if n == "browser-citations.json")
        files[f"citations-{variant}.pdf"] = files[f"citations-{previous}.pdf"]
        return altered

    def note_field_change(old, new):
        return change_package(old, new, "note-fields", member="word/footnotes.xml")

    def note_change(old, new, stage="edited"):
        return change_package(old, new, "note-tables", f"note-tables-{stage}.docx")

    def stale_note_print(stage="direct", prefix="note-tables"):
        altered = deepcopy(reports)
        files = next(f for n, _, _, f in altered if n == f"browser-{prefix}.json")
        wrong = {"direct":"reopened","grid":"direct","pending":"grid","accepted":"rejected","rejected":"accepted",
                 "reopened":"original"}
        files[f"{prefix}-{stage}.pdf"] = files[f"{prefix}-{wrong[stage]}.pdf"]
        return altered

    def damage_note_pdf(filename, action):
        altered = deepcopy(reports)
        files = next(f for n, _, _, f in altered if filename in f)
        raw = files[filename]
        with pymupdf.open(stream=raw, filetype="pdf") as doc:
            page = doc[0]
            if action == "split":
                doc.new_page()
            elif action == "unlink":
                page = doc[1]
                link, = [l for l in page.get_links() if l["nameddest"] == "writer-footnote-2"]
                page.delete_link(link)
            elif action in ("hide-double", "hide-dash", "solid-dash"):
                rgb = (35,112,150) if action == "hide-double" else (138,81,44)
                rect = next(line["rect"] for line in page.get_drawings()
                            if line["fill"] and tuple(round(v*255) for v in line["fill"]) == rgb)
                if action == "solid-dash":
                    mid = (rect.x0+rect.x1)/2
                    page.draw_line((mid,rect.y0), (mid,rect.y1), width=rect.width, color=tuple(v/255 for v in rgb))
                else:
                    page.draw_rect(rect+(-1,-1,1,1), color=None, fill=(1,1,1))
            elif action == "move-row":
                label, = page.search_for("NestedRow")
                center, = page.search_for("Center")
                page.add_redact_annot(label)
                page.apply_redactions()
                page.insert_text((center.x0, label.y1), "NestedRow")
                assert len(page.search_for("NestedRow")) == 1
            elif action == "swap":
                first, last = [a for a in page.get_links() if "uri" in a]
                first["uri"], last["uri"] = last["uri"], first["uri"]
                page.update_link(first)
                page.update_link(last)
            else:
                assert action == "mask"
                if filename == "citations-reopened.pdf":
                    frame = writer_citations.check_pdf(raw)["badges"]["FirstNote"]
                elif filename in ("citations-floating.pdf", "citations-offset.pdf"):
                    variant = Path(filename).stem.removeprefix("citations-")
                    label = "FirstNote" if variant == "offset" else "LastNote"
                    frame = writer_citations.check_pdf(raw, floating=writer_citations.OFFSETS[variant])["badges"][label]
                elif filename == "note-fields-reopened.pdf":
                    frame, = page.search_for("72")
                else:
                    x,y,w,h = note_tables.check_pdf(raw)["Foot"]["inner"]["crop"]
                    frame = (x, y, x+w, y+h)
                page.draw_rect(frame, color=None, fill=(1,1,1))
            files[filename] = doc.tobytes()
        return altered

    shifted_link = deepcopy(reports)
    grid_files = next(f for n, _, _, f in shifted_link if n == "browser-grid.json")
    with pymupdf.open(stream=grid_files["grid-reopened.pdf"], filetype="pdf") as doc:
        page = doc[0]
        link, = page.get_links()
        link["from"] += (0, 40, 0, 40)
        page.update_link(link)
        grid_files["grid-reopened.pdf"] = doc.tobytes()

    hidden_picture = deepcopy(reports)
    pics = next(f for n, _, _, f in hidden_picture if n == "browser-pictures.json")
    with pymupdf.open(stream=pics["pictures-reopened.pdf"], filetype="pdf") as doc:
        page = doc[1]
        link, = page.get_links()
        page.draw_rect(link["from"],fill=(1,1,1),overlay=True)
        pics["pictures-reopened.pdf"] = doc.tobytes()

    def move_anchor_pdf(filename, number, offset):
        changed = deepcopy(reports)
        files = next(f for n, _, _, f in changed if n=="browser-anchors.json")
        with pymupdf.open(stream=files[filename],filetype="pdf") as doc:
            page = doc[number]
            link, = page.get_links()
            x,y = offset
            link["from"] += (x,y,x,y)
            page.update_link(link)
            files[filename] = doc.tobytes()
        return changed

    hidden_row = deepcopy(reports)
    files = next(f for n, _, _, f in hidden_row if n=="browser-anchors.json")
    with pymupdf.open(stream=files["anchors-parity.pdf"],filetype="pdf") as doc:
        page = doc[13]
        rect, = page.search_for("Row3")
        page.draw_rect(rect + (-1,-1,1,1), color=None, fill=(1,1,1))
        files["anchors-parity.pdf"] = doc.tobytes()

    shifted_column = deepcopy(reports)
    columns = next(f for n, _, _, f in shifted_column if n=="browser-columns.json")
    with pymupdf.open(stream=columns["columns-reopened.pdf"],filetype="pdf") as doc:
        page = doc[1]
        label, = page.search_for("Bravo")
        page.add_redact_annot(label)
        page.apply_redactions()
        page.insert_text((label.x0, label.y1 + 14), "Bravo")
        columns["columns-reopened.pdf"] = doc.tobytes()

    open_path = deepcopy(reports)
    path_files = next(f for n, _, _, f in open_path if n == "browser-paths.json")
    path_files["path.svg"] = path_files["path.svg"].replace(b' Z"', b'"')
    def altered_canvas(stem, index, color):
        altered = deepcopy(reports)
        record = next(r for n, _, r, _ in altered if n == f"browser-{stem}.json")
        record["canvas"][0][index] = color
        return altered

    def overpaint(stem, page, color, rect=None):
        altered = deepcopy(reports)
        files = next(f for n, _, _, f in altered if n == f"browser-{stem}.json")
        filename = f"{stem}-edited.pdf"
        with pymupdf.open(stream=files[filename], filetype="pdf") as doc:
            doc[page].draw_rect(rect or doc[page].rect, color=None, fill=color)
            files[filename] = doc.tobytes()
        return altered

    def paint_copy():
        altered = deepcopy(reports)
        record, files = next((r, f) for n, _, r, f in altered if n == "browser-paint.json")
        return altered, record["checks"], files

    def swap_paint(field):
        # Swap the PNGs together with their correct digests and sample counts.
        # Only checking the pixels against each stage can distinguish them.
        altered, checks, files = paint_copy()
        edited = PAINT + "-edited"
        before, after = (stem + "-" + field + ".png" for stem in (PAINT, edited))
        files[before], files[after] = files[after], files[before]
        a, b = checks[PAINT], checks[edited]
        a[field], b[field] = b[field], a[field]
        return altered

    def damage_overflow(name, *, swap_direction=False):
        altered = deepcopy(reports)
        report, files = next((r, f) for n, _, r, f in altered if n == "browser-overflow.json")
        if name.endswith(".pdf"):
            with pymupdf.open(stream=files[name], filetype="pdf") as doc:
                # Hide the end of line 513 but keep the printed reference.
                doc[0].draw_rect(pymupdf.Rect(244, 54, 256, 72), color=None, fill=(1, 1, 1))
                files[name] = doc.tobytes()
        else:
            image = pymupdf.Pixmap(files[name])
            if swap_direction:
                # Spoof both the RTL line and the reference using the LTR
                # pair. Neither mask equality nor the digest can detect it.
                for top in (72, 136):
                    for y in range(top, top + 24):
                        for x in range(240):
                            image.set_pixel(780 + x, y, image.pixel(520 + x, y))
                report["checks"]["thumbnail"]["rtl"] = report["checks"]["thumbnail"]["ltr"]
            else:
                image.set_pixel(270, 102, (0, 0, 0, 255)[:image.n])
            files[name] = image.tobytes("png")
        report["checks"]["digests"][name] = sha(files[name])
        return altered

    def damage_ellipsis(edited, x, y, width, height):
        altered, checks, files = paint_copy()
        stem = PAINT + ("-edited" if edited else "")
        name = stem+".pdf"
        with pymupdf.open(stream=files[name], filetype="pdf") as doc:
            rect = pymupdf.Rect(x, y, x+width, y+height) * .75
            doc[0].draw_rect(rect, color=None, fill=(1,1,1))
            files[name] = doc.tobytes()
        # Update the digest too. Detection must depend on the actual ink.
        checks[stem]["pdf"]["sha256"] = sha(files[name])
        return altered

    def recolor_text():
        altered = deepcopy(reports)
        files = next(f for n, _, _, f in altered if n == "browser-maps.json")
        with pymupdf.open(stream=files["maps-edited.pdf"], filetype="pdf") as doc:
            page = doc[0]
            page.clean_contents()
            stream, = page.get_contents()
            data = doc.xref_stream(stream)
            assert data.count(b"BT") == 1
            doc.update_stream(stream, data.replace(b"BT", b"BT\n1 0 0 rg\n"))
            files["maps-edited.pdf"] = doc.tobytes()
        return altered

    corrupt = {
        "map-text-pdf": recolor_text(),
        "scheme-alpha": change_package(b'alphaMod val="50000"', b'alphaMod val="25000"', "schemes", "schemes-edited.pptx"),
        "scheme-fixed": change_package(b'srgbClr val="4F81BD"', b'srgbClr val="38BDF8"', "schemes", "schemes-edited.pptx"),
        "scheme-chart": change_package(b'lumMod val="65000"', b'lumMod val="32000"', "schemes", "schemes-edited.pptx"),
        "scheme-canvas": altered_canvas("schemes", 7, [255,255,255]),
        "scheme-pdf": overpaint("schemes", 0, (1,1,1), pymupdf.Rect(215,400,235,425)),
        "format-scale": change_package(b'sx="50000"', b'sx="100000"', "formats", "formats-edited.pptx"),
        "format-canvas": altered_canvas("formats", 4, [255,255,255]),
        "format-pdf": overpaint("formats", 2, (1,0,0)),
        "map-master": change_package(b'accent1="accent2"', b'accent1="accent5"', "maps", "maps-edited.pptx"),
        "map-reset": change_package(b'<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>', b'', "maps", "maps-edited.pptx"),
        "map-canvas": altered_canvas("maps", 1, [255,255,255]),
        "map-pdf": overpaint("maps", 1, (1,1,1), pymupdf.Rect(14,14,22,22)),
        "tile-crop": change_package(b'l="-50000"', b'l="-20000"', "tiles", "tiles-edited.pptx"),
        "tile-flip": change_package(b'flip="xy"', b'flip="x"', "tiles", "tiles-edited.pptx"),
        "tile-period": change_package(b'sx="46875"', b'sx="25000"', "tiles", "tiles-edited.pptx"),
        # Reproduce the former red bleed at slide coordinate (40,120).
        "tile-clip-pdf": overpaint("tiles", 0, (1,0,0), pymupdf.Rect(26,86,34,94)),
        "tile-clip-canvas": altered_canvas("tiles", 0, [255,0,0]),
        "pattern-canvas": altered_canvas("patterns", 1, [255,255,255]),
        "pattern-pdf": overpaint("patterns", 2, (0,1,0)),
        "pattern-direction": change_package(b'prst="upDiag"', b'prst="dnDiag"', "patterns", "patterns-edited.pptx"),
        "gradient-canvas": altered_canvas("gradients", 1, [255,255,255]),
        "gradient-pdf": overpaint("gradients", 1, (1,1,1)),
        "gradient-stop": change_package(b'pos="30000"', b'pos="20000"', "gradients", "gradients-edited.pptx"),
        "gradient-focus": change_package(b'l="25000"', b'l="24000"', "gradients", "gradients-edited.pptx"),
        "master-text": change_package(b'val="1E7145"', b'val="304050"', "pages", "pages-portrait-edited.pptx"),
        "master-body": change_package(b'sz="2100"', b'sz="1700"', "pages", "pages-portrait-edited.pptx"),
        "master-font": change_package(b'typeface="+mj-lt"', b'typeface="Georgia"', "pages", "pages-portrait-edited.pptx"),
        "explicit-false": change_package(b'b="0"', b'b="1"', "pages", "pages-portrait-edited.pptx"),
        "paragraph-level": change_package(b'<a:pPr lvl="1"', b'<a:pPr lvl="0"', "pages", "pages-portrait-edited.pptx"),
        "layout-child": change_package(b'x="285750" y="142875"', b'x="95250" y="142875"', "pages", "pages-portrait-edited.pptx"),
        "layout-rotation": change_package(b'rot="5400000"', b'rot="0"', "pages", "pages-portrait-saved.pptx"),
        "layout-group-frame": change_package(b'chExt cx="1143000"', b'chExt cx="571500"', "pages", "pages-portrait-edited.pptx"),
        "master-drawing": change_package(b'val="127DA8"', b'val="CD653B"', "pages", "pages-portrait-edited.pptx"),
        "layout-drawing": change_package(b'val="CD653B"', b'val="127DA8"', "pages", "pages-portrait-edited.pptx"),
        "layout-visibility": change_package(b'showMasterSp="0"', b'showMasterSp="1"', "pages", "pages-portrait-edited.pptx"),
        "master-color": change_package(b'val="DAF3DA"', b'val="FCFAF2"', "pages", "pages-portrait-edited.pptx"),
        "explicit-page-color": change_package(b'val="FDF0CE"', b'val="E0EFFA"', "pages", "pages-portrait-edited.pptx"),
        "master-unused-layout": change_package(b'id="2147483666"', b'id="2147483667"', "pages", "pages-portrait-edited.pptx"),
        "master-inheritance": change_package(b'x="1190625"', b'x="1047750"', "pages", "pages-portrait-edited.pptx"),
        "section-name": change_package(b'Q&amp;A', b'QA', "pages", "pages-standard-edited.pptx"),
        "section-member": change_package(b'<p14:sldId id="280"/>', b'<p14:sldId id="913"/>', "pages", "pages-portrait-edited.pptx"),
        "transition-auto": change_package(b'advTm="4200"', b'advTm="0"', "animation", "group-copy.pptx"),
        "transition-orientation": change_package(b'orient="vert"', b'orient="horz"', "animation", "group-copy.pptx"),
        "motion-copy-endpoint": change_package(b'L 0.125 -0.25 E', b'L 0.155 -0.29 E', "animation", "motion-copy.pptx"),
        "motion-copy-center": change_package(b'rCtr x="-5000"', b'rCtr x="5000"', "animation", "motion-copy.pptx"),
        "parent-rebased-twice": change_package(b'L 0.35 -0.06667 E', b'L 0.525 0.30 E', "animation", "parent-grouped.pptx"),
        "parent-group-target": change_package(b'<p:spTgt spid="8"', b'<p:spTgt spid="7"', "animation", "parent-grouped.pptx"),
        "parent-stale-path": change_package(b'L 0.35 -0.06667 E', b'L 0.36875 -0.03333 E', "animation", "parent-copy.pptx"),
        "parent-lost-offset": change_package(b'x="9500"', b'x="27000"', "animation", "parent-copy.pptx"),
        "parent-double-end": change_package(b'<p:from ', b'<p:by x="-5000" y="10000"/><p:from ', "animation", "parent-copy.pptx"),
        "motion-copy-angle": change_package(b'rAng="2700000"', b'rAng="0"', "animation", "motion-copy.pptx"),
        "animation-copy-stale-id": change_package(b'spTgt spid="9"', b'spTgt spid="4"', "animation", "group-copy.pptx"),
        "local-ninth": change_package(b'<a:lvl9pPr algn="ctr"', b'<a:lvl9pPr algn="r"', "local-text", "render-audit-edited.pptx"),
        "local-level": change_package(b'<a:pPr lvl="0"', b'<a:pPr lvl="8"', "local-text", "render-audit-edited.pptx"),
        "local-notes": change_package(b'local text defaults', b'missing note', "local-text", "render-audit-edited.pptx"),
        "theme-accent": change_package(b'val="38BDF8"', b'val="336699"', "animation", "renumbered.pptx"),
        "theme-paragraph": change_package(b'val="tx1"', b'val="accent1"', "animation", "renumbered.pptx"),
        "animation-stale-id": change_package(b'spTgt spid="3"', b'spTgt spid="4"', "animation", "renumbered.pptx"),
        "anchor-obscured-text": hidden_row,
        "anchor-wrong-box": move_anchor_pdf("anchors-reopened.pdf", 1, (-25,0)),
        "anchor-logical-parity": move_anchor_pdf("anchors-parity.pdf", 9, (-273,-192)),
        "anchor-swapped-margin": move_anchor_pdf("anchors-reopened.pdf", 13, (-390,-318)),
        "columns-extra-line": shifted_column,
        "columns-wrong-gap": change_package(b'w:space="480"',b'w:space="580"',"columns"),
        "columns-as-page": change_package(b'w:type="column"',b'w:type="page"',"columns"),
        "columns-lost-width": change_package(b'w:w="6600"',b'w:w="6000"',"columns"),
        "anchor-wrong-origin": change_package(b'relativeFrom="margin"',b'relativeFrom="page"',"anchors"),
        "anchor-missing-contour": change_package(b'x="10800" y="21600"',b'x="21600" y="21600"',"anchors"),
        "anchor-behind-text": change_package(b'behindDoc="1"',b'behindDoc="0"',"anchors"),
        "pictures-blank-pdf": hidden_picture,
        "pictures-anchor-shift": change_package(b">1371600<",b">914400<","pictures"),
        "pictures-crop": change_package(b'l="20000" t="10000"',b'l="10000" t="10000"',"pictures"),
        "pictures-link": change_package(b"example.org/Floating",b"example.org/Inline","pictures"),
        "notes-offset-sign-x": change_package(b">-457200<", b">457200<", "citations", "citations-offset.docx", member="word/footnotes.xml"),
        "notes-offset-sign-y": change_package(b">-152400<", b">152400<", "citations", "citations-offset.docx", member="word/endnotes.xml"),
        "notes-offset-covered": damage_note_pdf("citations-offset.pdf", "mask"),
        "notes-offset-reset": stale_markers("offset", "floating"),
        "notes-float-lost": stale_markers("floating", "reopened"),
        "notes-float-covered": damage_note_pdf("citations-floating.pdf", "mask"),
        "notes-float-offset": change_package(b">1371600<", b">127000<", "citations", "citations-floating.docx", member="word/footnotes.xml"),
        "notes-float-origin": change_package(b'relativeFrom="paragraph"', b'relativeFrom="line"', "citations", "citations-floating.docx", member="word/endnotes.xml"),
        "notes-hidden-picture": damage_note_pdf("citations-reopened.pdf", "mask"),
        "notes-stale-markers": stale_markers("symbols", "reopened"),
        "notes-swiss-run": change_package(b'val="fr-CH"', b'val="fr-FR"', "citations", "citations-regional.docx"),
        "notes-belgian-default": change_package(b'val="fr-BE"', b'val="fr-FR"', "citations", "citations-regional.docx"),
        "notes-regional-labels": stale_markers("regional", "words"),
        "notes-portuguese-default": change_package(b'val="pt-PT"', b'val="pt-BR"', "citations", "citations-portuguese.docx"),
        "notes-portuguese-labels": stale_markers("portuguese", "regional"),
        "notes-korean-default": change_package(b'val="ko-KR"', b'val="en-GB"', "citations", "citations-korean.docx"),
        "notes-turkish-run": change_package(b'val="tr-TR"', b'val="vi-VN"', "citations", "citations-korean.docx"),
        "notes-korean-labels": stale_markers("korean", "turkish"),
        "notes-turkish-labels": stale_markers("turkish", "vietnamese"),
        "notes-vietnamese-labels": stale_markers("vietnamese", "korean"),
        "notes-serbian-script": change_package(b'val="sr-Cyrl-RS"', b'val="sr-Latn-RS"', "citations", "citations-serbian.docx", member="word/document.xml"),
        "notes-swedish-default": change_package(b'val="sv-SE"', b'val="da-DK"', "citations", "citations-swedish.docx", member="word/styles.xml"),
        "notes-azerbaijani-labels": stale_markers("azerbaijani", "swedish"),
        "notes-czech-override": change_package(b'val="ro-MD"', b'val="cs-CZ"', "citations", "citations-czech.docx", member="word/document.xml"),
        "notes-bengali-default": change_package(b'val="bn-BD"', b'val="mr-IN"', "citations", "citations-bengali.docx", member="word/styles.xml"),
        "notes-czech-labels": stale_markers("czech", "words"),
        "notes-bengali-labels": stale_markers("bengali", "hindi"),
        "notes-estonian-override": change_package(b'val="hy-AM"', b'val="et-EE"', "citations", "citations-estonian.docx", member="word/document.xml"),
        "notes-armenian-labels": stale_markers("armenian", "estonian"),
        "notes-georgian-override": change_package(b'val="nn-NO"', b'val="ka-GE"', "citations", "citations-georgian.docx", member="word/document.xml"),
        "notes-latvian-default": change_package(b'val="lv-LV"', b'val="ka-GE"', "citations", "citations-latvian.docx", member="word/styles.xml"),
        "notes-albanian-labels": stale_markers("albanian", "estonian"),
        "notes-icelandic-labels": stale_markers("icelandic", "albanian"),
        "notes-sami-labels": stale_markers("sami", "icelandic"),
        "notes-irish-labels": stale_markers("irish", "albanian"),
        "notes-welsh-labels": stale_markers("welsh", "irish"),
        "notes-faroese-labels": stale_markers("faroese", "welsh"),
        "notes-bosnian-script": stale_markers("bosnian-cyrillic", "bosnian"),
        "notes-nynorsk-labels": stale_markers("nynorsk", "georgian"),
        "notes-persian-default": change_package(b'val="fa-AF"', b'val="fa-IR"', "citations", "citations-persian.docx", member="word/styles.xml"),
        "notes-hindi-labels": stale_markers("hindi", "serbian"),
        "notes-ukrainian-default": change_package(b'val="uk"', b'val="de"', "citations", "citations-ukrainian.docx"),
        "notes-ukrainian-labels": stale_markers("ukrainian", "words"),
        "notes-ukrainian-language": change_package(b'val="uk-UA"', b'val="en-GB"', "citations", "citations-ukrainian.docx"),
        "notes-word-labels": stale_markers("words", "custom"),
        "notes-run-language": change_package(b'val="es-MX"', b'val="fr-FR"', "citations", "citations-words.docx"),
        "notes-custom-labels": stale_markers("custom", "symbols"),
        "notes-custom-format": change_package(b'format="[A]"', b'format="[a]"', "citations", "citations-custom.docx"),
        "notes-format": change_package(b'val="chicago"', b'val="decimal"', "citations", "citations-symbols.docx"),
        "notes-swapped-links": damage_note_pdf("citations-reopened.pdf", "swap"),
        "grid-moved-annotation": shifted_link,
        "note-review-duplicate-id": note_change(b'<w:del w:id="5"', b'<w:del w:id="1"', "pending"),
        "note-review-author": note_change(b'w:id="6" w:author="', b'w:id="6" w:author="Other', "pending"),
        "note-review-deleted-link": note_change(b'>Link</w:delText>', b'>Lost</w:delText>', "pending"),
        "note-review-old-header": note_change(b'>itle</w:delText>', b'>itle?</w:delText>', "pending"),
        "note-review-inserted-memo": note_change(b'>Idea</w:t>', b'>Copy</w:t>', "pending"),
        "note-review-accepted-link": note_change(b'>Page</w:t>', b'>Link</w:t>', "accepted"),
        "note-review-rejected-link": note_change(b'>Link</w:t>', b'>Page</w:t>', "rejected"),
        "note-review-old-pending-print": stale_note_print("pending"),
        "note-review-old-accepted-print": stale_note_print("accepted"),
        "note-review-old-rejected-print": stale_note_print("rejected"),
        "note-fields-wrong-bookmark": note_field_change(b'REF Rate', b'REF Cost'),
        "note-fields-shared-sequence": note_field_change(b'SEQ Ticket', b'SEQ Other'),
        "note-fields-table-reference": note_field_change(b'= A1 * 3', b'= B1 * 3'),
        "note-fields-page-condition": note_field_change(b'> 9</w:instrText>', b'> 8</w:instrText>'),
        "note-fields-unmarked": note_field_change(b'w:dirty="true"', b'w:dirty="false"'),
        "note-fields-wrong-nested-field": note_field_change(b'>PAGE</w:instrText>', b'>NUMPAGES</w:instrText>'),
        "note-fields-stale-print": stale_note_print("reopened", "note-fields"),
        "note-fields-covered-formula": damage_note_pdf("note-fields-reopened.pdf", "mask"),
        "note-fields-missing-link": damage_note_pdf("note-fields-reopened.pdf", "unlink"),
        "note-table-changed-color": note_change(b'w:color="237096"', b'w:color="237095"', "direct"),
        "note-table-lost-cancellation": note_change(b'<w:right w:val="nil"/>', b'', "edited"),
        "note-table-merged-border": note_change(b'<w:bottom w:val="thick"', b'<w:bottom w:val="thinThickSmallGap"', "grid"),
        "note-table-nested-border": note_change(b'w:val="dashed" w:sz="7"', b'w:val="dashed" w:sz="8"', "accepted"),
        "note-table-stale-merge": note_change(b'<w:vMerge/>', b'<w:vMerge w:val="restart"/>', "grid"),
        "note-table-inner-text": note_change(b'NestedRow', b'LostRow', "grid"),
        "note-table-width": note_change(b'<w:gridCol w:w="2280"/>', b'<w:gridCol w:w="1080"/>', "grid"),
        "note-table-lost-cell": note_change(b'Lower', b'', "grid"),
        "note-table-stale-print": stale_note_print("grid"),
        "note-table-hidden-double": damage_note_pdf("note-tables-reopened.pdf", "hide-double"),
        "note-table-hidden-dash": damage_note_pdf("note-tables-grid.pdf", "hide-dash"),
        "note-table-solid-dash": damage_note_pdf("note-tables-direct.pdf", "solid-dash"),
        "note-table-shifted-row": damage_note_pdf("note-tables-grid.pdf", "move-row"),
        "note-edit-stale-header": note_change(b"EndTitle", b"EndHeader", "direct"),
        "note-edit-stale-cell": note_change(b"FootWest", b"FootLeft", "direct"),
        "note-edit-no-italic": note_change(b'<w:i/><w:u w:val="single"/>', b'<w:i w:val="0"/><w:u w:val="single"/>', "direct"),
        "note-edit-no-underline": note_change(b'<w:i/><w:u w:val="single"/>', b'<w:i/><w:u w:val="none"/>', "direct"),
        "note-edit-stale-link": note_change(b"LastLink", b"LastNote", "direct"),
        "note-edit-stale-plain": note_change(b"SecondMemo", b"SecondNote", "direct"),
        "note-edit-stale-trailer": note_change(b"EndFinal", b"EndAfter", "direct"),
        "note-edit-reused-pdf": stale_note_print(),
        "note-grid-extra-page": damage_note_pdf("note-tables-reopened.pdf", "split"),
        "note-grid-hidden-image": damage_note_pdf("note-tables-reopened.pdf", "mask"),
        "note-grid-swapped-links": damage_note_pdf("note-tables-reopened.pdf", "swap"),
        "note-grid-span": note_change(b'<w:gridSpan w:val="2"', b'<w:gridSpan w:val="1"'),
        "note-grid-vertical": note_change(b'<w:vMerge/>', b'<w:vMerge w:val="restart"/>'),
        "note-grid-header": note_change(b'<w:tblHeader/>', b'<w:tblHeader w:val="0"/>'),
        "note-grid-inner-width": note_change(b'<w:gridCol w:w="2040"', b'<w:gridCol w:w="1040"'),
        "note-grid-second-id": note_change(b'<w:footnoteReference w:id="2"', b'<w:footnoteReference w:id="1"'),
        "note-grid-reference": note_change(b"example.org/footnote", b"example.org/endnote"),
        "note-grid-trailing-text": note_change(b"FootAfter", b"LostAfter"),
        "grid-shift": change_package(b'<w:gridBefore w:val="1"/>', b'<w:gridBefore w:val="0"/>'),
        "grid-stale-link": change_package(b"example.org/grid", b"example.org/wrong"),
        "grid-header": change_package(b"<w:tblHeader/>", b""),
        "whiteboard-open-path": open_path,
        "txt-wrong-view": change_text("txt", b"AlphaBeta\nGamma", b"Alpha\nBetaGamma"),
        "html-missing-child": change_text("html", b"grandchild", b""),
        "markdown-wrong-link": change_text("md", b"example.org/a(b)", b"example.org/b(a)"),
        "pdf-annotation-position": displaced,
        "pdf-rotation": unrotated,
        "ocr-line-order": change_ocr("browser-ocr.json", 1, lambda lines: lines[::-1]),
        "ocr-wrong-character": change_ocr("browser-ocr.json", 1, lambda lines: [s.replace("馆", "坨") for s in lines]),
        "ocr-double-layer": change_ocr("browser-layered.json", 0, lambda lines: lines[:2] + lines[1:]),
        "ocr-lost-repeat": change_ocr("browser-layered.json", 0, lambda lines: lines[:3] + lines[4:]),
        "ocr-page-break": missing_break,
        "pending-edges": stale_edges,
        "moved-comment": moved_anchor,
        "stale-writer": stale_writer,
        "stale-spill": stale_spill,
        "stale-pivot": stale_pivot,
        "stale-label-svg": stale_labels,
        "stale-label-pdf": stale_label_pdf,
        "stale-embedded": stale_embedded,
        "wrong-embedded-series-name": change_package(
            b"<c:v>Adjusted net</c:v>", b"<c:v>Net sales</c:v>", "embedded", "edited.pptx"),
        "stale-names": stale_names,
        "stale-scatter": stale_scatter,
        "stale-series": stale_series,
        "stale-dynamic-series": stale_dynamic,
        "lost-index-binding": wrong_index,
        "stale-workbook": stale_book,
        "stale-media": stale_media,
        "lost-hidden-line": change_package(b">Line 515<", b">Line 000<", "overflow", "overflow.pptx"),
        "missing-line-513-dots": damage_overflow("overflow.pdf"),
        "partial-line-514": damage_overflow("overflow.png"),
        "lost-rtl": change_package(b' rtl="1"', b' rtl="0"', "overflow", "overflow.pptx"),
        "swapped-bidi-pair": damage_overflow("overflow.png", swap_direction=True),
        "stale-paint": stale_paint,
        "swapped-paint-canvas": swap_paint("canvas"),
        "swapped-paint-thumbnail": swap_paint("thumbnail"),
        "missing-ellipsis": damage_ellipsis(False, 129, 556, 70, 49),
        "missing-mixed-ellipsis": damage_ellipsis(False, 361, 556, 70, 49),
        "lost-revealed-word": damage_ellipsis(True, 500, 606, 176, 74),
        "stale-canvas": stale_canvas,
        "stale-merged-bands": stale_bands,
        "swapped-layout": changed,
        "stale-source": stale_source,
        "stale-pdf": stale_pdf,
        "numeric-control-flag": numeric_flag,
        "missing-report": reports[:-1],
        "duplicate-report": [*reports, reports[0]],
    }
    for name, invalid in corrupt.items():
        try:
            check_reports(invalid)
        except AssertionError:
            continue
        raise AssertionError(f"Undetected evidence corruption: {name}")
    return dict(summary, controls=[*browser_controls, *input_controls, *producer_controls, *reader_controls, "local-uno-size", "missing-ppsx-rename", "missing-pps-rename", "missing-xlsb-rename", *schema_controls, *evidence_controls, "skipped-rust-test", "join-red-only", "join-blue-only", *corrupt])


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Office comparison requires Python assertions")
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("office", type=Path)
    parser.add_argument("browser", type=Path)
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--soffice")
    parser.add_argument("--uno-python")
    args = parser.parse_args()
    if bool(args.soffice) != bool(args.uno_python):
        parser.error("Pass --soffice and --uno-python together for Writer readback")
    office, browser = args.office, args.browser
    output = office/"browser-comparison.json"
    output.write_text('{"result":"incomplete"}', encoding="utf8")
    try:
        comparison = verify(office, browser, args.dotnet, uno_python=args.uno_python, soffice=args.soffice)
    except Exception as exc:
        import traceback
        from office_comparison import Difference
        frame = traceback.extract_tb(exc.__traceback__)[-1]
        failure = dict(result="failed", script=Path(frame.filename).name, line=frame.lineno,
                       operation=frame.name, error=type(exc).__name__, detail=str(exc))
        if isinstance(exc, Difference):
            failure["failure"] = exc.details
        output.write_text(json.dumps(failure, indent=2, ensure_ascii=False), encoding="utf8")
        raise
    output.write_text(json.dumps(comparison, indent=2), encoding="utf8")
    print("Registered reader checks by format", comparison["reader_checks"]["formats"])
    print("Verified Rust tests, browser TXT, HTML, Markdown, DOCX, XLSX, PPTX and PDF downloads against the Office evidence")
    print("Writer parity field differences:", {name:r["libreoffice"]["differences"] for name,r in comparison["parity_fields"]["cases"].items()})
    print("Writer binding edge differences:", {name:list(r["parity_differences"]) for name,r in comparison["anchors"]["libreoffice"].items()})
    print("Writer rendered rectangular contours:", {name:r["rectangular_contours"] for name,r in comparison["anchors"]["libreoffice"].items()})
    print("Impress poster and chart differences:",comparison["decks"][MEDIA]["impress"])
    print("Impress picture alpha and overflow differences:",comparison["decks"][PAINT]["impress"])
    for name in BACKGROUND_COUNTS:
        print("Impress", name, "color differences:",len(comparison[name]["impress_differences"]))
    print("SDK checked Transitional inputs:", len(comparison["schema"]["transitional_sources"]))
    print("Impress sound differences:", {k:v["differences"] for k,v in comparison["sounds"]["impress"].items()})
    print("Calc thread losses:", {k:v["missing"] for k,v in comparison["threads"]["libreoffice"].items()})
    print("Verified sparse note edits:", {key: len(items) for key,items in comparison["notes"]["browsers"].items()})
    print("Impress converted tile differences:", comparison["formats"]["impress_edited_differences"])
    print("Impress tx1 text differences:", comparison["maps"]["impress_text_differences"])
    print("Impress merged-band comparison:", comparison["decks"]["merged-bands"]["impress"]["result"])
