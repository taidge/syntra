"""D02. Paragraph indentation must not move a column-relative note picture."""
from io import BytesIO
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

import print_probes
from probe_body_pictures import badge, cropped_box, check_ink
from writer_pagination import W, WP, note_document, note_paragraph

# Left indent (points), index of the paragraph with the drawing, paragraph count.
CASES = {"flush": (0, 1, 4), "indent": (36, 1, 4), "double": (72, 1, 4),
         "fractional": (42.25, 1, 4), "negative": (-9.75, 1, 4),
         "overhang": (-9.75, 21, 28), "continued": (36, 21, 28), "edge": (72, 22, 28), "last": (72, 27, 28)}


def fixture(case):
    return note_fixture(*CASES[case])


def note_fixture(indent, at, count, *, table=False):
    raw = note_document(note_paragraph("Body", 9), [(9, "Placeholder")], pictures=True)
    out = BytesIO()
    with ZipFile(BytesIO(raw)) as src, ZipFile(out, "w") as dest:
        for part in src.infolist():
            data = src.read(part)
            if part.filename == "word/notes/footnote-entries.xml":
                paragraphs = []
                for i in range(count):
                    props = f'<w:pPr><w:ind w:left="{round(indent*20) if i == at else 0}"/></w:pPr>'
                    picture = badge(0,30,24,("column",144,"paragraph",6)) if i == at else ""
                    ref = '<w:r><w:footnoteRef/></w:r>' if not i else ""
                    paragraphs.append(f'<w:p>{props}{ref}<w:r><w:t>Line{i:02}</w:t></w:r>{picture}</w:p>')
                if table:
                    rows = "".join("<w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc>"+p+"</w:tc></w:tr>"
                                   for p in paragraphs[1:-1])
                    paragraphs[1:-1] = [
                        '<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
                        '<w:tblGrid><w:gridCol w:w="7200"/></w:tblGrid>'+rows+'</w:tbl>'
                    ]
                xml = data.decode()
                start = xml.index('<w:p>',xml.index('<w:footnote w:id="9">'))
                data = (xml[:start]+"".join(paragraphs)+xml[xml.index('</w:footnote>',start):]).encode()
            dest.writestr(part,data)
    return out.getvalue()


def check_package(path, *, edited=None):
    check_note(path, *CASES[edited or path.stem], edited=bool(edited))


def check_note(path, indent, at, count, *, edited=False, table=False):
    with ZipFile(path) as package:
        uri, = [p for p in package.namelist() if p.endswith(("footnote-entries.xml", "footnotes.xml"))]
        notes = ET.fromstring(package.read(uri))
    note, = [n for n in notes.findall(W+"footnote") if n.find(".//"+W+"footnoteRef") is not None]
    if table:
        assert [b.tag for b in note] == [W+"p", W+"tbl", W+"p"]
        assert note.find(W+"tbl/"+W+"tblPr") is not None, "missing table properties"
        for tag in ("tblBorders", "tcBorders"):
            assert note.find(".//"+W+tag) is None, "unexpected border"
        rows = note.find(W+"tbl").findall(W+"tr")
        assert len(rows) == count-2
        for row in rows:
            cell, = row.findall(W+"tc")
            assert len(cell.findall(W+"p")) == 1
            assert row.find(W+"trPr/"+W+"cantSplit") is not None
    paragraphs = list(note.iter(W+"p"))
    assert len(paragraphs) == count
    for i, p in enumerate(paragraphs):
        assert "".join(t.text or "" for t in p.iter(W+"t")) == f"Line{i:02}" + ("!" if edited and i == at else "")
        assert int(p.find(W+"pPr/"+W+"ind").get(W+"left")) == (indent*20 if i == at else 0)
        assert len(list(p.iter(WP+"anchor"))) == int(i == at)
    frame, = note.iter(WP+"anchor")
    assert frame.find(WP+"wrapNone") is not None
    for axis, origin, distance in (("H","column",144), ("V","paragraph",6)):
        pos = frame.find(WP+"position"+axis)
        assert pos.get("relativeFrom") == origin
        assert int(pos.findtext(WP+"posOffset")) == distance*12700
    assert [int(frame.find(WP+"extent").get(k)) for k in ("cx","cy")] == [30*12700,24*12700]


def measure(case, path, *, native=False):
    indent, at, count = CASES[case]
    differences = []
    with pymupdf.open(path) as doc:
        assert len(doc) == (1 if count == 4 else 2), "page count"
        words = [(page.number, *w[:2], w[4]) for page in doc for w in page.get_text("words", sort=True)]
        body = words.pop(0)[3]
        if body == "Body1" and native:
            differences.append("numbering starts at 1")
            assert words[0][3] == "1Line00"
            words[0] = (*words[0][:3], "Line00")
        else:
            assert body == "Body5" and words.pop(0)[3] == "5", "note reference"
        assert [w[3] for w in words] == [f"Line{i:02}" for i in range(count)], "paragraph order"
        first = sum(w[0] == 0 for w in words)
        # With no picture the first sheet holds 23 lines. At lines 22
        # and 23 fewer than 30 pt remain, so move the anchor with the frame.
        if first != (count if count == 4 else min(at, 23)):
            assert native and count == 28 and first == 18, "split"
            differences.append("continuation starts at Line18")
        sheet, x, y, _ = words[at]
        origin = words[-2 if at == count-1 else -1][1]
        assert abs(origin-36) < 1.5 and abs(x-origin-indent) < 1, "text indent"
        for a, b in zip(words, words[1:]):
            if a[0] == b[0]:
                assert 9 < b[2]-a[2] < 15, "paragraph spacing"
        images = [(p.number, cropped_box(im)) for p in doc for im in p.get_image_info()]
        assert len(images) == 1, "drawing count"
        page, box = images[0]
        assert sheet == page, "drawing page"
        assert abs(box.x0-origin-144) < 1, "column position"
        assert abs(box.width-30) < 1 and abs(box.height-24) < 1, "size"
        if abs(box.y0-y-7) >= 1:
            assert native and abs(box.y0-y-3.5) < 1, "paragraph position"
            differences.append("paragraph text baseline")
        if box.y1 > 320.5:
            assert native and case == "last", "bottom margin"
            differences.append("drawing in bottom margin")
        check_ink(doc[page], box)
        return dict(anchors_pt=[page+1, *box], first_page_lines=first, differences=differences)


CONTROLS = {"shift": "double", "clipped": "continued", "missing": "last", "orphan": "edge"}


def damage(name, pdf):
    page = pdf[0 if name == "shift" else 1]
    im, = page.get_image_info(xrefs=True)
    if name == "clipped":
        box = cropped_box(im)
        page.draw_rect((box.x0,box.y0,box.x1,box.y0+12), fill=(1,1,1), color=None)
        return
    rect = pymupdf.Rect(im["bbox"])
    if name == "orphan":
        pdf[0].insert_image(rect, xref=im["xref"])
    elif name == "shift":
        page.insert_image(rect+(72,0,72,0), xref=im["xref"])
    page.add_redact_annot(rect)
    page.apply_redactions(images=1, graphics=0)


def check_failure(name, path, error):
    cause = dict(shift="column position", clipped="image colors", missing="drawing count", orphan="drawing page")
    assert error.args == (cause[name],), (path, error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS, damage, check_failure),
                         check_prints=lambda folder: print_probes.check_pages(folder, CASES))
