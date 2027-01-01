"""D03. Physical picture exclusions across writing directions and column boundaries."""
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

import print_probes
import probe_wrap as wrap
from writer_pagination import W, WP, note_document, note_section

VERTICAL = {"right":"tbRl", "left":"tbLrV", "bottom":"btLr", "hole":"tbRl", "solid":"tbRl", "slant":"tbRl"}
BINDING = {"inside":"insideMargin", "outside":"outsideMargin", "natural":"insideMargin"}
CASES = (*VERTICAL, "span", "unequal", *BINDING)


def layout(case):
    if case in BINDING:
        return 342, 360, (-210,0,144,108), ""
    if case in VERTICAL:
        return 360, 346, (90,60,108,144), f'<w:textDirection w:val="{VERTICAL[case]}"/>'
    cols = ('<w:cols w:num="2" w:space="400"/>' if case == "span" else
            '<w:cols w:num="2" w:equalWidth="0"><w:col w:w="4800" w:space="400"/>'
            '<w:col w:w="6000"/></w:cols>')
    return 632, 220, (210,0,140,108), cols


def geometry(case):
    if case == "slant":
        return "Tight", wrap.SLOPE
    if case in ("hole","solid"):
        return ("Through" if case=="hole" else "Tight"), wrap.RING
    return "Square", ()


