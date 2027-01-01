"""Check picture placement, cropping and note ownership inside one long paragraph."""
import re
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

import print_probes
import probe_body_lines as body
from writer_pagination import A, WP, W, citations, note_document, note_paragraph, note_parts

# Width and height in points, and the words immediately following each image.
CASES = {
    "inline": (30, 12, (0, 60, 148, 196)),
    "wide": (315, 42, (36, 60, 120, 196)),
    "alone": (351, 42, (36, 60, 120, 196)),
    "above": (180, 60, (110,)),
    "margin": (24, 15, (0,)),
    "square": (90, 48, (0,)),
    "inner": (90, 48, (110,)),
}
WRAPPED = ("square", "inner")


def badge(index, width, height, position=None, wrap=None):
    floating = position is not None
    xml = citations.drawing(floating, "footnote")
    xml = xml.replace('cx="381000" cy="304800"', f'cx="{width*12700}" cy="{height*12700}"')
    xml = xml.replace(f'id="{1+floating}"', f'id="{index+1}"')
    xml = xml.replace("Foot badge", f"Badge{index}").replace("End badge", f"Badge{index}")
    if floating:
        xml = xml.replace('l="30000" t="20000" r="20000" b="10000"',
                          'l="20000" t="10000" r="30000" b="20000"')
        xml = xml.replace('distL="9525" distT="19050" distR="28575" distB="38100"',
                          'distL="0" distT="0" distR="76200" distB="0"')
        h, x, v, y = position
        xml = xml.replace('relativeFrom="column"', f'relativeFrom="{h}"')
        xml = xml.replace('relativeFrom="paragraph"', f'relativeFrom="{v}"')
        xml = xml.replace(">1371600<", f">{x*12700}<").replace(">457200<", f">{y*12700}<")
        if wrap:
            xml = xml.replace("<wp:wrapNone/>", wrap)
    ns = "http://schemas.openxmlformats.org/drawingml/2006/"
    return (f'<w:r xmlns:r="{citations.R}" xmlns:wp="{ns}wordprocessingDrawing" xmlns:a="{ns}main" '
            f'xmlns:pic="{ns}picture">{xml}</w:r>')


def drawing(case, index):
    width, height, _ = CASES[case]
    if case == "margin":
        return badge(index, width, height, ("leftMargin", 6, "page", 50))
    if case in (*WRAPPED, "above"):
        wrap = "<wp:wrapTopAndBottom/>" if case == "above" else '<wp:wrapSquare wrapText="right"/>'
        return badge(index, width, height, ("column", 0, "paragraph", 0), wrap)
    return badge(index, width, height)


def fixture(case):
    runs = []
    for i in range(body.ENDS[-1]):
        if i in CASES[case][2]:
            runs.append(drawing(case, i))
        word = f"X{i:04}" + ("" if i+1 in body.ENDS else " ")
        runs.append(f'<w:r><w:t xml:space="preserve">{word}</w:t></w:r>')
        if i+1 in body.ENDS[:-1]:
            runs.append(f'<w:r><w:footnoteReference w:id="{body.ENDS.index(i+1)+1}"/></w:r>')
    props = '<w:spacing w:before="0" w:after="0" w:line="340" w:lineRule="atLeast"/>'
    text = note_paragraph("Lead") + f'<w:p><w:pPr>{props}</w:pPr>{"".join(runs)}</w:p>' + note_paragraph("Closing")
    notes = [(1, "First"), (2, "Second"), (3, [f"Para{i:03}" for i in range(41)]), (4, "Fourth")]
    return note_document(text, notes, body_badge=True)


def check_package(path):
    case = path.stem
    width, height, indices = CASES[case]
    doc, ids, notes = note_parts(path.read_bytes(), 4)
    assert [notes[i] for i in ids] == [["First"], ["Second"], [f"Para{i:03}" for i in range(41)], ["Fourth"]]
    _, p, _ = doc.findall(W+"body/"+W+"p")
    spacing = p.find(W+"pPr/"+W+"spacing")
    assert (spacing.get(W+"line"), spacing.get(W+"lineRule")) == ("340", "atLeast")
    stream = []
    for node in p.iter():
        if node.tag == W+"t":
            stream.append(node.text or "")
        elif node.tag == W+"footnoteReference":
            stream.append("#")
        elif node.tag == WP+"docPr":
            stream.append("["+node.get("descr")+"]")
    expected = "".join((f"[Badge{i}]" if i in indices else "") + f"X{i:04}" +
                       ("#" if i+1 in body.ENDS[:-1] else "" if i+1 == body.ENDS[-1] else " ")
                       for i in range(body.ENDS[-1]))
    assert "".join(stream) == expected, "drawing and reference order"
    with ZipFile(path) as archive:
        rels = ET.fromstring(archive.read("word/_rels/document.xml.rels"))
        images = {r.get("Id"): r.get("Target") for r in rels if r.get("Type") == citations.R+"/image"}
        for drawing, _ in zip(p.iter(W+"drawing"), indices, strict=True):
            frame, = drawing
            extent = frame.find(WP+"extent")
            assert [int(extent.get(k)) for k in ("cx", "cy")] == [width*12700, height*12700]
            crop, = frame.iter(A+"srcRect")
            assert [int(crop.get(k)) for k in "ltrb"] == [20000, 10000, 30000, 20000]
            image, = frame.iter(A+"blip")
            target = images[image.get("{"+citations.R+"}embed")]
            assert archive.read("word/"+target) == citations.bitmap(False)
            if case in ("inline", "wide", "alone"):
                assert frame.tag == WP+"inline"
                continue
            assert frame.tag == WP+"anchor"
            axes = [frame.find(WP+"position"+k) for k in "HV"]
            position = [(a.get("relativeFrom"), int(a.findtext(WP+"posOffset"))) for a in axes]
            if case == "margin":
                assert position == [("leftMargin", 76200), ("page", 635000)]
                assert frame.find(WP+"wrapNone") is not None
            else:
                assert position == [("column", 0), ("paragraph", 0)]
                if case == "above":
                    assert frame.find(WP+"wrapTopAndBottom") is not None
                else:
                    assert frame.find(WP+"wrapSquare").get("wrapText") == "right"
                    assert frame.get("distR") == "76200"


