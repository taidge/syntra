"""Verify logical flow in OOXML and physical text/float positions in PDF."""
from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf
from writer_pictures import W, WP, LINKS

SOURCE = Path(__file__).with_name("fixtures") / "writer-columns.docx"


def labels(edited):
    return (["West!" if edited else "West", "East"], ["Alpha", "Bravo", "Delta"], ["Narrow", "Wide"])


def check_docx(data, edited):
    with ZipFile(BytesIO(data)) as doc:
        root = ET.fromstring(doc.read("word/document.xml"))
    sections = root.findall(".//" + W + "sectPr")
    assert len(sections) == 3
    for section in sections:
        assert section.find(W + "type").get(W + "val") == "nextPage"
    a, b, c = [section.find(W + "cols") for section in sections]
    for cols, count, gap, sep in [(a, "2", "480", "1"), (b, "3", "240", "0")]:
        assert cols.get(W+"num") == count and cols.get(W+"space") == gap
        assert cols.get(W+"equalWidth", "1") == "1" and cols.get(W+"sep", "0") == sep
    assert c.get(W+"equalWidth") == "0" and c.get(W+"sep", "0") == "0"
    assert [(n.get(W+"w"), n.get(W+"space", "0")) for n in c] == [("3600", "360"), ("6600", "0")]
    # Match each break to the adjacent text and the correct section. A
    # separate empty break paragraph pushes the column down in Writer.
    west, triple, pair = labels(edited)
    expected = [[west[0]] + [f"LeftRow{i}" for i in range(9)],
                [west[1]] + [f"RightRow{i}" for i in range(9)],
                *[[word] for word in triple + pair]]
    flow, boundaries = [[]], []
    for p in root.iter(W + "p"):
        pending = False
        for n in p.iter():
            if n.tag == W+"t" and n.text:
                flow[-1].append(n.text)
                pending = False
            if n.tag == W+"br" and n.get(W+"type"):
                assert n.get(W+"type") == "column"
                flow.append([])
                pending = True
        assert not pending
        if p.find(".//" + W + "sectPr") is not None:
            boundaries.append(len(flow))
            flow.append([])
    assert boundaries == [2, 5] and flow == expected, (boundaries, flow)
    anchors = root.findall(".//" + WP + "anchor")
    assert len(anchors) == 2
    for anchor, side, text in zip(anchors, ("left", "right"), ("right", "left")):
        axis = anchor.find(WP+"positionH")
        assert axis.get("relativeFrom") == "column" and axis.findtext(WP+"align") == side
        assert anchor.find(WP+"wrapSquare").get("wrapText") == text


def check_pdf(data, edited=True):
    # 600 pt page, 36 pt margins, gutters of 24, 12 and 18 pt.
    starts = [[36, 312], [36, 216, 396], [36, 234]]
    observed = []
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == 3
        for page, names, lefts in zip(doc, labels(edited), starts):
            assert abs(page.rect.width-600) < 1 and abs(page.rect.height-480) < 1
            words = page.get_text("words")
            boxes = {w[4]: pymupdf.Rect(w[:4]) for w in words}
            assert len(boxes) == len(words) == len(names)+(18 if page.number == 0 else 0)
            xs = [round(boxes[n].x0, 2) for n in names]
            assert all(abs(x-left) < 1.5 for x, left in zip(xs, lefts)), xs
            assert all(abs(boxes[n].y0-boxes[names[0]].y0) < 1.5 for n in names), boxes
            observed.append(xs)
            rules = [d["rect"] for d in page.get_drawings() if abs(d["rect"].x0-300) < 1.5
                     and d["rect"].width < 2 and d["rect"].height > 90]
            assert bool(rules) == (page.number == 0), rules
            if page.number:
                continue
            links = sorted([l["from"] for l in page.get_links() if l.get("uri")==LINKS[1]], key=lambda r:r.x0)
            assert len(links) == 2
            for frame, x, prefix in zip(links, (36, 489), ("LeftRow", "RightRow")):
                assert abs(frame.x0-x) < 1.5 and abs(frame.width-75) < 1.5 and abs(frame.height-84) < 1.5
                rows = [boxes[prefix+str(i)] for i in range(9)]
                assert rows[0].y0 < frame.y1 < rows[-1].y0
                assert all(a.y0 < b.y0 for a,b in zip(rows, rows[1:]))
                assert not any(r.intersects(frame) for r in rows)
                if x == 36:
                    # distB extends the wrap area six points below the picture.
                    for row in rows:
                        edge = 117 if row.y0 < frame.y1 + 6 else 36
                        assert abs(row.x0-edge) < 1.5, (row, frame)
                else:
                    assert all(abs(r.x0-312) < 1.5 for r in rows)
                r,g,b = page.get_pixmap().pixel(round(frame.x0+15),round(frame.y0+18))
                assert g > 145 and r < 50 and b < 100
    return dict(pages=3, column_starts=observed)


def verify(files):
    assert files[SOURCE.name] == SOURCE.read_bytes()
    check_docx(files["columns-edited.docx"], True)
    return check_pdf(files["columns-reopened.pdf"])