def fixture(case):
    w,h,(x,y,cx,cy),props = layout(case)
    kind,points = geometry(case)
    drawing = (wrap.badge(0,cx,cy,(BINDING.get(case,"column"), x, "paragraph", y),wrap.wrap_markup(kind,points))
               .replace('distL="0"', 'distL="76200"')
               .replace('l="20000" t="10000" r="30000" b="20000"', 'l="0" t="0" r="0" b="0"'))
    if case in VERTICAL:
        drawing = drawing.replace('distL="76200" distT="0" distR="76200" distB="0"',
                                  'distL="0" distT="76200" distR="0" distB="76200"')
    text = " ".join(labels(case))
    paragraph = ('<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                 '</w:pPr>')
    body = (f'{paragraph}{drawing}<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
            f'<w:sz w:val="20"/></w:rPr><w:t>{text}</w:t></w:r></w:p>')
    if case == "inside":
        body = '<w:p><w:r><w:t>First</w:t><w:br w:type="page"/></w:r></w:p>' + body
    if case == "natural":
        lead = "<w:br/>".join(f"<w:t>Lead{i}</w:t>" for i in range(15))
        body = f"{paragraph}<w:r>{lead}</w:r></w:p>" + body
    section = note_section(props).replace('w:w="8640" w:h="7200"', f'w:w="{w*20}" w:h="{h*20}"')
    return wrap.with_bitmap(note_document(body, [], section=section, body_badge=True),points)


def check_package(path):
    case = path.stem
    w,h,(x,y,cx,cy),_ = layout(case)
    kind,points = geometry(case)
    with ZipFile(path) as doc:
        root = ET.fromstring(doc.read("word/document.xml"))
        png, = [name for name in doc.namelist() if name.endswith(".png")]
        assert doc.read(png) == wrap.bitmap(points)
    section, = root.iter(W+"sectPr")
    size = section.find(W+"pgSz")
    assert [int(size.get(W+k)) for k in ("w","h")] == [w*20,h*20]
    margin = section.find(W+"pgMar")
    assert [margin.get(W+k) for k in ("top","right","bottom","left")] == ["720","720","800","720"]
    assert [n.get(W+"val") for n in section.iter(W+"textDirection")] == (
        [VERTICAL[case]] if case in VERTICAL else [])
    cols = section.find(W+"cols")
    if case == "span":
        assert cols.get(W+"num")=="2" and cols.get(W+"space")=="400" and not list(cols)
    elif case == "unequal":
        assert cols.get(W+"equalWidth") in ("0","false")
        assert [n.get(W+"w") for n in cols] == ["4800","6000"] and cols[0].get(W+"space")=="400"
    else:
        assert cols is None
    anchor, = root.iter(WP+"anchor")
    for axis, origin, offset in (("H", BINDING.get(case,"column"),x), ("V","paragraph",y)):
        pos = anchor.find(WP+"position"+axis)
        assert pos.get("relativeFrom")==origin and int(pos.findtext(WP+"posOffset"))==offset*12700
    assert [int(anchor.find(WP+"extent").get(k)) for k in ("cx","cy")] == [cx*12700,cy*12700]
    assert [int(anchor.get("dist"+k)) for k in "LTRB"] == (
        [0,76200,0,76200] if case in VERTICAL else [76200,0,76200,0])
    contour = anchor.find(WP+"wrap"+kind)
    assert contour is not None and contour.get("wrapText")=="bothSides"
    if points:
        poly = contour.find(WP+"wrapPolygon")
        assert poly is not None and poly.get("edited") in ("1","true")
        assert tuple((int(n.get("x")),int(n.get("y"))) for n in poly) == points
    assert [b.get(W+"type") for b in root.iter(W+"br")] == (
        ["page"] if case=="inside" else [None]*14 if case=="natural" else [])
    words = " ".join(t.text or "" for t in root.iter(W+"t")).split()
    assert words == lead_words(case) + labels(case)


def lead_words(case):
    return [f"Lead{i}" for i in range(15)] if case=="natural" else ["First"] if case=="inside" else []


def labels(case):
    return [f"X{i:03}" for i in range(96 if case in ("span","unequal") else 72)]


def positions(case, native=False):
    # Each label is 24 pt wide with a 6 pt separator. Model the free
    # intervals manually, independently of browser layout and splitting.
    full = list(range(36,281,30))
    if case in VERTICAL:
        forward = case=="left" or (not native and case=="bottom")
        for i in range(16):
            starts = full
            if native and 3 <= i <= 9:
                starts = [36,66] if i==9 else [36,66,276]
                if case=="hole" and 5 <= i <= 7:
                    starts = [36,66,156,186,276]
                if case=="slant" and i<=5:
                    starts = [36,66,*range(164+48*(i-3),283,30)]
            elif not native and 5 <= i <= 10:
                starts = [36,66,246,276]
                if case=="hole" and 6 <= i <= 9:
                    starts = [36,66,126,156,186,246,276]
                if case=="slant" and i<=6:
                    starts = [36,66,*range(150+48*(i-5),283,30)]
            if case=="bottom" and not native:
                starts = [282,252,66,36] if 5 <= i <= 10 else range(282,41,-30)
            for y in starts:
                yield (39+i*18 if forward else 310-i*18), y
        return
    top = 42 if native else 39
    if case in BINDING:
        edge = [36,66,246,276]
        if native:
            edge = range(150,271,30) if case=="outside" else full[:5]
        for i in range(15):
            for x in (full if i>=6 else edge):
                yield x,top+18*i
        return
    # The first track ends with one full-width line. LibreOffice breaks
    # before the exact-fit word, so it needs two full lines instead.
    wide = case=="span"
    for col in (0,1):
        for i in range(8 if native else 7):
            if i < 6:
                starts = range(392,572 if native else 602,30) if col else full[:6 if native else 7]
            elif col:
                starts = range(326 if wide else 296,580,30)
            else:
                starts = full if wide else full[:-1]
            for x in starts:
                yield x,top+18*i


def measure(case, path, *, native=False):
    w,h,(_,_,cx,cy),_ = layout(case)
    lead = lead_words(case)
    with pymupdf.open(path) as doc:
        assert len(doc)==1+bool(lead), "page count"
        if lead:
            assert [w[4] for w in doc[0].get_text("words")]==lead and not doc[0].get_image_info(), "first page"
        page = doc[-1]
        assert abs(page.rect.width-w)<1 and abs(page.rect.height-h)<1, "sheet bounds"
        images = page.get_image_info()
        assert len(images)==1, "drawing count"
        box = images[0]["bbox"]
        words = page.get_text("words")
        pix = page.get_pixmap()
    assert [word[4] for word in words]==labels(case), "label order"
    differences = []
    if case in VERTICAL:
        x,y = (96 if case=="left" else 156,126) if native else (126,96)
        if native:
            differences.append("vertical anchor and line breaks")
    elif case in BINDING:
        x,y = ((0 if case=="outside" else 198) if native else 96),36
        if native:
            differences.append("binding offset")
    else:
        x,y = 246,36
        if native:
            differences.append("exact fit and track balance")
    assert all(abs(a-b)<1 for a,b in zip(box,(x,y,x+cx,y+cy))), "frame bounds"
    for u,v in [(x+5,y+5),(x+cx-5,y+5),(x+5,y+cy-5)]:
        red,green,blue = pix.pixel(u,v)
        assert red>180 and green<90 and blue<90, "frame ink"
    expected = list(positions(case,native))[:len(words)]
    for i,(word,(a,b)) in enumerate(zip(words,expected,strict=True)):
        # LibreOffice moves the last vertical line by up to 3 pt.
        tolerance = 4 if native and case in VERTICAL else 1.2
        assert abs(word[0]-a)<tolerance and abs(word[1]-b)<1.2, ("word position",i)
        rect = pymupdf.Rect(word[:4])
        assert any(max(pix.pixel(u,v))<170 for u in range(int(rect.x0)+1,int(rect.x1))
                   for v in range(int(rect.y0)+1,int(rect.y1))), ("hidden label",i)
    return dict(anchors_pt=dict(box=box, page=1+bool(lead), words=[w[:2] for w in words]),
                differences=differences)


CONTROLS = {"closed":"hole", "reverse":"bottom", "gutter":"span", "covered":"unequal",
            "missing":"natural", "shifted":"outside"}


def damage(name, pdf):
    page = pdf[-1]
    if name in ("closed","reverse"):
        other = "solid" if name=="closed" else "left"
        with pymupdf.open(Path(pdf.name).with_name(other+"-original.pdf")) as replacement:
            pdf.insert_pdf(replacement)
        pdf.delete_page(0)
    elif name=="gutter":
        page.draw_rect((306,36,388,144),color=None,fill=(1,1,1))
    elif name=="covered":
        page.draw_rect((391,37,418,52),color=None,fill=(1,0,0))
    elif name=="missing":
        pdf.delete_page(0)
    else:
        wrap.damage(name,pdf)


def check_failure(name, path, error):
    expected = {"closed":("word position",51), "reverse":("word position",0), "gutter":"frame ink",
                "covered":("hidden label",50), "missing":"page count", "shifted":"frame bounds"}
    assert error.args == (expected[name],), (path,error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS,damage,check_failure),
                         max_passes={case:3 if case in BINDING else 1 for case in CASES},
                         check_prints=lambda folder: print_probes.check_pages(folder,CASES))