def cropped_box(image):
    # Both printers paint the complete bitmap through a clipping rectangle.
    # Reconstruct the visible frame from the asymmetric source crop.
    x, y, right, bottom = image["bbox"]
    w, h = right-x, bottom-y
    return pymupdf.Rect(x+.2*w, y+.1*h, x+.7*w, y+.8*h)


def check_ink(page, box):
    pixels = page.get_pixmap()
    colors = [(240, 40, 40), (0, 180, 60), (0, 80, 240), (240, 200, 0)]
    for i, expected in enumerate(colors):
        x = box.x0 + box.width*(.25 if i%2 == 0 else .75)
        y = box.y0 + box.height*(.25 if i < 2 else .75)
        actual = pixels.pixel(round(x), round(y))
        assert all(abs(a-b) < 16 for a, b in zip(actual, expected)), "image colors"


def measure(case, path, *, native=False):
    # These documents use the same character stream and four reference
    # offsets as the compact sample, with extra spaces and pictures.
    result = body.measure("compact", path, native=native)
    width, height, indices = CASES[case]
    words, frames = [], []
    with pymupdf.open(path) as pdf:
        for n, page in enumerate(pdf, 1):
            flags = pymupdf.TEXTFLAGS_RAWDICT & ~pymupdf.TEXT_PRESERVE_IMAGES
            blocks = page.get_text("rawdict", flags=flags)["blocks"]
            words.extend((n, *c["origin"]) for b in blocks for line in b.get("lines", [])
                         for span in line["spans"] for c in span["chars"] if c["c"] == "X")
            frames.extend((n, cropped_box(image)) for image in page.get_image_info())
        assert len(words) == body.ENDS[-1], "word count"
        assert len(frames) == len(indices), "drawing count"
        for (n, box), index in zip(frames, indices, strict=True):
            assert abs(box.width-width) < 1 and abs(box.height-height) < 1, "drawing extent"
            if case in WRAPPED:
                assert n == 1 and abs(box.x0-36) < 1 and abs(box.y0-52) < 1, "float origin"
                # Three rows must avoid the picture. The fourth reclaims its width.
                rows = {}
                for word_page, x, y in words:
                    if word_page == n:
                        rows.setdefault(round(y), x)
                starts = list(rows.values())[:4]
                assert len(starts) == 4 and all(abs(x-132) < 1 for x in starts[:3]), "float gap"
                assert abs(starts[3]-36) < 1, "width after float"
            elif case == "above":
                assert n == words[0][0] and abs(box.x0-36) < 1, "float origin"
                if n != 1 or abs(box.y0-52) >= 1:
                    assert native, "float origin"
                    result["differences"].append("paragraph start")
                assert 8 < words[0][2]-box.y1 < 17, "top and bottom wrap"
            elif case == "margin":
                assert n == 1 and abs(box.x0-6) < 1 and abs(box.y0-50) < 1, "page margin"
            else:
                word_page, x, y = words[index]
                # A drawing may fill the end of a line. Its next word then
                # starts at the left margin on the following line.
                same = abs(y-box.y1) < 1 and abs(x-box.x1) < 1
                next_line = abs(y-box.y1-17) < 1 and abs(x-36) < 1
                if word_page != n or not (next_line or (same and case != "alone")):
                    assert native, "inline baseline"
                    if "inline spacing" not in result["differences"]:
                        result["differences"].append("inline spacing")
                if index:
                    prev, px, py = words[index-1]
                    assert prev < n or (prev == n and (py < box.y0 or
                            (abs(py-box.y1) < 1 and px < box.x0))), "preceding word"
            check_ink(pdf[n-1], box)
    result["anchors_pt"]["drawings"] = [[n, *[round(v, 2) for v in box]] for n, box in frames]
    return result


CONTROLS = {"missing": "inline", "covered": "alone", "moved": "inner", "scaled": "wide",
            "raised": "inline", "shifted": "margin"}


def damage(name, pdf):
    page = pdf[0]
    if name == "covered":
        page.draw_rect(cropped_box(page.get_image_info()[0]), color=None, fill=(1, 1, 1))
        return
    # The margin image is painted through a separate full-page form, in points.
    # Other frames use the unit square of the image XObject.
    transforms = {"moved": b"1 0 0 1 .05 0", "scaled": b".8 0 0 1 0 0",
                  "raised": b"1 0 0 1 0 .2", "shifted": b"1 0 0 1 3 0"}
    change_drawing(page, transforms.get(name))


def change_drawing(page, transform):
    pdf = page.parent
    replacement = b"" if transform is None else b"q "+transform+br" cm \g<0> Q"
    for content in page.get_contents():
        stream, count = re.subn(rb"/\w+ Do\b", replacement, pdf.xref_stream(content), count=1)
        if count:
            pdf.update_stream(content, stream)
            return
    raise AssertionError("missing drawing operation")


def check_failure(name, path, error):
    reason = {"missing": "drawing count", "covered": "image colors", "moved": "float origin",
              "scaled": "drawing extent", "raised": "inline baseline", "shifted": "page margin"}
    assert str(error) == reason[name], (path, error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure, controls=(CONTROLS, damage, check_failure))
