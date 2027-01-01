"""D02. Physical drawing displacement and the text that must move with it."""
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

import print_probes
import probe_wrap as wrap
from probe_body_pictures import check_ink, cropped_box
from writer_pagination import A, W, WP, citations, note_document, note_section

# Source offsets are relative to each owning paragraph. Each item specifies
# the wrapping mode, horizontal and vertical offsets and permission to overlap.
FIRST = ("Square",60,5,False)
SECOND = ("Square",90,21,False)
CASES = {
    "double": (FIRST, SECOND),
    "permitted": (("Square",60,5,True), ("Square",90,21,True)),
    "triple": (FIRST, SECOND, ("Square",75,32,True)),
    "background": (("None",60,5,False), ("Square",90,21,True)),
    "foreground": (("Square",60,5,True), ("None",90,21,False)),
    "band": (FIRST, ("TopAndBottom",90,21,False)),
    "carry": (FIRST, ("Square",90,3,False)),
    "sheets": (FIRST, SECOND),
    "through": (("Through",60,5,False), ("Through",90,21,True)),
    "tight": (("Tight",60,5,True), ("Tight",90,21,False)),
}


def size(case):
    return (144,104) if case in ("through", "tight") else (48,49)


def fixture(case):
    points = wrap.RING if case in ("through", "tight") else ()
    width, height = size(case)
    body = ""
    for sheet in range(2 if case == "sheets" else 1):
        drawings = []
        for i, (kind,x,y,allow) in enumerate(CASES[case]):
            rule = wrap.wrap_markup(kind, points)
            drawing = wrap.badge(sheet*2+i, width, height, ("column", x, "paragraph", y), rule)
            drawing = drawing.replace('distL="0"', 'distL="76200"')
            drawing = drawing.replace('allowOverlap="1"', f'allowOverlap="{int(allow)}"')
            drawing = drawing.replace('behindDoc="0"', f'behindDoc="{int(case=="background" and i==0)}"')
            if points:
                drawing = drawing.replace('l="20000" t="10000" r="30000" b="20000"', 'l="0" t="0" r="0" b="0"')
            drawings.append(drawing)
        chunks = [(0,3,drawings[0]),(3,72,drawings[1])] if case == "carry" else [(0,72,"".join(drawings))]
        for start,end,frames in chunks:
            text = " ".join(f"X{sheet*72+i:03}" for i in range(start,end))
            br = "<w:pageBreakBefore/>" if sheet else ""
            body += (f'<w:p><w:pPr>{br}<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>'
                     f'{frames}<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
                     f'<w:sz w:val="20"/></w:rPr><w:t>{text}</w:t></w:r></w:p>')
    data = note_document(body, [], section=note_section().replace("8640", "6840"), body_badge=True)
    return wrap.with_bitmap(data, points) if points else data


def check_package(path):
    case = path.stem
    width, height = size(case)
    with ZipFile(path) as archive:
        doc = ET.fromstring(archive.read("word/document.xml"))
        png, = (p for p in archive.namelist() if p.endswith(".png"))
        ring = case in ("tight", "through")
        assert archive.read(png) == (wrap.bitmap(wrap.RING) if ring else citations.bitmap(False))
    paragraphs = doc.findall(W+"body/"+W+"p")
    assert len(paragraphs) == (2 if case in ("sheets", "carry") else 1)
    for n, p in enumerate(paragraphs):
        breaks = len(p.findall(W+"pPr/"+W+"pageBreakBefore"))
        breaks += sum(br.get(W+"type")=="page" for br in p.iter(W+"br"))
        assert breaks == int(case=="sheets" and n==1)
        spacing = p.find(W+"pPr/"+W+"spacing")
        assert spacing.get(W+"line") == "360" and spacing.get(W+"lineRule") == "exact"
        start = 72*n if case == "sheets" else 3*n
        end = 3 if case == "carry" and not n else 72*(1 + (n if case=="sheets" else 0))
        assert "".join(t.text or "" for t in p.iter(W+"t")) == " ".join(f"X{i:03}" for i in range(start,end))
        group = CASES[case][n:n+1] if case == "carry" else CASES[case]
        for index, (frame, (kind,x,y,allow)) in enumerate(zip(p.iter(WP+"anchor"),group,strict=True)):
            assert frame.find(WP+"docPr").get("descr") == f"Badge{index + (n if case=='carry' else n*2)}"
            assert frame.get("allowOverlap") == str(int(allow))
            assert frame.get("behindDoc") == str(int(case=="background" and index==0))
            assert [int(frame.get("dist"+k)) for k in "LTRB"] == [76200,0,76200,0]
            crop = frame.find(".//"+A+"srcRect")
            values = [int(crop.get(k, "0")) for k in "ltrb"] if crop is not None else [0]*4
            assert values == ([0]*4 if ring else [20000,10000,30000,20000])
            extent = frame.find(WP+"extent")
            assert [int(extent.get(k)) for k in ("cx","cy")] == [width*12700,height*12700]
            for axis, origin, offset in (("H","column",x), ("V","paragraph",y)):
                pos = frame.find(WP+"position"+axis)
                assert pos.get("relativeFrom")==origin and int(pos.findtext(WP+"posOffset"))==12700*offset, "anchor offset"
            rule = frame.find(WP+"wrap"+kind)
            assert rule is not None and (kind in ("None","TopAndBottom") or rule.get("wrapText")=="bothSides")
            if kind in ("Tight","Through"):
                polygon = rule.find(WP+"wrapPolygon")
                assert tuple((int(t.get("x")),int(t.get("y"))) for t in polygon) == wrap.RING

