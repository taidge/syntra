"""Check the bytes submitted by each Office workflow against independent files.

A filename is not a revision. The Writer tests deliberately reuse filenames
for different bytes, or upload the same bytes under different filenames.
"""
from base64 import b64decode
from collections import Counter
from io import BytesIO
from copy import deepcopy
from hashlib import sha1, sha256
import json
import os
from pathlib import Path
import re

import note_wrap


FIXTURES = Path(__file__).resolve().parents[2]/"crates/export/tests/fixtures"
CITATION_VARIANTS = ("offset", "floating", "symbols", "custom",
                     *json.loads(Path(__file__).with_name("citation-spelling.json").read_bytes()))
CITATION_FILES = {"writer-citations.docx", "citations-edited.docx", "citations-reopened.pdf",
                  *(f"citations-{v}.{ext}" for v in CITATION_VARIANTS for ext in ("docx", "pdf"))}
BROWSERS = {"ui-tests": "chromium", "firefox-smoke": "firefox"}


def source(name, upload=None, *, chooser=False):
    return (upload or name, "chooser" if chooser else "api", "fixture", name)


def saved(name, upload=None, *, chooser=False):
    return (upload or name, "chooser" if chooser else "api", "attachment", name)


COLUMN_TABLES = ("long-grid", "merged-head", "nested", "deep-head", "parallel",
                 "kept-nested", "kept-head", "kept-parallel", "kept-text", "kept-flow",
                 "span-left", "span-right", "span-label", "span-short",
                 "fixed-left", "fixed-right", "fixed-label",
                 "minimum-left", "minimum-right", "minimum-label")
REGION_CASE = "Writer signed decimals follow importer preferences"


# Title fragment, uploaded name, output, source page indices, clockwise rotations.
PDF_HISTORY = {
    "PDF history reuses": ("page-history.pdf", "restored.pdf", (1, 0), (90, 0)),
    "PDF history retains": ("page-parse.pdf", "branch.pdf", (0, 1), (90, 0)),
    "PDF history remains": ("page-paint.pdf", "download.pdf", (0, 1), (0, 0)),
}


