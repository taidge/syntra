"""D03. Check text on both sides of pictures and inside a transparent opening."""
from io import BytesIO
from pathlib import Path
from struct import pack
from xml.etree import ElementTree as ET
from zipfile import ZipFile
from zlib import adler32, crc32

import pymupdf

import print_probes
from probe_body_pictures import badge
from writer_pagination import W, WP, note_document, note_section

# All dimensions in points. The repeated diagonal joins the inner ring to
# the outer boundary without enclosing any ink of its own.
RING = ((0,0), (21600,0), (21600,21600), (0,21600), (0,0), (3600,3600),
        (3600,18000), (18000,18000), (18000,3600), (3600,3600), (0,0))
SLOPE = ((0,0), (21600,0), (10800,21600), (0,21600), (0,0))
LEADS = {f"turn-{n}": n for n in range(8,16)}
CASES = {
    **dict.fromkeys(LEADS, ("Square", (), 0)),
    "square": ("Square", (), 0),
    "lower": ("Square", (), 36),
    "slope": ("Tight", SLOPE, 0),
    "tight": ("Tight", RING, 0),
    "through": ("Through", RING, 0),
    "pair": ("Square", (), 0),
    "carry": ("Square", (), 0),
}


def frames(case):
    return [(60,48), (180,48)] if case == "pair" else [(60,144)]


def bitmap(points):
    # 96 x 72 RGBA, exactly 16 and 12 pixels of border around the opening.
    def pixel(x, y):
        clear = ((points == RING and 16 <= x < 80 and 12 <= y < 60) or
                 (points == SLOPE and 3*x+2*y >= 288))
        return bytes(4) if clear else bytes((240, 40, 40, 255))

    def chunk(tag, data):
        return pack(">I", len(data))+tag+data+pack(">I", crc32(tag+data))

    raw = b"".join(b"\0"+b"".join(pixel(x,y) for x in range(96)) for y in range(72))
    block = pack("<HH",len(raw),65535-len(raw))+raw+pack(">I",adler32(raw))
    return (b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",pack(">IIBBBBB",96,72,8,6,0,0,0))
            +chunk(b"IDAT",b"\x78\x01\x01"+block)+chunk(b"IEND",b""))


def wrap_markup(kind, points):
    if kind in ("None", "TopAndBottom"):
        return f"<wp:wrap{kind}/>"
    polygon = ""
    if points:
        coords = "".join(f'<wp:{"lineTo" if i else "start"} x="{x}" y="{y}"/>'
                         for i,(x,y) in enumerate(points))
        polygon = f'<wp:wrapPolygon edited="1">{coords}</wp:wrapPolygon>'
    return f'<wp:wrap{kind} wrapText="bothSides">{polygon}</wp:wrap{kind}>'


def fixture(case):
    kind, points, top = CASES[case]
    wrap = wrap_markup(kind, points)
    drawings = "".join(badge(i, width, 108, ("column", x, "paragraph", top), wrap)
                       .replace('distL="0"', 'distL="76200"')
                       .replace('l="20000" t="10000" r="30000" b="20000"', 'l="0" t="0" r="0" b="0"')
                       for i,(x,width) in enumerate(frames(case)))
    props = '<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
    chunks = ((0, 3), (3,72)) if case == "carry" else ((0,72),)
    body = ""
    if case in LEADS:
        lead = "<w:br/>".join(f"<w:t>Lead{i}</w:t>" for i in range(LEADS[case]))
        body = f"<w:p><w:pPr>{props}</w:pPr><w:r>{lead}</w:r></w:p>"
    for start, end in chunks:
        text = " ".join(f"X{i:03}" for i in range(start, end))
        body += (f'<w:p><w:pPr>{props}</w:pPr>{drawings if not start else ""}'
                 '<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
                 f'<w:sz w:val="20"/></w:rPr><w:t>{text}</w:t></w:r></w:p>')
    section = note_section().replace("8640", "6840")
    data = note_document(body, [], section=section, body_badge=True)
    return with_bitmap(data, points)


