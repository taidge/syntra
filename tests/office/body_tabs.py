"""Validate the tabbed editor, HTML and print at physical paragraph coordinates."""
from copy import deepcopy
from hashlib import sha256
from itertools import islice
from pathlib import Path
import json
import re
import sys

import pymupdf

from browser_inputs import BROWSERS
import repacked_pages

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
import writer_tabs as fixture

ANCHORS = [[27, 96, 186, 282, 393], [27, 96, 186, 282, 393], [0, 156, 312],
           [0, 105, 216, 340], [0, 30, 60], [0, 189, 360],
           [180], [180], [180], [180], [180], [0], [0, 360]]
ALIGN = ["ssced", "ssced", "ssd", "sesd", "sss", "sce", "d", "d", "d", "d", "d", "s", "ss"]


def target_text(edited):
    return [line.replace("ABC", "ABCDEF") if edited else line for line in fixture.TEXT]


def visual_lines(i, text):
    if i == 12:
        # The first token ends the first visual line without a stored break.
        return text.split(" ")
    return text.lstrip("\t").splitlines()


def line_targets(i, count):
    # The line before the soft wrap has only its leading edge.
    return [0] if i == 12 and count == 1 else ANCHORS[i]


def anchors(i, fields, delta=0.6):
    actual = []
    targets = line_targets(i, len(fields))
    for glyphs, alignment, target in zip(fields, ALIGN[i][:len(targets)], targets, strict=True):
        xs = [x for _, a, b in glyphs for x in (a, b)]
        sign = -1 if i in fixture.RTL else 1
        assert all(0 < sign*(b-a) < 30 for _, a, b in glyphs)
        if alignment == "d":
            # The start of the period, or the boundary between integer and unit.
            x = next((a for c, a, _ in glyphs if c in ".k"), None)
            assert x is not None
        elif alignment == "c":
            x = (min(xs)+max(xs))/2
        else:
            x = max(xs) if alignment == "e" else min(xs)
        assert delta is None or abs(x-target) < delta, (i, alignment, target, x)
        actual.append(round(x, 2))
    return actual


def dom(rows, edited):
    results = []
    for i, (row, expected) in enumerate(zip(rows, target_text(edited), strict=True)):
        assert row["text"] == expected and row["rtl"] == (i in fixture.RTL)
        assert row["cell"] == (i >= fixture.BODY) and row["implicit"] == (6 <= i <= 9)
        if i >= fixture.BODY:
            assert row["lines"] == ([0, 34] if i == 12 else [0])
        leaders = [leader or "none" for _, kind, leader in fixture.STOPS[i] if kind != "clear"]
        per_line = expected.splitlines()[0].count("\t")
        assert row["leaders"] == (leaders[:per_line] or ["none"]*per_line) * len(expected.splitlines())
        glyphs = iter(row["glyphs"])
        for line in visual_lines(i, expected):
            fields = []
            for word in line.split("\t"):
                field = list(islice(glyphs, len(word)))
                assert "".join(c for c, *_ in field) == word
                fields.append(field)
            results.append(anchors(i, fields))
        assert next(glyphs, None) is None
    return results


def leaders(page, i, y):
    # Sample empty stretches halfway between fields, in points from the
    # logical start margin. No text here can be mistaken for a leader.
    probes = {0: [60, 140, 215, 320], 1: [60, 140, 215, 320], 2: [88], 3: [50], 5: [88]}
    stops = [leader for _, kind, leader in fixture.STOPS[i] if kind != "clear"]
    for x, kind in zip(probes.get(i, []), stops):
        x = 558-x if i in fixture.RTL else x+54
        image = page.get_pixmap(matrix=pymupdf.Matrix(4, 4), clip=(x-8, y-12, x+8, y+2),
                                colorspace=pymupdf.csGRAY)
        data, w = image.samples, image.width
        ink = [sum(p < 210 for p in data[j:j+w])/w for j in range(0, len(data), w)]
        active = [j for j, density in enumerate(ink) if density > .12]
        if kind is None:
            assert not active
            continue
        assert active, (kind, y)
        offset = y - (image.y + (min(active)+max(active)+1)/2)/4
        low, high = {"dot": (-.5, 2), "hyphen": (2, 6), "middleDot": (3, 7),
                     "underscore": (-.5, 2), "heavy": (-.5, 2)}[kind]
        assert low < offset < high, (kind, offset)
        if kind in ("underscore", "heavy"):
            assert min(ink[j] for j in active) > .95
            assert (len(active) >= 5) == (kind == "heavy")
        else:
            assert max(ink) < .97, (kind, ink)


