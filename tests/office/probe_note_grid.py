"""D02. Keep a floating note picture within its row across a table split."""
import pymupdf

import print_probes
from probe_note_indent import check_note, note_fixture
from probe_body_pictures import cropped_box, check_ink

# Drawing row, expected last row on the first page. Line00 and Line31
# are paragraphs outside the table.
CASES = {"early": (1, 20), "border": (21, 20), "tail": (30, 22)}


def fixture(case):
    return note_fixture(42.25, CASES[case][0], 32, table=True)


def check_package(path):
    check_note(path, 42.25, CASES[path.stem][0], 32, table=True)


def check_table_ink(page, last):
    # Both Writer builds emit all 20 text operators, but a clip can hide
    # Line20. Inspect the pixels under each glyph independently of extraction.
    runs = page.get_texttrace()
    assert ["".join(chr(c[0]) for c in run["chars"]) for run in runs] == [
        f"Line{i:02}" for i in range(1, 21)], "unexpected table text"
    scale = pymupdf.Matrix(3, 3)
    pix = page.get_pixmap(matrix=scale, colorspace=pymupdf.csGRAY)
    pixels = pix.samples_mv
    bounds = pymupdf.IRect(pix.irect)
    for number, run in enumerate(runs, 1):
        for _, _, _, box in run["chars"]:
            rect = (pymupdf.Rect(box) * scale).irect
            assert bounds.contains(rect), (number, box)
            count = sum(pixels[y * pix.stride + x] < 160
                        for y in range(rect.y0, rect.y1) for x in range(rect.x0, rect.x1))
            if number <= last:
                assert count >= 20, ("hidden glyph", number, box, count)
            else:
                assert count == 0, ("visible clipped glyph", number, box, count)


def truncated_native(case, doc, pages, images):
    last = len(pages[2])
    assert last in (19, 20)
    assert pages == [["Body1", "1Line00"], [], [f"Line{i:02}" for i in range(1,last+1)], ["Line31"]]
    check_table_ink(doc[2], last)
    differences = ["numbering starts at 1", "empty second page", f"rows {last+1} through 30 missing"]
    anchor = []
    if case == "tail":
        assert not images
        differences.append("missing final drawing")
    else:
        (page, box), = images
        assert page == 2 and abs(box.x0-185.4) < 1
        assert abs(box.width-30) < 1 and abs(box.height-24) < 1
        anchor = [page+1, *box]
        if case == "border":
            assert abs(box.y0-338.6) < 1 and box.y1 > doc[page].rect.height
            differences.append("drawing extends beyond paper")
        else:
            assert abs(box.y0-69.6) < 1
            check_ink(doc[page], box)
            words = doc[page].get_text("words", sort=True)
            assert words[1][1] < box.y1
            differences.append("drawing extends into next row")
    return dict(anchors_pt=anchor, differences=differences)


def check_borderless(doc, rows):
    # Do not mistake the footnote separator or the anchor for a table rule.
    for page, words in zip(doc, rows, strict=True):
        cells = [w for w in words if "Line01" <= w[4] <= "Line30"]
        top, bottom = cells[0][1]-2, cells[-1][3]+2
        for path in page.get_drawings():
            rect = path["rect"]
            if rect.y1 < top or rect.y0 > bottom:
                continue
            if (rect.height <= 3 and rect.width > 60) or (rect.width <= 3 and rect.height > 8):
                assert not (path["color"] or path["fill"]), "unexpected table rule"


def measure(case, path, *, native=False):
    at, last = CASES[case]
    with pymupdf.open(path) as doc:
        rows = [page.get_text("words", sort=True) for page in doc]
        labels = [[w[4] for w in page] for page in rows]
        images = [(p.number, cropped_box(im)) for p in doc for im in p.get_image_info()]
        if native and len(doc) == 4:
            return truncated_native(case, doc, labels, images)
        assert len(doc) == 2, "page count"
        assert labels == [["Body5","5"] + [f"Line{i:02}" for i in range(last+1)],
                          [f"Line{i:02}" for i in range(last+1,32)]], "row order and split"
        check_borderless(doc, rows)
        assert len(images) == 1, "drawing count"
        page, box = images[0]
        assert page == int(at > last), "drawing page"
        words = rows[0][2:] + rows[1]
        x, y = words[at][:2]
        origin = words[2][0]
        assert abs(origin-41.4) < .5 and abs(x-origin-42.25) < 1, "cell indent"
        assert abs(box.x0-origin-144) < 1 and abs(box.y0-y-7) < 1, "drawing position"
        assert abs(box.width-30) < 1 and abs(box.height-24) < 1, "drawing extent"
        assert box.y1 < 320.5 and abs(words[at+1][1]-box.y1) < 1.5, "row clearance"
        for i in range(1,30):
            if i not in (at, last):
                assert 10 < words[i+1][1]-words[i][1] < 14, "unrelated row spacing"
        check_ink(doc[page], box)
        return dict(anchors_pt=[page+1, *box], last_row=last)


CONTROLS = {"short": "border", "hidden": "early", "moved": "tail", "vertical": "early", "horizontal": "tail"}


def damage(name, pdf):
    if name in ("horizontal", "vertical"):
        page = pdf[int(name == "horizontal")]
        if name == "horizontal":
            page.draw_line((36, 60), (394, 60), width=.75)
        else:
            page.draw_line((36, 72), (36, 315), width=.75)
        return
    page = pdf[int(name != "hidden")]
    image, = page.get_image_info(xrefs=True)
    box = cropped_box(image)
    if name == "hidden":
        page.draw_rect(box, color=None, fill=(1,1,1))
    elif name == "moved":
        pdf[0].insert_image(pymupdf.Rect(image["bbox"]), xref=image["xref"])
        page.add_redact_annot(box)
        page.apply_redactions(images=1, graphics=0)
    else:
        # Let a later line overlap the drawing without moving its anchor.
        word, = page.search_for("Line22")
        page.add_redact_annot(word + (1,2,-1,-2))
        page.apply_redactions(images=0, graphics=0)
        page.insert_text((word.x0, box.y1+2), "Line22", fontsize=11)


def check_failure(name, path, error):
    reason = {"hidden":"image colors", "moved":"drawing page", "short":"row clearance",
              "vertical":"unexpected table rule", "horizontal":"unexpected table rule"}
    assert error.args == (reason[name],), (name, path, error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         measure_other=True, controls=(CONTROLS, damage, check_failure),
                         check_prints=lambda folder: print_probes.check_pages(folder, CASES))