def plans():
    # Match a unique part of the test title, independently of its annotations.
    cases = {}

    def case(title, *files, both=True):
        for project in BROWSERS if both else ("ui-tests",):
            assert (project, title) not in cases
            cases[project, title] = files

    case("Whiteboard long paths")
    case("PPTX mixed paragraph overflow")
    for title, stem in [
        ("Calc refreshes filtered pivots", "report-pivots"),
        *((f"({kind}-series)", kind+"-series") for kind in ("linked", "named", "dynamic", "index")),
    ]:
        case(title, source(stem+".xlsx"), saved(stem+"-browser.xlsx"))
    for op in ["Insert row", "Insert column", "Delete row", "Delete column"]:
        case("offscreen cells after "+op, source("sparse-structure.xlsx"), saved(op.replace(" ", "-")+".xlsx"))
    case("XLSX threaded replies", source("threads.xlsx"), saved("threads-edited.xlsx"))
    case("Calc dynamic spills", source("spill.xlsx"),
         *(saved("spill-"+stage+".xlsx") for stage in ("grown", "shrunk", "blocked", "restored")))
    case("Calc plots separate scatter", source("scatter-axes.xlsx"))
    for title, stem in [
        ("with manual hiding and filters", "filtered"), ("Calc records cold startup", "filtered"),
        ("from filter history", "filtered"), ("from edited filter criteria", "filtered"),
        ("Calc fixed arrays", "arrays"), ("Calc filters colors across", "colored"),
        ("Calc filters colors within", "rich-colors"), ("Calc ranks numeric rows", "ranked"),
        ("with cropped drawings", "drawing-areas"), ("from imported XLSX settings", "print-settings"),
    ]:
        case(title, source(stem+".xlsx"))
    for year in ("1900", "1904"):
        case("saves typed caches in "+year, source("functions-"+year+".xlsx"))
        case("minute boundaries in "+year, source("grouped-"+year+".xlsx"))
    case("Calc resolves scoped names", source("scopes.xlsx"), both=False)
    case("Calc keeps hidden tabs", source("visibility.xlsx"), both=False)
    case("two browser sessions keep local dirty", saved("conflict.json", chooser=True), both=False)

    sections = set()

    def section(stem):
        sections.add(stem+".docx")
        return source(stem+".docx")

    for stem in ("switch", "unequal"):
        case("Writer columns switch definitions in continuous sections "+stem,
             section(stem), saved(stem+"-saved.docx", stem+".docx"))
    for stem in ("different", "variable", "variable-soft", "variable-long"):
        case("Writer columns distribute "+stem+" across", section(stem), saved(stem+"-saved.docx", stem+".docx"))
    case("Writer columns share section tracks",
         section("chain"), section("equivalent"), section("mixed"), saved("mixed-edit.docx"),
         section("hard"), section("flow-six"), section("flow-eleven"), section("flow-sixteen"),
         saved("flow-sixteen-edit.docx"))
    for stem in ("flow-lines", "flow-soft", "flow-long", "flow-deep", "flow-offset", "flow-tracks", "flow-gaps", "flow-wrap"):
        edits = [] if stem == "flow-lines" else [saved(stem+"-edited.docx")]
        case("Writer columns place a paragraph across sheets "+stem, section(stem), *edits)
    for stem in COLUMN_TABLES:
        case("Writer columns preserve table rows "+stem, source(stem+".docx"), saved(stem+"-edited.docx"))
    case("Writer columns balance the remaining", source("mixed-columns.docx"), source("mixed-short.docx"), source("mixed-overflow.docx"))
    case("Writer anchors follow", *(source("anchor-"+stem+".docx") for stem in ("last","next","return","middle")),
         saved("anchor-moved.docx"))
    for sample in ("fractional", "negative"):
        name = "note-indent-"+sample
        case("Writer inline note pictures keep their column position ("+sample+")",
             source(name+".docx"), saved(name+"-edited.docx", name+".docx"))
    case("Writer anchors wrap both sides", *(source("wrap-"+name+".docx") for name in ("tight","pair","through")),
         saved("wrap-edited.docx"))
    case("Writer anchors switch wrap sides", *(source(stem+".docx") for stem in ("binding", "restart", "natural")))
    case("Writer shared notes", source("page-notes-shared.docx"), saved("shared-notes-edited.docx"))
    case("Writer body page counts distinguish continuous",
         *(section(stem) for stem in ("shared", "overflow", "resize", "single", "signed")))
    case("Writer body page counts bind footnote", source("note-fields.docx"))
    case("Writer preserves Strict logical indents", source("strict-logical.docx"), saved("strict-logical-edited.docx"))
    case("Writer clips exact rows", source("writer-row-heights.docx"), saved("row-heights-edited.docx"))
    case("Writer rotates East Asian text", source("rotated-text.docx"), saved("rotated-text-edited.docx"))
    case("Writer paginates vertical text", source("vertical-flow.docx"), saved("vertical-flow-edited.docx"))
    case("Writer aligns vertical tabs", source("writer-vertical-tabs.docx"), saved("vertical-tabs-edited.docx"))
    case("Writer aligns bidirectional body tabs", source("writer-body-tabs.docx"), saved("body-tabs-edited.docx"))
    case("Writer reviews mixed numbering", source("writer-list-overrides.docx"),
         *(saved(f"list-{stage}.docx") for stage in ("pending","accepted","rejected")))
    case("Writer imports inherited DOCX", source("writer-typography-grid.docx", "writer-typography.docx"), both=False)
    case("Writer imported redlines", source("review-mixed.docx", "External revisions.docx"), both=False)
    case("Writer mixed script fonts", source("fonts.docx"), saved("fonts-edited.docx"),
         saved("fonts-switch.docx"), saved("fonts-resaved.docx"))
    case("Writer body page counts with tracked breaks", source("folio-break-flow.docx"))
    case("Writer tracked page breaks", source("folio-breaks.docx"),
         *(saved(f"breaks-{stage}.docx") for stage in ("pending","partial","rejected","accepted")))
    case("Writer mixed paper sizes", source("folios.docx"), saved("folios-split.docx"))
    case("Writer body page counts inside nested tables", source("folio-tables.docx"), saved("tables-saved.docx"))
    case("Writer body page counts flow", source("folio-flow.docx"), saved("flow-saved.docx"))
    case("Writer body page counts resolve numbered paragraphs", source("folio-crossrefs.docx"), saved("crossrefs-edited.docx"))
    case("Writer body page counts resolve table ranges", source("folio-ranges.docx"), saved("ranges-edited.docx"))
    case("Writer body page counts resolve IF references", source("folio-references.docx"), saved("references-edited.docx"))
    case("Writer body page counts resolve named SEQ", source("folio-bookmark.docx"))
    case("Writer body page counts bind running SEQ", source("folio-running.docx"))
    case("Writer body page counts follow field positions", source("folio-locations.docx"))
    case("Writer body page counts select one SEQ branch", source("folio-branch.docx"))
    case("Writer body page counts in nested formulas", source("folio-nested.docx"))
    case("Writer body page counts and SEQ", source("folio-sequences.docx"))
    case("Writer body page counts follow parity", source("folio-body.docx"), saved("body-count-edited.docx"))
    case(REGION_CASE, source("folio-fallback.docx", chooser=True), source("folio-decimals.docx", chooser=True),
         saved("fallback-saved.docx", chooser=True))
    case("Writer signed decimals update", source("folio-decimals.docx"))
    case("Writer signed decimals with regional symbols", source("folio-regional.docx"))
    case("Writer page arithmetic", source("folio-arithmetic.docx"))
    case("Writer conditional headers", source("folio-conditional.docx"))
    case("Writer page pictures", source("folio-pictures.docx"))
    case("Writer text formats", source("review-boundaries.docx"))
    for subject, kind in [("inline changes", "mixed"), ("paragraph breaks", "boundaries"),
                          ("breaks between", "transitions"), ("breaks around", "edges")]:
        prefix = "review" if kind == "mixed" else kind
        case("Writer reviews "+subject, *(source(f"review-{kind}.docx", f"{prefix}-{mode}.docx")
                                          for mode in ("partial", "accepted", "rejected")))
    for topic, kind in [("table grid", "grid"), ("inline notes", "citations"),
                        ("columns keep section gaps", "columns"), ("anchors retain physical", "anchors"), ("pictures", "pictures")]:
        name = "writer-"+kind+".docx"
        uploads = [source(name), saved(kind+"-edited.docx", name)]
        if kind == "citations":
            uploads.extend(saved(f"citations-{mode}.docx", name) for mode in CITATION_VARIANTS)
        case("Writer "+topic, *uploads)

    case("Writer table sizing follows", source("table-sizing.docx"), saved("table-sizing-edited.docx","table-sizing.docx"))
    case("Writer inline note tables", source("note-tables.docx"),
         *(saved(f"note-tables-{mode}.docx", "note-tables.docx") for mode in ("edited", "direct", "grid", "pending")))
    for variant in note_wrap.FLOWS:
        stem = "note-"+variant
        case("Writer inline note floating pictures in "+variant+" notes", source(stem+".docx"),
             saved(stem+"-edited.docx",stem+".docx"))
    case("Writer inline note drawings avoid collisions", source("note-wrap.docx"),
         saved("note-wrap-edited.docx","note-wrap.docx"))
    case("Writer inline note ignores stale endnote pages", source("long-endnote.docx"))
    case("Writer inline note page numbers follow continued rows", source("note-grid-tall.docx"))
    case("Writer inline note fields", source("note-fields.docx"), saved("note-fields-edited.docx", "note-fields.docx"))

    def deck(stem):
        return source(stem+".pptx", chooser=True)

    for title, ext in [("DOCX preserves table", "docx"), ("XLSX displays imported", "xlsx"),
                       ("PPTX retains table", "pptx")]:
        case(title, source("render-audit."+ext), both=False)
    case("Office upload displays", source("external-formulas.xlsx", "wrong.docx", chooser=True), both=False)
    case("PPTX import retains large", deck("reused-large-background"), both=False)
    case("external PPTX import displays", deck("external-rich-reordered"), both=False)
    case("PPTX animation targets", deck("external-rich"), saved("renumbered.pptx"), saved("group-copy.pptx"),
         source("motion-offsets.pptx"), saved("motion-copy.pptx"), source("motion-parent.pptx"),
         saved("parent-copy.pptx"), saved("parent-grouped.pptx"))
    for title, stem in [
        ("PPTX transition sound", "transition-sounds"), ("retains local text", "render-audit"),
        ("moving and copying (portrait)", "pages-portrait"), ("moving and copying (standard)", "pages-standard"),
        *(("identity keeps "+kind, kind) for kind in ("patterns", "gradients", "tiles", "maps", "formats", "schemes")),
    ]:
        case(title, deck(stem), saved(stem+"-edited.pptx"))
    case("identity includes inherited backgrounds", deck("pages-portrait"))
    case("PPTX nested geometry", deck("nested-geometry"))
    case("PPTX fully merged row", deck("merged-bands"), saved("merged-bands-saved.pptx"),
         saved("merged-bands-edited.pptx"))
    case("PPTX picture alpha", deck("paint-limits"))
    case("PPTX video poster", deck("media-turns"), saved("worksheet-edited.pptx"))
    case("PPTX plots separate scatter", deck("scatter-axes"))
    case("PPTX embedded formulas", deck("embedded-formulas"), saved("changed.pptx"))
    case("PPTX data labels", deck("label-positions"))

    for stem in ("mixed-chinese", "layered-chinese"):
        case("Writer page order "+stem, source(stem+".pdf"))
    for title, (upload, *_) in PDF_HISTORY.items():
        case(title, saved("source.pdf", upload))
    case("PDF preview, Chinese", saved("source.pdf", "PDF workflow.pdf", chooser=True), both=False)
    case("PDF saves enforce", saved("generated-source.pdf", "CAS.pdf"),
         saved("generated-source.pdf", "Shared PDF.pdf"), both=False)
    case("password-protected PDF", source("password-reader.pdf", "Password reader.pdf"), both=False)
    case("PDF background conversion", saved("generated-source.pdf", "Background source.pdf"), both=False)
    case("scanned PDF converts", saved("generated-source.pdf", "Scanned.pdf"), both=False)
    case("all four editors export", *(saved(kind+".pdf", kind+"-export.pdf")
                                      for kind in ("writer", "calc", "slides", "whiteboard")), both=False)
    return cases, sections


