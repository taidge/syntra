"""Floating pictures sharing a sheet and anchors at automatic line breaks."""
import re
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

import print_probes
import probe_body_pictures as images
from writer_pagination import W, WP, note_document, note_paragraph, note_parts

# X, Y, allowOverlap and behindDoc. Coordinates in points.
GROUPS = {
    "allowed": [(72, 30, True, False), (88, 40, True, False)],
    "stack": [(72, 30, False, False), (88, 40, False, False), (76, 44, False, False)],
    "layers": [(72, 30, False, True), (88, 40, True, False), (170, 30, False, True)],
    "mixed": [(72, 30, True, False), (88, 40, False, False), (170, 30, False, False)],
    "sheets": [(72, 30, False, False), (88, 40, False, False)],
    "bottom": [(72, 280, False, False), (88, 286, False, False)],
    "identical": [(72, 30, False, False), (72, 30, False, False)],
    "right": [(72, 30, False, False), (88, 40, False, False)],
    "left": [(320, 30, False, False), (332, 40, False, False)],
}
SIDE = {"right": 157, "left": 307}
AUTO = ("auto", "auto-notes", "bare")
CASES = (*GROUPS, *AUTO)
WORDS = 216
MARKS = (11, 12, 13, 24, 72, 132, 143, 144, 145, 156, 180, 204)


def fixture(case):
    if case in AUTO:
        runs = []
        for i in range(WORDS):
            if case != "bare" and i in MARKS:
                runs.append(images.badge(i, 8, 4, ("character", 0, "line", 17)))
            word = f"X{i:03}"+(" " if i+1 < WORDS else "")
            runs.append('<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
                        f'<w:sz w:val="20"/></w:rPr><w:t xml:space="preserve">{word}</w:t></w:r>')
        props = '<w:spacing w:before="0" w:after="0" w:line="440" w:lineRule="exact"/>'
        text = f'<w:p><w:pPr>{props}</w:pPr>{"".join(runs)}</w:p>'
        if case == "auto-notes":
            text += note_paragraph("Closing", 1)
            return note_document(text, [(1, "Tail")], body_badge=True)
        return note_document(text, [], body_badge=True)
    text = ""
    for sheet in range(2 if case == "sheets" else 1):
        for i, (x, y, allow, behind) in enumerate(GROUPS[case]):
            badge = images.badge(10*sheet+i, 48, 190 if case in SIDE else 28, ("column", x, "paragraph", y-16*i))
            badge = badge.replace('allowOverlap="1"', f'allowOverlap="{int(allow)}"')
            badge = badge.replace('behindDoc="0"', f'behindDoc="{int(behind)}"')
            p = note_paragraph(f"Label{sheet}{i}")
            if sheet and not i:
                p = p.replace("<w:pPr>", "<w:pPr><w:pageBreakBefore/>")
            text += p.replace("</w:p>", badge+"</w:p>")
    return note_document(text, [], body_badge=True)


def check_package(path):
    case = path.stem
    if case == "auto-notes":
        doc, ids, notes = note_parts(path.read_bytes(), 1)
        assert notes[ids[0]] == ["Tail"]
    else:
        with ZipFile(path) as archive:
            doc = ET.fromstring(archive.read("word/document.xml"))
    if case in AUTO:
        paragraph = doc.find(W+"body/"+W+"p")
        assert not list(paragraph.iter(W+"br"))
        content = []
        for e in paragraph.iter():
            if e.tag == W+"t":
                content.append(e.text or "")
            elif e.tag == WP+"docPr":
                content.append("["+e.get("descr")+"]")
        marks = () if case == "bare" else MARKS
        assert "".join(content) == " ".join((f"[Badge{i}]" if i in marks else "") + f"X{i:03}"
                                            for i in range(WORDS))
        for a, _ in zip(paragraph.iter(WP+"anchor"), marks, strict=True):
            assert a.find(WP+"positionH").get("relativeFrom") == "character"
            assert a.find(WP+"positionV").get("relativeFrom") == "line"
            assert a.findtext(WP+"positionH/"+WP+"posOffset") == "0"
            assert a.findtext(WP+"positionV/"+WP+"posOffset") == str(17*12700)
        return
    group = GROUPS[case]
    paragraphs = doc.findall(W+"body/"+W+"p")
    assert len(paragraphs) == len(group)*(2 if case == "sheets" else 1)
    for j, paragraph in enumerate(paragraphs):
        i = j % len(group)
        x, y, allow, behind = group[i]
        anchor, = paragraph.iter(WP+"anchor")
        assert anchor.find(WP+"wrapNone") is not None
        assert anchor.find(WP+"docPr").get("descr") == f"Badge{10*(j//len(group))+i}"
        assert anchor.find(WP+"positionH").get("relativeFrom") == "column"
        assert anchor.find(WP+"positionV").get("relativeFrom") == "paragraph"
        size = anchor.find(WP+"extent")
        assert (int(size.get("cx")), int(size.get("cy"))) == (48*12700, (190 if case in SIDE else 28)*12700)
        assert anchor.get("allowOverlap") == str(int(allow))
        assert anchor.get("behindDoc") == str(int(behind))
        assert anchor.findtext(WP+"positionH/"+WP+"posOffset") == str(x*12700)
        assert anchor.findtext(WP+"positionV/"+WP+"posOffset") == str((y-16*i)*12700)