def measure(pdf, edited, native=False):
    results = []
    with pymupdf.open(stream=pdf, filetype="pdf") as document:
        assert len(document) == 1
        page = document[0]
        assert abs(page.rect.width-612) < 1
        # Print CSS gives the zero-padding cells a one-pixel collapsed
        # border. Use its inside edge, avoiding a systematic .75pt bias.
        if not native:
            borders = [path["rect"] for path in page.get_drawings() if path["type"] == "f"]
        chars_on_page = []
        for block in page.get_text("rawdict")["blocks"]:
            for line in block.get("lines", []):
                for span in line["spans"]:
                    for char in span["chars"]:
                        c = char["c"]
                        if c.isspace() or c in "\u200e\u200f":
                            continue
                        l, _, r, _ = char["bbox"]
                        chars_on_page.append((char["origin"][1], l, r, c))
        lines = {}
        for y, l, r, c in sorted(chars_on_page, reverse=True):
            # The bold run can sit up to two points above the baseline.
            if not lines or baseline-y > 2:
                baseline = y
                lines[baseline] = []
            lines[baseline].append((l, r, c))
        expected = [(i, text) for i, p in enumerate(target_text(edited)) for text in visual_lines(i, p)]
        for (i, text), (y, row) in zip(expected, sorted(lines.items()), strict=True):
            if not native:
                leaders(page, i, y)
            rtl = i in fixture.RTL
            # Readers may print the leaders as characters instead of graphics.
            row.sort()
            visual = "".join(c for _, _, c in row)
            words = text.split("\t")
            if rtl:
                words.reverse()
            joiner = r"[.·_\-]*" if native else ""
            pattern = joiner.join("(" + re.escape(value) + ")" for value in words)
            match = re.fullmatch(pattern, visual)
            assert match, (text, visual)
            left, right = 54, 558
            if i >= fixture.BODY and not native:
                vertical = [r for r in borders if r.y0 < y < r.y1 and .65 < r.width < .85]
                edges = [r for r in vertical if abs(r.x0-54) < .1 or abs(r.x1-558) < .1]
                assert len(edges) == 2, (y, edges)
                left = min(r.x1 for r in edges)
                right = max(r.x0 for r in edges)
            fields = []
            for k in range(1, 1+len(words)):
                fields.append([(c, right-a if rtl else a-left, right-b if rtl else b-left)
                               for a, b, c in row[slice(*match.span(k))]])
            if rtl:
                fields.reverse()
            results.append(anchors(i, fields, None))
    differences = []
    for (i, text), observed in zip(expected, results, strict=True):
        for value, actual, target in zip(text.split("\t"), observed, line_targets(i, len(observed)), strict=True):
            if abs(actual-target) > .85:
                differences.append(dict(row=text[0] if i < fixture.BODY else f"cell-{i+1-fixture.BODY}", field=value, anchor_pt=actual, expected_pt=target))
    assert native or not differences, differences
    return dict(anchors_pt=results, differences=differences)


def html_export(data):
    from lxml import html

    root = html.fromstring(data.decode("utf-8"))
    rows = root.xpath("//p[@data-writer-tabs]")
    assert [p.text_content() for p in rows] == target_text(True)
    for i, row in enumerate(rows):
        assert bool(row.xpath("ancestor::td")) == (i >= fixture.BODY)
        stops = json.loads(row.get("data-writer-tabs"))
        assert [(s["position"]/20, s["kind"], s.get("leader")) for s in stops] == fixture.STOPS[i]
        assert ("direction:rtl" in row.get("style", "")) == (i in fixture.RTL)
    scripts = root.xpath("//script")
    assert len(scripts) == 1 and scripts[0].get("data-writer-default-tab") == "600"
    assert scripts[0].get("type") == "module" and not scripts[0].get("src")
    module = Path(__file__).resolve().parents[2]/"crates/print/src/writer_tabs.js"
    assert scripts[0].text.startswith(module.read_text(encoding="utf-8"))


def verify(office, reports):
    source = fixture.source()
    assert (office/"writer-body-tabs.docx").read_bytes() == source
    fixture.check(source)
    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        assert files.keys() == {"body-tabs-edited.docx", "body-tabs.html", "body-tabs.pdf"}
        fixture.check(files["body-tabs-edited.docx"], True)
        html_export(files["body-tabs.html"])
        stages = report["stages"]
        assert stages.keys() == {"initial", "edited", "html"}
        positions = {name: dom(rows, name != "initial") for name, rows in stages.items()}
        positions["pdf"] = measure(files["body-tabs.pdf"], True)["anchors_pt"]
        browsers[browser] = dict(anchors_pt=positions, version=report["browser_version"],
                                 sha256={k: sha256(v).hexdigest() for k, v in files.items()})
    assert set(browsers) == set(BROWSERS.values())
    source_label, variant_label = repacked_pages.labels("writer-body-tabs.docx")
    native = [native_layout(office/"repacked-pages"/(label+".pdf"), False)
              for label in (source_label, variant_label)]
    assert native[0] == native[1]
    return dict(browsers=browsers, source_sha256=sha256(source).hexdigest(), libreoffice=native[0])


