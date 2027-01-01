"""Check fixed table rows against the document grid, browser boxes and rendered ink."""
from copy import deepcopy
from hashlib import sha256
from pathlib import Path
import json
import sys

from lxml import html
import pymupdf

from browser_inputs import BROWSERS, FIXTURES
from repacked_pages import labels

sys.path.insert(0, str(FIXTURES.parent))
import writer_rows as fixture

SOURCE = "writer-row-heights.docx"
EDITED = "row-heights-edited.docx"


def content(edited):
    return [[s.replace("Keep", "KeepEdit") if edited else s for s in words]
            for row in fixture.ROWS for words in row if words]


def geometry(stage, edited):
    first, minimum, third, fourth = stage["heights"]
    assert all(abs(height-36) < .5 for height in (first, third, fourth))
    assert 79 < minimum < 82
    cells = stage["cells"]
    for i, (cell, texts) in enumerate(zip(cells, content(edited), strict=True)):
        fields = cell["fields"]
        assert [f["text"] for f in fields] == texts
        assert cell["span"] == (2 if i == 6 else 1)
        assert (cell["clip"] == "clip") == (i not in (3, 4, 5))
        assert abs(cell["height"] - (minimum if 3 <= i <= 5 else 36*cell["span"])) < .5
    fixed, center, vertical, grow, tail, _, merged = [c["fields"] for c in cells[:7]]
    assert 1.9 < fixed[0]["top"] < 3 and fixed[3]["bottom"] < -25
    assert abs(center[0]["top"] - center[0]["bottom"]) < 1
    assert abs(tail[0]["bottom"]) < 1 and abs(grow[4]["bottom"]) < 1
    # HTML scales the table to the containing block. Its first line still
    # starts at the right cell margin, with a 16 pt pitch toward the left.
    for i, field in enumerate(vertical):
        assert abs(field["right"] - (5.4 + 16*i)) < 1
    assert vertical[2]["left"] > -1 and vertical[-1]["left"] < -30
    assert merged[3]["bottom"] > 6 and merged[5]["bottom"] < -20


def printed(data, edited=True, native=False):
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == 1
        page = doc[0]
        assert abs(page.rect.width-612) < 1 and abs(page.rect.height-792) < 1
        words = page.get_text("words")
        positions = {w[4]: [round(w[0], 2), round(w[1], 2)] for w in words}
        assert len(positions) == len(words)
        lead = "KeepEdit" if edited else "Keep"
        visible = {lead, "Shown", "Center", "V1", "V2", "Grow", "Next", "Third", "Fourth",
                   "Reach", "Tail", "Side", "Merge", "M2", "M3", "M4", "RowThree", "Right", "RowFour", "End"}
        assert visible <= positions.keys(), visible - positions.keys()
        assert not positions.keys() & fixture.CLIPPED
        assert abs(positions["Grow"][1] - positions[lead][1] - 34) < 1.5
        assert abs(positions["RowFour"][1] - positions["RowThree"][1] - 36) < 1.5
        assert abs(positions["Reach"][1] - positions["Grow"][1] - 64) < 1.5
        assert abs(positions["Reach"][1] - positions["Tail"][1]) < 1.5
        assert abs(positions["Merge"][1] - positions["Grow"][1] - 80) < 1.5
        if not native:
            assert positions.keys() == visible | {"V3", "M5"}, positions.keys() - visible
            assert abs(positions[lead][1]-59) < 1.5
            assert positions["V1"][0] > positions["V2"][0] > positions["V3"][0] > 504
            # The merged cell ends at 243 pt, halfway through M5. Text extraction
            # alone cannot tell if that glyph is only partly visible.
            def strip(top, bottom):
                return page.get_pixmap(matrix=pymupdf.Matrix(3, 3), clip=(59, top, 86, bottom)).samples
            assert min(strip(237, 242)) < 100 and min(strip(245, 265)) > 240
            # Hidden lines in each direction have red ink in the DOCX.
            colors = page.get_pixmap(clip=(40, 45, 565, 280)).color_count(colors=True)
            assert not any(r > 190 and g < 120 and b < 120 for r, g, b in colors)
        return positions


def verify(office, reports):
    source = fixture.source()
    assert source == (office/SOURCE).read_bytes()
    fixture.check(source, False)
    fixture.check((office/EDITED).read_bytes())
    browsers = {}
    for _, project, report, files in reports:
        name = BROWSERS[project]
        assert report["browser"] == name and report["browser_version"] and name not in browsers
        assert files.keys() == {EDITED, "row-heights.pdf", "row-heights.html"}
        fixture.check(files[EDITED])
        assert report["stages"].keys() == {"initial", "changed", "reopened", "html"}
        for stage, boxes in report["stages"].items():
            geometry(boxes, stage != "initial")
        table, = html.fromstring(files["row-heights.html"]).xpath("//table")
        for i, (cell, words) in enumerate(zip(table.xpath(".//td"), content(True), strict=True)):
            assert [p.text_content() for p in cell.xpath(".//p")] == words
            fixed = cell.xpath("./div[@data-writer-fixed]")
            if 3 <= i <= 5:
                assert not fixed
            else:
                assert len(fixed) == 1 and "overflow:clip" in fixed[0].get("style", "")
        browsers[name] = dict(version=report["browser_version"], stages=report["stages"],
                              positions_pt=printed(files["row-heights.pdf"]),
                              sha256={k:sha256(v).hexdigest() for k,v in files.items()})
    assert set(browsers) == set(BROWSERS.values())
    original, variant = [printed((office/"repacked-pages"/(label+".pdf")).read_bytes(), False, native=True)
                         for label in labels(SOURCE)]
    assert original == variant
    return dict(source_sha256=sha256(source).hexdigest(), browsers=browsers, libreoffice=original)


def controls(reports):
    expanded = deepcopy(reports)
    expanded[0][2]["stages"]["reopened"]["heights"][0] = 82
    clipped = deepcopy(reports)
    clipped[0][2]["stages"]["html"]["cells"][3]["clip"] = "clip"
    lost = deepcopy(reports)
    files = lost[0][3]
    files["row-heights.html"] = files["row-heights.html"].replace(b"OffGrid", b"Missing")
    leaked = deepcopy(reports)
    files = leaked[0][3]
    with pymupdf.open(stream=files["row-heights.pdf"], filetype="pdf") as doc:
        doc[0].draw_rect((61, 246, 72, 247), color=None, fill=(0,0,0))
        files["row-heights.pdf"] = doc.tobytes()
    return {"fixed-row-expanded": (verify, expanded), "minimum-row-clipped": (verify, clipped),
            "clipped-content-removed": (verify, lost), "merged-row-ink-overflow": (verify, leaked)}


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Table measurements require assertions")
    name, pdf = sys.argv[1:]
    assert name in (SOURCE, EDITED)
    print(json.dumps(printed(Path(pdf).read_bytes(), name == EDITED, native=True)))