PLANS, SECTION_INPUTS = plans()


def tests(suite, parents=()):
    for child in suite.get("suites", []):
        yield from tests(child, (*parents, child["title"]))
    for spec in suite.get("specs", []):
        for test in spec["tests"]:
            yield spec, test, parents


def match_workflow(project, title):
    matches = [key for key in PLANS if key[0] == project and key[1] in title]
    if len(matches) > 1:
        raise ValueError(f"Ambiguous Office workflow for {title}: {matches}")
    return matches[0] if matches else None


def check_list(report):
    if report.get("errors"):
        raise ValueError(report["errors"])
    counts = Counter()
    for spec, test, _ in tests(report):
        key = match_workflow(test["projectName"], spec["title"])
        if key:
            counts[key] += 1
    errors = {key:counts[key] for key in PLANS if counts[key] != 1}
    if errors:
        raise ValueError(f"Expected exactly one Playwright test per Office workflow: {errors}")
    return Counter(project for project, _ in counts)


def package_names():
    """Reimports already define most downloads. Add exports that are only read externally."""
    expected = {}
    for project in BROWSERS:
        files = Counter(name for (browser, _), uploads in PLANS.items() if browser == project
                        for _, _, origin, name in uploads
                        if origin == "attachment" and name.endswith((".docx", ".xlsx", ".pptx")))
        files.update(f"{kind}-{stage}.docx"
                     for kind in ("review", "boundaries", "transitions", "edges")
                     for stage in ("saved", "partial", "accepted", "rejected"))
        files.update(("note-tables-accepted.docx", "note-tables-rejected.docx"))
        files.update(f"{kind}-{stage}.pptx"
                     for kind in ("nested-geometry", "media-turns", "paint-limits")
                     for stage in ("saved", "edited"))
        files.update(("pages-portrait-saved.pptx", "pages-standard-saved.pptx",
                      "chart-refreshed.pptx", "overflow.pptx"))
        # Embedded workbooks and data labels each export both of these names.
        files.update({"saved.pptx": 2, "edited.pptx": 2})
        expected[project] = files
    return expected