def controls(reports):
    moved = deepcopy(reports)
    for glyph in moved[0][2]["stages"]["edited"][1]["glyphs"]:
        if glyph[0] == ".":
            glyph[1] += 3
            glyph[2] += 3
    stale = deepcopy(reports)
    stale[0][2]["stages"]["html"] = stale[0][2]["stages"]["initial"]
    changed = deepcopy(reports)
    exported = changed[0][3]["body-tabs.html"]
    changed[0][3]["body-tabs.html"] = exported.replace(b"6240", b"6400", 1)
    swapped = deepcopy(reports)
    swapped[0][2]["stages"]["initial"][2]["leaders"][0] = "dot"
    phantom = deepcopy(reports)
    phantom[0][2]["stages"]["edited"][6]["text"] = "\t14.75"
    unwrapped = deepcopy(reports)
    unwrapped[0][2]["stages"]["html"][12]["lines"] = [0]
    doubled = deepcopy(reports)
    doubled[0][2]["stages"]["initial"][10]["implicit"] = True
    blank = deepcopy(reports)
    files = blank[0][3]
    with pymupdf.open(stream=files["body-tabs.pdf"], filetype="pdf") as doc:
        doc[0].draw_rect((100, 50, 130, 73), color=None, fill=(1, 1, 1))
        files["body-tabs.pdf"] = doc.tobytes()
    return {"missing-body-tabs-browser": (verify, reports[1:]),
            "shifted-rtl-decimal": (verify, moved),
            "stale-body-tabs-html": (verify, stale),
            "wrong-html-tab-stop": (verify, changed),
            "synthetic-tab-in-cell-text": (verify, phantom),
            "implicit-and-explicit-tab": (verify, doubled),
            "lost-automatic-wrap": (verify, unwrapped),
            "wrong-body-leader": (verify, swapped),
            "erased-printed-leader": (verify, blank)}


def native_layout(path, edited):
    return measure(Path(path).read_bytes(), edited, native=True)


VERTICAL_MODES = ("vertical-rl", "vertical-rl", "sideways-lr", "vertical-lr", "vertical-rl")