def auto(case, pdf, native):
    assert len(pdf) == 2, "page count"
    words, boxes = [], []
    differences = []
    for n, page in enumerate(pdf, 1):
        text = page.get_text("words")
        labels = [w for w in text if w[4].startswith("X")]
        for j, w in enumerate(labels):
            assert abs(w[1]-labels[0][1]-22*(j//12)) < 1, "line height"
            words.append((n, w[4], w[0], w[1]))
        for img in page.get_image_info():
            box = images.cropped_box(img)
            assert abs(box.width-8) < 1 and abs(box.height-4) < 1, "extent"
            boxes.append([n, round(box.x0, 2), round(box.y0, 2)])
        if n == len(pdf) and case == "auto-notes":
            tail = "".join(w[4] for w in text if not w[4].startswith("X"))
            if tail != "Closing55Tail":
                assert native and tail == "Closing11Tail", tail
                differences.append("numbering")
        else:
            assert len(text) == len(labels), "unexpected text"
    assert sum(n == 1 for n, *_ in words) == 144, "page break"
    assert [w[1] for w in words] == [f"X{i:03}" for i in range(WORDS)], "body text"
    marks = () if case == "bare" else MARKS
    assert len(boxes) == len(marks), "picture count"
    for i, (page, x, y) in zip(marks, boxes, strict=True):
        n, _, left, _ = words[i]
        assert page == n, "picture page"
        assert abs(x-left) < 1, "word position"
        assert abs(y-(36+(i//12 % 12)*22+17)) < 1, "line position"
    return dict(anchors_pt=boxes, differences=differences)


# Expected upper edges in points, including clearance on displaced drawings.
TOPS = {"allowed": (66, 76), "stack": (66, 95, 124), "layers": (66, 95, 66),
        "mixed": (66, 95, 66), "sheets": (66, 95), "bottom": (316, 287),
        "identical": (66, 95), "right": (66, 76), "left": (66, 76)}


def measure(case, path, *, native=False):
    differences, pages = [], []
    with pymupdf.open(path) as pdf:
        if case in AUTO:
            return auto(case, pdf, native)
        assert len(pdf) == (2 if case == "sheets" else 1), "page count"
        group = GROUPS[case]
        for sheet, page in enumerate(pdf):
            assert [w[4] for w in page.get_text("words")] == [
                f"Label{sheet}{i}" for i in range(len(group))], "paragraphs"
            frames = [images.cropped_box(img) for img in page.get_image_info()]
            assert len(frames) == len(group), "picture count"
            # Artwork behind the text paints first. Identify drawings by
            # their unchanged axis to recover visual order in both readers.
            if case in SIDE:
                frames.sort(key=lambda b: b.y0)
            else:
                frames.sort(key=lambda b: (b.x0, b.y0))
            expected = sorted(zip(group, TOPS[case], strict=True), key=lambda pair: pair[0][0])
            for i, (box, ((x, y, _, _), top)) in enumerate(zip(frames, expected, strict=True)):
                height = 190 if case in SIDE else 28
                assert abs(box.width-48) < 1 and abs(box.height-height) < 1, "extent"
                left = SIDE[case] if i == 1 and case in SIDE else 36+x
                if abs(box.y0-top) > 1.5 or abs(box.x0-left) > 1.5:
                    assert native and abs(box.x0-(36+x)) < 1 and abs(box.y0-(36+y)) < 1, "displacement"
                    if "overlap" not in differences:
                        differences.append("overlap")
            if case != "allowed" and not differences:
                for i, box in enumerate(frames):
                    assert not any(box.intersects(other) for other in frames[:i]), "collision"
                    images.check_ink(page, box)
            pages.append([[round(v, 2) for v in b] for b in frames])
    return dict(anchors_pt=pages, differences=differences)


CONTROLS = {"missing": "auto", "moved-anchor": "auto-notes", "overlap": "stack",
            "separated": "allowed", "wrong-layer": "layers", "raised": "bottom", "sideways": "right"}


def damage(name, pdf):
    page = pdf[0]
    if name in ("missing", "moved-anchor", "separated"):
        transform = {"missing": None, "moved-anchor": b"1 0 0 1 .5 0",
                     "separated": b"1 0 0 1 0 1"}[name]
        images.change_drawing(page, transform)
        return
    # Edit the artwork's second bitmap, leaving the page, text, and other
    # layer intact. Positive Y in its unit box raises the image on the sheet.
    target = 1 if name == "wrong-layer" else 2
    for ref, _, _, _ in page.get_xobjects():
        data = pdf.xref_stream(ref)
        matches = list(re.finditer(rb"/\w+ Do\b", data))
        if len(matches) < target:
            continue
        match = matches[target-1]
        delta = b"-.25 0" if name == "sideways" else b"0 .25"
        pdf.update_stream(ref, data[:match.start()] + b"q 1 0 0 1 " + delta + b" cm " +
                          match.group() + b" Q" + data[match.end():])
        return
    raise AssertionError("Missing picture layer")


def check_failure(name, path, error):
    reason = {"missing": "picture count", "moved-anchor": "word position"}.get(name, "displacement")
    assert str(error) == reason, (path, error)


def word_positions(path):
    with pymupdf.open(path) as pdf:
        return [(page.number, word[:5]) for page in pdf for word in page.get_text("words")
                if word[4].startswith("X")]


def check_prints(folder):
    print_probes.check_pages(folder, CASES)
    for phase in ("original", "reopened"):
        baseline = word_positions(folder/f"bare-{phase}.pdf")
        assert len(baseline) == WORDS
        for case in ("auto", "auto-notes"):
            assert word_positions(folder/f"{case}-{phase}.pdf") == baseline, (case, phase, "text moved")


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS, damage, check_failure), check_prints=check_prints)