# Nominal boxes in body coordinates. The first pair occupies [5,54] and
# [55,104]. On the three-picture sheet the last drawing starts at 105.
def frames(case):
    width, height = size(case)
    for i, (kind,x,y,_) in enumerate(CASES[case]):
        if case != "permitted":
            y = 5 + i*(height+1)
        yield kind, pymupdf.Rect(x,y,x+width,y+height)


def rows(case):
    # Independent line plan for 18 pt rows and 24 pt tokens with 6 pt
    # spaces. A word may end at the exact edge of the exclusion.
    remaining = 72
    result = []
    for row in range(24):
        top = row*18
        spans = []
        for kind, box in frames(case):
            if kind == "None" or box.y1 <= top or top+18 <= box.y0:
                continue
            if kind == "TopAndBottom":
                spans.append((0,270))
            elif kind == "Through" and top >= box.y0+box.height/6 and top+18 <= box.y1-box.height/6:
                spans.extend([(box.x0-6,box.x0+30), (box.x1-30,box.x1+6)])
            else:
                spans.append((box.x0-6,box.x1+6))
        line = []
        start = 0
        for left,right in sorted(spans)+[(270,270)]:
            while start+24 <= left and remaining:
                line.append(start)
                remaining -= 1
                start += 30
                if case == "carry" and not row and len(line)==3:
                    start = 270
            start = max(right,start)
        result.append(line)
        if not remaining:
            return result
    raise AssertionError("overflow in line plan")


def measure(case, path, *, native=False):
    expected = list(frames(case))
    plan = rows(case)
    differences = set()
    drawings, positions = [], []
    with pymupdf.open(path) as pdf:
        words = [w[4] for page in pdf for w in page.get_text("words",sort=True)]
        assert words == [f"X{i:03}" for i in range(144 if case=="sheets" else 72)], "word order"
        for page in pdf:
            number = page.number
            anchored = number == 0 or case=="sheets"
            boxes = [pymupdf.Rect(im["bbox"]) if case in ("tight","through") else cropped_box(im)
                     for im in page.get_image_info()]
            assert len(boxes)==len(expected)*int(anchored), "drawing count"
            # Recover source order even if the PDF paints layers separately.
            boxes.sort(key=lambda b: min(range(len(expected)), key=lambda i: abs(b.x0-36-expected[i][1].x0)))
            drawings.append([[round(v,2) for v in box] for box in boxes])
            for i, box in enumerate(boxes):
                kind, target = expected[i]
                assert abs(box.width-target.width)<1 and abs(box.height-target.height)<1, "extent"
                assert abs(box.x0-target.x0-36)<1, "horizontal origin"
                if abs(box.y0-target.y0-36)>1.5:
                    assert native and abs(box.y0-36-CASES[case][i][2]-(18 if case=="carry" and i else 0))<1, "displacement"
                    differences.add("displacement")
                # Ignore subpixel intersections on flush edges in reader output.
                if case!="permitted" and any(min((box & prev).width,(box & prev).height) > .5 for prev in boxes[:i]):
                    assert native, "collision"
                    differences.add("collision")
            if not native and case not in ("tight","through","permitted","background"):
                for box in boxes:
                    check_ink(page, box)
            text = page.get_text("words",sort=True)
            assert text, "empty page"
            positions.append([[round(w[0],2),round(w[1],2)] for w in text])
            # Each 72-word sample fits on one sheet in at most 15 lines.
            wanted = [(36+x,39+18*y) for y,line in enumerate(plan) for x in line] if anchored else []
            if len(text)!=len(wanted):
                assert native, "page break"
                differences.add("page break")
            pixels = page.get_pixmap() if not native else None
            for w, (x,y) in zip(text,wanted):
                if abs(w[0]-x)>1 or abs(w[1]-y)>1:
                    if not native:
                        raise AssertionError("word position",w[4],w[:2],x,y)
                    differences.add("word position")
                # An unwrapped foreground is explicitly allowed to cover ink.
                if pixels:
                    ink = pymupdf.Rect(x, y, x+24, y+13)
                    if case == "foreground" and ink.intersects(boxes[1]):
                        continue
                    assert any(max(pixels.pixel(a,b)) < 170 for a in range(round(x)+1,round(x)+23)
                               for b in range(y,y+13)), "hidden word"
    return dict(anchors_pt=dict(drawings=drawings, words=positions), differences=sorted(differences))

CONTROLS = {"rejoined":"double", "split":"permitted", "closed":"through", "opened":"tight",
            "lost-band":"band", "covered":"through", "scrubbed":"triple", "swapped":"sheets"}


def damage(name, pdf):
    replacements = {"rejoined":"permitted", "split":"double", "closed":"tight",
                    "opened":"through", "lost-band":"double"}
    if name in replacements:
        # Same text, same original coordinates and images, different layout policy.
        with pymupdf.open(Path(pdf.name).with_name(replacements[name]+"-original.pdf")) as other:
            pdf.insert_pdf(other)
        pdf.delete_page(0)
    elif name == "swapped":
        pdf.move_page(1,0)
    elif name == "covered":
        pdf[0].draw_rect((154,164,241,231), color=None, fill=(1,0,0))
    else:
        pdf[0].draw_rect((114,143,130,159), color=None, fill=(1,1,1))


def check_failure(name, path, error):
    reason = {"swapped":"word order", "covered":"hidden word", "scrubbed":"image colors",
              "rejoined":"displacement", "split":"displacement"}.get(name,"word position")
    assert error.args and error.args[0] == reason, (path,error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS, damage, check_failure),
                         max_passes={**dict.fromkeys(CASES, 6), "permitted": 1},
                         check_prints=lambda folder: print_probes.check_pages(folder, CASES))