def vertical_print(data, texts, *, native=False, compare=False):
    # Letter with 54 pt margins. The second page has four 126 pt cells.
    # Check the real glyph origins, independent of DOM measurements.
    rows = [[] for _ in texts]
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == 2
        for page in doc:
            assert abs(page.rect.width-612) < 1 and abs(page.rect.height-792) < 1
            for block in page.get_text("rawdict")["blocks"]:
                for line in block.get("lines", []):
                    for span in line["spans"]:
                        for char in span["chars"]:
                            if char["c"] in "\u200e\u200f \t":
                                continue
                            x, y = char["origin"]
                            i = 0 if page.number == 0 else 1 + int((x-54)//126)
                            assert (i == 0 and page.number == 0) or 1 <= i <= 4
                            assert abs(x - [549, 165, 197, 314, 543][i]) < 6, (i, x)
                            assert line["dir"] == (0, -1 if i == 2 else 1)
                            rows[i].append((char["c"], 414-y if i == 2 else y-54))
    result, differences = [], []
    for i, (row, text) in enumerate(zip(rows, texts, strict=True)):
        if compare and i == 3 and not row:
            differences.append(dict(cell=i, missing=text))
            result.append([])
            continue
        # Some native writers emit leader dots as literal glyphs.
        if native and i < 3:
            end = 1
            while end < len(row) and row[end][0] == ".":
                end += 1
            del row[1:end]
        assert "".join(c for c, _ in row) == text.replace("\t", ""), row
        anchors = [y for c, y in row if c == "."]
        if i < 3:
            anchors[:0] = [row[0][1], row[1][1]]
        expected = [12, 96, 216] if i < 3 else [216]
        for actual, target in zip(anchors, expected, strict=True):
            if abs(actual-target) >= 1.3:
                differences.append(dict(cell=i, anchor_pt=actual, expected_pt=target))
        result.append(anchors)
    assert compare or not differences, differences
    return dict(anchors_pt=result, differences=differences)


def verify_vertical(office, reports):
    from lxml import html
    import vertical_tabs

    data = vertical_tabs.source()
    assert (office/"writer-vertical-tabs.docx").read_bytes() == data
    vertical_tabs.check(data, False)
    vertical_tabs.check((office/"vertical-tabs-edited.docx").read_bytes())
    texts = [s.replace("One", "OneMore") for s in vertical_tabs.TEXT]
    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        assert files.keys() == {"vertical-tabs-edited.docx", "vertical-tabs.html", "vertical-tabs.pdf"}
        vertical_tabs.check(files["vertical-tabs-edited.docx"])
        stages = report["stages"]
        assert stages.keys() == {"initial", "changed", "reopened", "html"}
        for stage, rows in stages.items():
            assert [row["text"] for row in rows] == (vertical_tabs.TEXT if stage == "initial" else texts)
            assert tuple(row["mode"] for row in rows) == VERTICAL_MODES
            assert rows[0]["width"] > 600 and abs(rows[0]["startInset"]) < 1
            for i, row in enumerate(rows):
                expected = [96, 216] if i < 3 else [216]
                assert len(row["stops"]) == len(expected)
                assert all(abs(a-b) < .65 for a, b in zip(row["stops"], expected, strict=True))
                if i:
                    assert abs(row["height"]*.75-360) < 1
        root = html.fromstring(files["vertical-tabs.html"].decode("utf8"))
        rows = root.xpath("//p[@data-writer-tabs]")
        assert [p.text_content() for p in rows] == texts
        assert "height:360pt" in root.xpath("//tr")[0].get("style")
        for i, p in enumerate(rows):
            where = p.getparent().get("style", "")
            assert "writing-mode:" + VERTICAL_MODES[i] + ";" in where
            assert ("text-orientation:sideways" in where) == (i in (3, 4))
            stops = [(t["kind"], t["position"]) for t in json.loads(p.get("data-writer-tabs"))]
            assert stops == ([("left", 1920)] if i < 3 else []) + [("decimal", 4320)]
        [script] = root.xpath("//script")
        module = Path(__file__).resolve().parents[2]/"crates/print/src/writer_tabs.js"
        assert script.text.startswith(module.read_text(encoding="utf8"))
        browsers[browser] = dict(version=report["browser_version"],
                                 pdf_anchors_pt=vertical_print(files["vertical-tabs.pdf"], texts)["anchors_pt"],
                                 sha256={k: sha256(v).hexdigest() for k, v in files.items()})
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha256(data).hexdigest(), browsers=browsers)


def vertical_controls(reports):
    moved = deepcopy(reports)
    moved[0][2]["stages"]["reopened"][2]["stops"][1] += 5
    rotated = deepcopy(reports)
    rotated[0][2]["stages"]["changed"][2]["mode"] = "vertical-rl"
    stale = deepcopy(reports)
    stale[0][3]["vertical-tabs.html"] = stale[0][3]["vertical-tabs.html"].replace(b"4320", b"4040", 1)
    shifted = deepcopy(reports)
    files = shifted[0][3]
    with pymupdf.open(stream=files["vertical-tabs.pdf"], filetype="pdf") as doc:
        doc[0].set_cropbox(pymupdf.Rect(12, 0, 612, 792))
        files["vertical-tabs.pdf"] = doc.tobytes()
    left = deepcopy(reports)
    files = left[0][3]
    with pymupdf.open(stream=files["vertical-tabs.pdf"], filetype="pdf") as doc, pymupdf.open() as moved_page:
        page = moved_page.new_page(width=612, height=792)
        page.show_pdf_page(pymupdf.Rect(-24, 0, 588, 792), doc, 0)
        moved_page.insert_pdf(doc, from_page=1, to_page=1)
        files["vertical-tabs.pdf"] = moved_page.tobytes()
    return {"moved-vertical-column": (verify_vertical, left),
            "missing-vertical-browser": (verify_vertical, reports[1:]),
            "shifted-vertical-decimal": (verify_vertical, moved),
            "reversed-cell-flow": (verify_vertical, rotated),
            "wrong-vertical-stop": (verify_vertical, stale),
            "cropped-vertical-page": (verify_vertical, shifted)}


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Tab measurements require assertions")
    name, pdf = sys.argv[1:]
    if name in ("writer-vertical-tabs.docx", "vertical-tabs-edited.docx"):
        import vertical_tabs
        texts = [s.replace("One", "OneMore") if name == "vertical-tabs-edited.docx" else s
                 for s in vertical_tabs.TEXT]
        print(json.dumps(vertical_print(Path(pdf).read_bytes(), texts, native=True)))
    else:
        assert name in ("writer-body-tabs.docx", "body-tabs-edited.docx")
        layout = native_layout(pdf, name == "body-tabs-edited.docx")
        print(json.dumps(layout))
        sys.exit(bool(layout["differences"]))