def annotation(result, name):
    return [json.loads(row["description"]) for row in result["annotations"] if row["type"] == name]


def body(files, name):
    matches = [a for a in files if a["name"] == name]
    if len(matches) != 1:
        raise ValueError(f"expected one attachment {name!r}, found {len(matches)}")
    [entry] = matches
    return b64decode(entry["body"], validate=True)


GENERATED_DOCX = (*note_wrap.STEMS, "table-sizing", "note-tables", "note-fields", "long-endnote", "vertical-flow", "rotated-text")


def generated_docx(stem):
    from importlib import import_module
    if stem in note_wrap.STEMS:
        return note_wrap.source(stem.removeprefix("note-"))
    if stem == "table-sizing":
        from probe_table_sizing import source
        return source()
    if stem == "long-endnote":
        from note_fields import long_endnote
        return long_endnote()
    if stem not in GENERATED_DOCX:
        raise ValueError(stem)
    return import_module(stem.replace("-", "_")).source()


def expected_input(plan, files):
    upload, route, origin, name = plan
    if origin == "attachment":
        data = body(files, name)
        if name.startswith("note-indent-"):
            import probe_note_indent
            probe_note_indent.check_package(BytesIO(data), edited=name.removeprefix("note-indent-").removesuffix("-edited.docx"))
        elif name.endswith("-edited.docx") and name.removesuffix("-edited.docx") in COLUMN_TABLES:
            import probe_forced_layout
            probe_forced_layout.check_document(name.removesuffix("-edited.docx"), data, edited=True)
        elif name == "wrap-edited.docx":
            import probe_wrap
            probe_wrap.check_package(BytesIO(data), edited=True)
    else:
        if name in ("anchor-last.docx", "anchor-next.docx", "anchor-return.docx", "anchor-middle.docx"):
            import probe_column_anchors
            data = probe_column_anchors.fixture(Path(name).stem)
        elif name.startswith("note-indent-"):
            import probe_note_indent
            data = probe_note_indent.fixture(Path(name).stem.removeprefix("note-indent-"))
        elif name in ("wrap-tight.docx", "wrap-pair.docx", "wrap-through.docx"):
            import probe_wrap
            data = probe_wrap.fixture(Path(name).stem.removeprefix("wrap-"))
        elif name in ("binding.docx", "restart.docx", "natural.docx"):
            import probe_binding_wrap
            data = probe_binding_wrap.fixture(Path(name).stem)
        elif name.endswith(".docx") and name[:-5] in COLUMN_TABLES:
            import probe_forced_layout
            data = probe_forced_layout.fixture(Path(name).stem)
        elif name in ("mixed-columns.docx", "mixed-short.docx", "mixed-overflow.docx"):
            import probe_columns
            data = probe_columns.fixture(Path(name).stem)
        elif name.endswith(".docx") and name[:-5] in GENERATED_DOCX:
            data = generated_docx(name[:-5])
        elif name == "note-grid-tall.docx":
            from writer_pagination import note_grid_source
            data = note_grid_source(tall=True)
        elif name == "page-notes-shared.docx":
            from writer_pagination import shared_source
            data = shared_source(Path(name).stem)
        elif name in SECTION_INPUTS:
            import probe_sections
            data = probe_sections.fixture(Path(name).stem)
        elif name == "fonts.docx":
            import writer_fonts
            data = writer_fonts.source()
        elif name == "folios.docx" or (name.startswith("folio-") and name.endswith(".docx")):
            from writer_folios import source
            data = source(Path(name).stem)
        else:
            data = (FIXTURES/name).read_bytes()
        if any(a["name"] == name for a in files):
            assert data == body(files, name), name
    assert data
    return dict(name=upload, route=route, sha256=sha256(data).hexdigest(), size=len(data))