def with_bitmap(data, points):
    out = BytesIO()
    with ZipFile(BytesIO(data)) as src, ZipFile(out,"w") as dest:
        for part in src.infolist():
            dest.writestr(part, bitmap(points) if part.filename == "word/media/badge.png" else src.read(part))
    return out.getvalue()


def check_package(path, *, edited=False):
    case = "through" if edited else path.stem
    kind, points, top = CASES[case]
    with ZipFile(path) as package:
        doc = ET.fromstring(package.read("word/document.xml"))
        png, = [p for p in package.namelist() if p.endswith(".png")]
        assert package.read(png) == bitmap(points)
    paragraphs = doc.findall(W+"body/"+W+"p")
    if case in LEADS:
        lead = paragraphs.pop(0)
        assert [n.text for n in lead.iter(W+"t")] == [f"Lead{i}" for i in range(LEADS[case])]
        assert len(list(lead.iter(W+"br"))) == LEADS[case]-1
        assert not any(b.get(W+"type") == "page" for b in lead.iter(W+"br"))
    assert len(paragraphs) == (2 if case == "carry" else 1)
    assert not any(b.tag == W+"br" for p in paragraphs for b in p.iter())
    for p in paragraphs:
        spacing = p.find(W+"pPr/"+W+"spacing")
        assert spacing.get(W+"line") == "360" and spacing.get(W+"lineRule") == "exact"
    text = " ".join("".join(s.text or "" for s in p.iter(W+"t")) for p in paragraphs)
    assert text == ("X999 " if edited else "") + " ".join(f"X{i:03}" for i in range(72))
    for frame, (x, width) in zip(paragraphs[0].iter(WP+"anchor"), frames(case), strict=True):
        extent = frame.find(WP+"extent")
        assert [int(extent.get(k)) for k in ("cx","cy")] == [width*12700,108*12700]
        assert [int(frame.get("dist"+k)) for k in "LTRB"] == [76200,0,76200,0]
        for axis, origin, offset in (("H","column",x), ("V","paragraph",top)):
            pos = frame.find(WP+"position"+axis)
            assert pos.get("relativeFrom") == origin and int(pos.findtext(WP+"posOffset")) == 12700*offset
        wrap = frame.find(WP+"wrap"+kind)
        assert wrap is not None and wrap.get("wrapText") == "bothSides", (case, kind)
        if points:
            polygon = wrap.find(WP+"wrapPolygon")
            assert polygon is not None and polygon.get("edited") in ("1", "true")
            assert tuple((int(p.get("x")),int(p.get("y"))) for p in polygon) == points


def plan(case, early, occupied):
    # Independent geometry in points. Each word is 24 pt with a 6 pt
    # space. LibreOffice breaks early if a word ends exactly at an edge.
    remaining, rows = 72, []
    while remaining:
        line = len(rows) - CASES[case][2]//18
        if line < 0 or line >= occupied:
            row = list(range(0, 270, 30))
        else:
            row = [0] if early else [0,30]
            if case == "pair":
                row += [114,144,234]
            else:
                if case == "through" and 1 <= line < 5:
                    row += [90,120] if early else [90,120,150]
                start = 210 - (12*line if case == "slope" else 0)
                row += list(range(start,246 if early else 247,30))
            if case == "carry" and not line:
                row = row[:3]
        rows.append(row[:remaining])
        remaining -= len(rows[-1])
    return rows


