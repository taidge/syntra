"""Follow drawings anchored at text positions in a single multi-page paragraph."""
from xml.etree import ElementTree as ET
from zipfile import ZipFile
import re
import sys

import pymupdf

import print_probes
import probe_body_pictures as images
from writer_pagination import A, WP, W, note_document, note_parts

# Horizontal origin and offset, vertical origin and offset, leading lines, footnotes.
CASES = {
    "follow": ("character", 6, "line", 2, 0, True),
    "moved": ("character", 6, "line", 2, 10, True),
    "plain": ("character", 6, "line", 2, 0, False),
    "plain-left": ("leftMargin", 8, "line", 2, 0, False),
    "plain-page": ("character", 6, "page", 20, 0, False),
    "plain-top": ("character", 6, "topMargin", 8, 0, False),
    "raised": ("character", 6, "line", -2, 0, True),
    "column": ("column", 240, "line", 2, 0, True),
    "left": ("leftMargin", 8, "line", 2, 0, True),
    "top": ("character", 6, "topMargin", 8, 0, True),
}
MARKS = (4, 17, 37, 50)
ROWS = 55


def label(i):
    return f"Row{i:02}" + "a"*(i%6)


def fixture(case):
    *_, lead, notes = CASES[case]
    rows = []
    for i in range(-lead, ROWS):
        row = f'<w:r><w:t>{label(i)}</w:t></w:r>'
        if i in MARKS:
            row += images.badge(i, 18, 10, CASES[case][:4])
        row += f'<w:r><w:t xml:space="preserve">{" "*13}End{i:02}</w:t></w:r>'
        if notes and i in MARKS:
            row += f'<w:r><w:footnoteReference w:id="{i}"/></w:r>'
        rows.append(row)
    props = '<w:spacing w:before="0" w:after="0" w:line="400" w:lineRule="exact"/>'
    text = '<w:r><w:br/></w:r>'.join(rows)
    paragraph = f'<w:p><w:pPr>{props}</w:pPr>{text}</w:p>'
    return note_document(paragraph, [(i, f"Note{i}") for i in MARKS] if notes else [], body_badge=True)


def check_package(path):
    h, x, v, y, lead, notes = CASES[path.stem]
    if notes:
        doc, ids, contents = note_parts(path.read_bytes(), len(MARKS), breaks=(None,)*(ROWS+lead-1))
        assert [contents[i] for i in ids] == [[f"Note{i}"] for i in MARKS]
    else:
        with ZipFile(path) as archive:
            doc = ET.fromstring(archive.read("word/document.xml"))
        assert not list(doc.iter(W+"footnoteReference"))
    paragraph, = doc.findall(W+"body/"+W+"p")
    spacing = paragraph.find(W+"pPr/"+W+"spacing")
    assert (spacing.get(W+"line"), spacing.get(W+"lineRule")) == ("400", "exact")
    lines = [""]
    for node in paragraph.iter():
        if node.tag == W+"br":
            lines.append("")
        elif node.tag == W+"t":
            lines[-1] += node.text or ""
        elif node.tag == WP+"docPr":
            lines[-1] += "["+node.get("descr")+"]"
        elif node.tag == W+"footnoteReference":
            lines[-1] += "#"
    assert lines == [label(i) + (f"[Badge{i}]" if i in MARKS else "") + " "*13 +
                     f"End{i:02}" + ("#" if i in MARKS and notes else "") for i in range(-lead, ROWS)]
    for anchor, _ in zip(paragraph.iter(WP+"anchor"), MARKS, strict=True):
        assert anchor.find(WP+"wrapNone") is not None
        assert anchor.get("simplePos") in ("0", "false")
        extent = anchor.find(WP+"extent")
        assert [extent.get(k) for k in ("cx", "cy")] == ["228600", "127000"]
        crop, = anchor.iter(A+"srcRect")
        assert [int(crop.get(k)) for k in "ltrb"] == [20000, 10000, 30000, 20000]
        for axis, origin, offset in (("H", h, x), ("V", v, y)):
            pos = anchor.find(WP+"position"+axis)
            assert pos.get("relativeFrom") == origin and int(pos.findtext(WP+"posOffset")) == offset*12700