def check_pdf_history(title, files, browser):
    import pymupdf

    _, output, order, angles = PDF_HISTORY[title]
    source, saved = body(files, "source.pdf"), body(files, output)

    def raster(page, angle=0):
        # Rotation around (0, 0) can give the reference raster a negative origin.
        pix = page.get_pixmap(matrix=pymupdf.Matrix(1, 1).prerotate(angle))
        return pix.width, pix.height, pix.digest

    labels = ("PDF source first page", "PDF source second page")
    with pymupdf.open(stream=source, filetype="pdf") as before:
        assert len(before) == 2
        assert all(not p.rotation and p.get_text().strip() == labels[p.number] for p in before)
        expected = [raster(before[i], a) for i, a in zip(order, angles, strict=True)]

    def check(data):
        with pymupdf.open(stream=data, filetype="pdf") as after:
            assert len(after) == 2, "page-count"
            for page, index, angle, pixels in zip(after, order, angles, expected, strict=True):
                assert page.get_text().strip() == labels[index], "order"
                assert page.rotation == angle, "rotation"
                assert raster(page) == pixels, "pixels"
        if output == "download.pdf":
            assert source == data, "bytes"

    check(saved)
    controls = []
    mutations = {
        "page-count": lambda doc: doc.delete_page(1),
        "order": lambda doc: doc.move_page(1, 0),
        "rotation": lambda doc: doc[0].set_rotation(180),
        "pixels": lambda doc: doc[0].draw_rect((4, 5, 24, 25), fill=(0, 0, 0)),
    }
    if output == "download.pdf":
        mutations["bytes"] = lambda doc: doc.set_metadata({"title": "unexpected revision"})
    for reason, change in mutations.items():
        with pymupdf.open(stream=saved, filetype="pdf") as doc:
            change(doc)
            changed = doc.tobytes()
        try:
            check(changed)
        except AssertionError as error:
            assert str(error) == reason, (output, reason, error)
            controls.append(f"pdf-history-{browser}-{Path(output).stem}-{reason}")
        else:
            raise AssertionError((output, "missed", reason))
    return controls