def measure(case, path, *, native=False):
    lead = LEADS.get(case, 0)
    differences = []
    with pymupdf.open(path) as pdf:
        assert len(pdf) == (2 if lead else 1), "page count"
        pages = [(p.get_text("words", sort=True), p.get_image_info(), p.get_pixmap()) for p in pdf]
    first = pages[0][0]
    assert [w[4] for w in first[:lead]] == [f"Lead{i}" for i in range(lead)], "lead text"
    del first[:lead]
    words = [w for page,_,_ in pages for w in page]
    assert [w[4] for w in words] == [f"X{i:03}" for i in range(72)], "label order"

    # 15 full lines fit above the footer. The drawing needs six of them.
    sheet = int(lead > 9)
    if native and 9 < lead < 15 and pages[0][1]:
        differences.append("picture in footer")
        sheet = 0
    frame_top = min(lead*18,216) if not sheet else 0
    top = 36 + frame_top + CASES[case][2]
    boxes = [im["bbox"] for _,images,_ in pages for im in images]
    assert len(boxes) == len(frames(case)), "drawing count"
    assert len(pages[sheet][1]) == len(boxes), "drawing page"
    for box, (x,width) in zip(boxes, frames(case), strict=True):
        expected = (36+x,top,36+x+width,top+108)
        assert all(abs(a-b)<1 for a,b in zip(box,expected)), "frame bounds"
        red, green, blue = pages[sheet][2].pixel(36+x+6,top+6)
        assert red>200 and green<90 and blue<90, "frame ink"

    y = words[0][1] - (0 if sheet else lead*18)
    if abs(y-39) >= 1:
        assert native and abs(y-42)<1, ("label origin", y)
        differences.append("label origin")
    early = abs(words[1 + CASES[case][2]//18*9][0]-66) > 1
    if early:
        assert native, "early break"
        differences.append("exact fit")
    cut = 0 if sheet else 15-lead
    rows = plan(case, early, min(cut,6) if not sheet else 6)
    index = 0
    for n,(tokens,_,pix) in enumerate(pages):
        lines = rows[:cut] if n == 0 else rows[cut:]
        assert len(tokens) == sum(map(len,lines)), ("page content", n+1)
        for line, expected in enumerate(lines):
            baseline = (line + (lead if n == 0 else 0))*18
            for x in expected:
                word = words[index]
                assert abs(word[0]-36-x)<1 and abs(word[1]-y-baseline)<1, ("word position", index)
                pixels = [pix.pixel(a,b) for a in range(37+x,59+x) for b in range(39+baseline,52+baseline)]
                assert any(max(rgb)<170 for rgb in pixels), ("hidden label", index)
                index += 1
    return dict(anchors_pt=dict(rows=rows, top=round(y,2), boxes=boxes, page=sheet+1,
                                counts=[len(p[0]) for p in pages]), differences=differences)


CONTROLS = {"overhang":"turn-10", "premature":"turn-9", "closed":"through", "punctured":"tight", "scrubbed":"through", "filled":"through", "shifted":"slope", "lost":"pair"}


def damage(name, pdf):
    page = pdf[0]
    if name in ("overhang","premature"):
        # Move just the drawing across the exact-fit boundary, preserving
        # the lead, the label sequence and the total number of pictures.
        page = pdf[1 if name == "overhang" else 0]
        image, = page.get_image_info(xrefs=True)
        dest = pdf[0 if name == "overhang" else 1]
        dest.insert_image((96,36,240,144),xref=image["xref"])
        page.add_redact_annot(image["bbox"])
        page.apply_redactions(images=1, graphics=0)
    elif name in ("closed","punctured"):
        # Identical bitmap, words and page dimensions. Exchange only the
        # layout policy to detect an ignored or incorrectly entered opening.
        other = "tight" if name == "closed" else "through"
        with pymupdf.open(Path(pdf.name).with_name(other+"-original.pdf")) as source:
            pdf.insert_pdf(source)
        pdf.delete_page(0)
    elif name == "filled":
        page.draw_rect((125,54,210,126),color=None, fill=(1,0,0))
    elif name == "scrubbed":
        page.draw_rect((96,36,108,144),color=None, fill=(1,1,1))
    elif name == "lost":
        page.add_redact_annot((227,50,246,110))
        page.apply_redactions(images=1, graphics=0)
    else:
        page.wrap_contents()
        ref = page.get_contents()[0]
        pdf.update_stream(ref, b"1 0 0 1 4 0 cm\n"+pdf.xref_stream(ref))


def check_failure(name, path, error):
    expected = {"overhang":"drawing page", "premature":"drawing page",
                "closed": ("word position",6), "punctured": ("word position",6),
                "filled": ("hidden label",6), "lost":"drawing count",
                "shifted":"frame bounds", "scrubbed":"frame ink"}
    assert error.args == (expected[name],), (path,error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS, damage, check_failure),
                         check_prints=lambda folder: print_probes.check_pages(folder, CASES))