def measure(case, path, *, native=False):
    h, dx, v, dy, lead, notes = CASES[case]
    index = -lead
    anchors, differences, counts = [], [], []
    with pymupdf.open(path) as pdf:
        for n, page in enumerate(pdf, 1):
            # Syntra writes a footnote just after its reference in the PDF
            # stream. Compare the visible reading order across both readers.
            words = page.get_text("words", sort=True)
            rows = [w for w in words if w[4].startswith("Row")]
            assert rows and abs(rows[0][1]-36) < 10, "row origin"
            counts.append(len(rows))
            expected = []
            text, foot = "", ""
            for line, row in enumerate(rows):
                assert row[4] == label(index) and abs(row[1]-rows[0][1]-20*line) < 1, "row order"
                text += label(index)+f"End{index:02}"
                if index in MARKS:
                    # The right edge of the label gives the caret. The line
                    # origin follows the 36 pt page inset and 20 pt exact grid.
                    x = {"character": row[2], "column": 36, "leftMargin": 0}[h]+dx
                    y = (36+line*20 if v == "line" else 0)+dy
                    expected.append((index, x, y))
                    if notes:
                        text += r"(\d)"
                        foot += r"(\d)Note"+str(index)
                index += 1
            match = re.fullmatch(text+foot, "".join(w[4] for w in words))
            assert match, ("page text", n)
            if notes and expected:
                refs = [int(i) for i in match.groups()]
                count = len(expected)
                assert refs[:count] == refs[count:], "note number"
                if refs[:count] != list(range(5, 5+count)):
                    assert native, "numbering"
                    if "numbering" not in differences:
                        differences.append("numbering")
            if not native and sys.argv[1:2] != ["--word"]:
                links = page.get_links()
                assert len(links) == (len(expected) if notes else 0) and all(
                    l.get("page") == n-1 and l.get("nameddest", "").startswith("writer-footnote-")
                    for l in links), "destinations"
            frames = [images.cropped_box(img) for img in page.get_image_info()]
            assert len(frames) == len(expected), "drawing page"
            for (i, x, y), box in zip(expected, frames, strict=True):
                assert abs(box.width-18) < 1 and abs(box.height-10) < 1, "drawing extent"
                assert abs(box.x0-x) < 1, "horizontal position"
                assert abs(box.y0-y) < 1, "vertical position"
                images.check_ink(page, box)
                anchors.append([i, n, round(box.x0, 2), round(box.y0, 2)])
    assert index == ROWS and len(anchors) == len(MARKS)
    return dict(anchors_pt=anchors, rows=counts, differences=differences)


CONTROLS = {"missing": "plain", "shifted": "follow", "raised": "moved",
            "lost-margin": "plain-left", "wrong-page-y": "plain-page", "covered": "column"}


def damage(name, pdf):
    # The moved fixture does not reach the first drawing until page two.
    page = next(p for p in pdf if p.get_image_info())
    if name == "covered":
        page.draw_rect(images.cropped_box(page.get_image_info()[0]), color=None, fill=(1, 1, 1))
        return
    transforms = {"shifted": ".1 0", "raised": "0 .2", "lost-margin": "3 0", "wrong-page-y": "0 4"}
    transform = None if name == "missing" else ("1 0 0 1 "+transforms[name]).encode()
    images.change_drawing(page, transform)


def check_failure(name, path, error):
    reason = {"missing": "drawing page", "shifted": "horizontal position", "raised": "vertical position",
              "lost-margin": "horizontal position", "wrong-page-y": "vertical position", "covered": "image colors"}
    assert str(error) == reason[name], (path, error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure, controls=(CONTROLS, damage, check_failure))