class Inputs:
    def __init__(self):
        self.expected = {}
        self.observed = {}
        self.build = None
        self.versions = {}
        self.instances = {}
        self.reports = {}
        self.pdf_controls = []

    def collect(self, run, config, spec, test, parents):
        project = test["projectName"]
        if project not in BROWSERS:
            return
        title = spec["title"]
        meta = config["metadata"]
        # CI archives the separate repeated timing experiments alongside the
        # first runs. Never use one of their filter uploads to fill a missing case.
        machine = meta.get("benchmark", {})
        if re.fullmatch(r"calc-ui-[a-f0-9]{32}", machine.get("batch", "")):
            assert title.startswith(("Calc CSV keeps", "Calc separates manual hiding from filter history"))
            return
        key = match_workflow(project, title)
        if key is None:
            for result in test["results"]:
                assert not annotation(result, "office-input"), ("unregistered upload", title)
                assert not annotation(result, "office-environment"), ("unregistered environment", title)
            return
        assert key not in self.expected, ("duplicate browser workflow", key)
        [result] = test["results"]
        assert result["status"] == "passed" and result["retry"] == 0, key
        files = result["attachments"]
        browser = BROWSERS[project]
        if title.startswith("Writer table sizing follows"):
            import probe_table_sizing as sizing
            sizing.check_docx(body(files,"table-sizing-edited.docx"),reopened=True,edited=True)
            for stage in ("original","reopened"):
                stem = "table-sizing-"+stage
                data = body(files,stem+".pdf")
                sizing.check_pdf(data,edited=stage=="reopened")
                sizing.check_editor(json.loads(body(files,stem+".json")))
        if title.startswith("Writer inline note floating pictures in "):
            stem = Path(PLANS[key][0][3]).stem
            self.pdf_controls.extend(note_wrap.verify_flow(
                browser, stem, body(files,stem+"-edited.docx"),
                body(files,stem+"-original.pdf"), body(files,stem+"-reopened.pdf"),
                json.loads(body(files,stem+".json")) if stem.removeprefix("note-") in note_wrap.PAPER else None))
        if title.startswith("Writer inline note drawings avoid collisions"):
            self.pdf_controls.extend(note_wrap.verify(
                browser, json.loads(body(files, "note-wrap.json")), body(files, "note-wrap-edited.docx"),
                body(files, "note-wrap.pdf"), body(files, "note-wrap-reopened.pdf")))
        if title.startswith("Writer inline note ignores stale endnote pages"):
            from note_fields import verify_endnote
            self.pdf_controls.extend(verify_endnote(browser,
                json.loads(body(files,"endnote-page-values.json")),
                body(files,"long-endnote.pdf"), body(files,"long-endnote-edited.pdf")))
        if title.startswith("Writer inline note page numbers follow continued rows"):
            import pymupdf
            import writer_note_grid
            stages = json.loads(body(files,"note-page-values.json"))
            assert [s["stage"] for s in stages] == ["note-grid-tall","note-grid-tall-edited"]
            for stage in stages:
                stem = stage["stage"]
                with pymupdf.open(stream=body(files,stem+".pdf"),filetype="pdf") as pdf:
                    page_numbers = writer_note_grid.check_pages(pdf,stem,links=True)["fields"]
                expected = [str(page_numbers[str(i)]) for i in (4,15,32)]
                assert stage["preview"] == stage["dialog"] == expected, (stem, stage, expected)
        if key[1] in PDF_HISTORY:
            self.pdf_controls.extend(check_pdf_history(key[1], files, browser))
        [env] = annotation(result, "office-environment")
        instance = meta["instance"]
        assert re.fullmatch("e2e-instance-[0-9a-f]{32}", instance)
        assert self.instances.setdefault(project, instance) == instance
        assert self.reports.setdefault(instance, run["sha256"]) == run["sha256"]
        build = dict(server=machine["server"], bootstrap=machine["bootstrap"], glue=machine["glue"],
                     wasm=machine["wasm"], os=machine["os"], cpu=machine["cpu"],
                     arch=meta["arch"], node=meta["node"], playwright=config["version"],
                     commit=machine["commit"], run=machine["runId"])
        for binary in ("server", "bootstrap", "glue", "wasm"):
            assert re.fullmatch("[A-F0-9]{64}", build[binary])
        for key_name in ("os", "cpu", "arch", "node", "playwright"):
            assert build[key_name].strip()
        if os.getenv("GITHUB_RUN_ID"):
            assert build["run"] == os.environ["GITHUB_RUN_ID"] and build["commit"] == os.environ["GITHUB_SHA"]
        if self.build is None:
            self.build = build
        assert self.build == build, ("mixed browser builds", key)

        for file in files:
            name = file["name"]
            if name == "pdf-evidence.json" or (name.startswith("browser-") and name.endswith(".json")):
                report = json.loads(body(files, name))
                assert report["browser"] == browser and report["browser_version"] == env["version"], key
        assert env["version"].strip() and env["timezone"].strip() and env["locale"].strip()
        assert self.versions.setdefault(browser, env["version"]) == env["version"]
        if spec["file"].endswith("office-fidelity.ui.spec.ts"):
            width, height = 1600, 1100
        elif "survives editing in the canvas, thumbnail" in title:
            width, height = 1700, 1100
        else:
            width, height = 1280, 720
        # Playwright's JSON reporter merges projects under the first spec ID.
        # Rebuild each testInfo.testId using the pinned runner's title path.
        assert test["projectId"] == project
        def execution_id(project_id):
            path = "\x1e".join((*parents, title))
            identity = f"[project={project_id}]{path}"
            return "-".join(sha1(v.encode(), usedforsecurity=False).hexdigest()[:20]
                            for v in (spec["file"], identity))
        assert spec["id"] == execution_id(spec["tests"][0]["projectId"])
        expected = dict(instance=instance, id=execution_id(project), browser=browser, version=env["version"],
                        os=build["os"], arch=build["arch"], node=build["node"], scale=1,
                        timezone=env["timezone"], locale=env["locale"], width=width, height=height)
        self.expected[key] = dict(environment=expected, inputs=[expected_input(p, files) for p in PLANS[key]])
        self.observed[key] = dict(environment=env, inputs=annotation(result, "office-input"))
        run.setdefault("office_workflows", []).append(dict(project=project, title=title, spec=spec["file"],
                                                           **self.observed[key]))

    def check(self, data):
        assert data.keys() == PLANS.keys(), ("missing workflows", PLANS.keys()-data.keys())
        locales, zones = set(), set()
        for key, expected in self.expected.items():
            actual = data[key]
            assert actual["environment"] == expected["environment"], ("wrong browser environment", key, actual["environment"])
            assert actual["inputs"] == expected["inputs"], ("wrong browser input", key, actual["inputs"], expected["inputs"])
            env = actual["environment"]
            zones.add(env["timezone"])
            if key[1] == REGION_CASE:
                assert env["locale"] == "de-DE", env
            else:
                locales.add(env["locale"])
        assert len(zones) == 1 and len(locales) == 1, (zones, locales)

    def verify(self):
        self.check(self.observed)
        controls = self.pdf_controls.copy()

        def reject(label, key, mutate):
            invalid = self.observed.copy()
            row = invalid[key] = deepcopy(invalid[key])
            mutate(row)
            try:
                self.check(invalid)
            except AssertionError:
                controls.append("browser-input-"+label)
            else:
                raise AssertionError(label)

        writer = ("ui-tests", "Writer inline notes")
        reject("stale-reopen", writer, lambda r: r["inputs"][1].update(r["inputs"][0]))
        reject("missing-reopen", writer, lambda r: r["inputs"].pop())
        other = self.observed["firefox-smoke", "Writer inline notes"]["environment"]
        reject("other-project", writer, lambda r: r["environment"].update(id=other["id"]))
        reject("other-run", writer, lambda r: r["environment"].update(instance="e2e-instance-"+"0"*32))
        reject("wrong-writer-locale", ("ui-tests",REGION_CASE), lambda r: r["environment"].update(locale="en-US"))
        reject("wrong-zone", writer, lambda r: r["environment"].update(timezone="wrong"))
        reject("wrong-os", writer, lambda r: r["environment"].update(os="wrong"))
        reject("wrong-browser", writer, lambda r: r["environment"].update(browser="firefox"))
        reject("wrong-viewport", writer, lambda r: r["environment"].update(width=1700))
        reject("chooser", ("firefox-smoke", "PPTX animation targets"),
               lambda r: r["inputs"][0].update(sha256=r["inputs"][1]["sha256"]))
        reject("review-order", ("firefox-smoke", "Writer reviews inline changes"), lambda r: r["inputs"].reverse())
        reject("recovery", ("ui-tests", "two browser sessions keep local dirty"),
               lambda r: r["inputs"][0].update(sha256="0"*64))
        counts = {}
        for project, browser in BROWSERS.items():
            cases = [row for (p, _), row in self.observed.items() if p == project]
            counts[browser] = dict(version=self.versions[browser], workflows=len(cases),
                                   inputs=sum(len(r["inputs"]) for r in cases))
        sources = {}
        for key, row in self.observed.items():
            for entry, (_, _, origin, name) in zip(row["inputs"], PLANS[key], strict=True):
                entry.update(origin=origin, source=name)
                if origin == "fixture":
                    ref = sources.setdefault(name, dict(sha256=entry["sha256"], uploads=0))
                    assert ref["sha256"] == entry["sha256"]
                    ref["uploads"] += 1
        return dict(build=self.build, browsers=counts, fixtures=sources), controls


def link(sources, rust, operations):
    """Join only original bytes. Reimported downloads belong to their own run."""
    for name, fixture in rust.items():
        if name in sources:
            assert fixture["source_sha256"] == sources[name]["sha256"], ("Rust input", name)
            sources[name]["rust_test"] = fixture["test"]
    for app, entries in operations.items():
        for operation, entry in entries.items():
            name = entry["file"]
            if name in sources:
                assert entry["input_sha256"] == sources[name]["sha256"], (app, operation, name)
                sources[name].setdefault("libreoffice", []).append(dict(app=app, operation=operation))



if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--grep", action="store_true", help="Print the Playwright selector")
    mode.add_argument("--check-list", action="store_true", help="Check Playwright JSON from stdin")
    if parser.parse_args().check_list:
        import sys
        print(dict(check_list(json.load(sys.stdin.buffer))))
        sys.exit(0)
    print("|".join(sorted({re.escape(title).replace(r"\ ", " ") for _, title in PLANS})))
