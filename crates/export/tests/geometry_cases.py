"""Independent DrawingML coordinates and painted regions for nested-geometry.pptx."""
import cmath
import hashlib
import json
import math
from pathlib import Path
import sys

from pptx import Presentation


def corners(dx):
    # In slide pixels. The first two groups simplify to (610-6*x,460-4*y).
    # The tilted rectangle has its own 15-degree turn before a reflection
    # and a 30-degree turn about a different center.
    return [
        [(550+dx,400), (430+dx,400), (430+dx,320), (550+dx,320)],
        [(250+dx,380), (400+dx,380), (400+dx,300), (250+dx,300)],
        [(475+dx,90), (355+dx,90), (355+dx,150), (475+dx,150)],
        [(500,360), (620,360), (620,440), (500,440)],
        [(681.70682,221.68845), (778.29940,247.57036), (788.65216,208.93332), (692.05958,183.05142)],
    ]


def project(shape, child, point):
    xfrm = shape._element.xfrm
    dst = complex(shape.left, shape.top) / 9525
    size = complex(shape.width, shape.height) / 9525
    if child:
        origin = complex(xfrm.chOff.x, xfrm.chOff.y) / 9525
        span = complex(xfrm.chExt.cx, xfrm.chExt.cy) / 9525
        assert min(span.real, span.imag) > 0
        point = complex((point-origin).real/span.real, (point-origin).imag/span.imag)
    if xfrm.flipH:
        point = 1-point.real + point.imag*1j
    if xfrm.flipV:
        point = point.real + (1-point.imag)*1j
    vector = complex((point.real-.5)*size.real, (point.imag-.5)*size.imag)
    return dst + size/2 + vector*cmath.exp(1j*math.radians(shape.rotation))


def check_package(package, edited, bands=False):
    deck = Presentation(package)
    assert (deck.slide_width, deck.slide_height) == (9144000,6858000)
    assert len(deck.slides) == 1
    outer, cover, tilted, frame = deck.slides[0].shapes
    widths = [160,260,180] if bands else [160,260,180,100]
    heights = [50,70,60] if bands else [50,70,60,40]
    if bands and edited:
        widths, heights = [160,200,240], [50,40,90]
    assert [n/9525 for n in (frame.left,frame.top,frame.width,frame.height)] == [120,480,sum(widths),sum(heights)]
    table = frame.table
    assert [c.width/9525 for c in table.columns] == widths
    assert [r.height/9525 for r in table.rows] == heights
    expected = [
        (2,2,False,False,"Merged"),(2,1,True,False,""),(2,1,False,False,"Tall"),
        (1,2,False,True,""),(1,1,True,True,""),(1,1,False,True,""),
        (1,2,False,False,"Wide"),(1,1,True,False,""),(1,1,False,False,"End"),
    ]
    if not bands:
        for i in range(3):
            expected.insert(4*i+3,(1,1,False,False,f"R{i+1}"))
        expected.extend((1,1,False,False,label) for label in ("C1","C2","C3","Key"))
    actual = [(c.span_height,c.span_width,c._tc.hMerge,c._tc.vMerge,c.text) for c in table.iter_cells()]
    assert actual == expected, actual
    assert all(s.shape_type.name == "GROUP" for s in (outer, tilted))
    inner, green = outer.shapes
    assert inner.shape_type.name == "GROUP"
    red, picture = inner.shapes
    orange, = tilted.shapes
    assert picture.shape_type.name == "PICTURE" and picture.image.size == (96,48)
    assert [picture.crop_left,picture.crop_top,picture.crop_right,picture.crop_bottom] == [.25,0,.25,0]
    assert [str(s.fill.fore_color.rgb) for s in [red, green, cover, orange]] == [
        "E03245", "009688", "7030A0", "E68522"]
    paint = cover._element.find("{*}spPr/{*}solidFill/{*}srgbClr")
    assert len(paint) == 1 and paint[0].tag.endswith("}alpha") and paint[0].get("val") == "50000"
    chains = [(red,inner,outer), (picture,inner,outer), (green,outer), (cover,), (orange,tilted)]
    for chain, expected in zip(chains, corners(60 if edited and not bands else 0), strict=True):
        for point, (x,y) in zip([0,1,1+1j,1j],expected,strict=True):
            for depth, shape in enumerate(chain):
                point = project(shape, depth > 0, point)
            assert abs(point-complex(x,y)) < .01, (chain[0].name, point, x, y)


def raster(pm, edited, bands=False):
    dx = 60 if edited and not bands else 0
    right, bottom = (480, 570) if bands and edited else (540, 600)
    assert abs(pm.width / pm.height - 4/3) < .01 and pm.width >= 320
    # Require both colored regions and nearby white space. This catches
    # missing clipping, the wrong flip, and objects left at their old location.
    regions = {
        "ffffff": [(30,30),(205+dx,340),(415+dx,340),(570+dx,330),(760,160),(710,250)],
        "00ff00": [(260+dx,310),(313+dx,370)],
        "0000ff": [(337+dx,310),(388+dx,370)],
        "009688": [(365+dx,100),(462+dx,138)],
        "e03245": [(442+dx,330),(538+dx,341),(440+dx,350)],
        # 50% purple over red and white. The last sample changes its
        # underlying color when the parent group moves underneath it.
        "a83173": [(526,382)],
        "b898d0": [(585,416)],
        "e68522": [(701,206),(770,225)],
        # Straddle both hidden seams of the 2x2 owner and its outer edges.
        "8cc8f0": [(125,485),(277,527),(283,533),(right-5,bottom-5)],
        "ffca52": [(right+5,485),(715,527),(715,533),(715,bottom-5)],
        "abdbad": [(125,bottom+5),(277,625),(283,625),(right-5,655)],
        "ef8c85": [(right+5,bottom+5),(715,655)],
    }
    regions.setdefault("ffffff" if bands else "e2e8f0", []).extend(
        [(725,485),(815,655),(275,695),(815,695)])
    regions["a83173" if dx else "b898d0"].append((583,380))
    for color, points in regions.items():
        for x,y in points:
            rgb = pm.pixel(int(x*pm.width/960), int(y*pm.height/720))[:3]
            assert max(abs(a-b) for a,b in zip(rgb, bytes.fromhex(color),strict=True)) <= 4, (x,y,color,rgb)
    return sum(map(len, regions.values()))


def check_pdf(path, edited, bands=False):
    import pymupdf as pdf
    with pdf.open(path) as doc:
        assert len(doc) == 1
        page = doc[0]
        assert abs(page.rect.width-720)<.2 and abs(page.rect.height-540)<.2
        samples = raster(page.get_pixmap(matrix=pdf.Matrix(4/3,4/3)), edited, bands)
        edge, seam = (480, 570) if bands and edited else (540, 600)
        if bands:
            assert sorted(w[4] for w in page.get_text("words")) == ["End","Merged","Tall","Wide"]
        # Impress may put opacity on a parent transparency group while
        # Chromium sets the path's fill alpha. Compare the effective paint.
        for label, left, top, right, bottom in [
            ("Merged",120,480,edge,seam),("Tall",edge,480,720,seam),
            ("Wide",120,seam,edge,660),("End",edge,seam,720,660),
        ]:
            rect, = page.search_for(label)
            assert left*.75 <= rect.x0 < rect.x1 <= right*.75 and top*.75 <= rect.y0 < rect.y1 <= bottom*.75, (label,rect)
        shapes = []
        groups = {}
        for item in page.get_drawings(extended=True):
            level = item["level"]
            groups = {depth: alpha for depth, alpha in groups.items() if depth < level}
            if item["type"] == "group":
                assert item["blendmode"] == "Normal"
                groups[level] = item["opacity"]
            elif item.get("fill"):
                shapes.append(dict(item, effective_alpha=math.prod(groups.values()) * item["fill_opacity"]))
        for i, color in [(0,"e03245"),(2,"009688"),(3,"7030a0"),(4,"e68522")]:
            matching = [d for d in shapes if d["fill"] and len(d["fill"]) == 3 and
                        max(abs(v*255-c) for v,c in zip(d["fill"],bytes.fromhex(color))) < 2]
            assert len(matching) == 1, (color,matching)
            assert abs(matching[0]["effective_alpha"] - (.5 if i == 3 else 1)) <= .005, (color, matching[0])
            pts = []
            for op, *args in matching[0]["items"]:
                for value in args:
                    if isinstance(value,pdf.Rect):
                        pts.extend([value.tl,value.tr,value.br,value.bl])
                    elif isinstance(value,pdf.Point):
                        pts.append(value)
            for x,y in corners(60 if edited and not bands else 0)[i]:
                assert any(math.hypot(p.x/.75-x,p.y/.75-y)<1 for p in pts), (color,x,y,pts)
        return samples


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify_folder(folder, browser, bands=False):
    import pymupdf as pdf
    result = {}
    for suffix in ("", "-saved", "-edited"):
        name = ("merged-bands" if bands else "nested-geometry") + suffix
        source = folder/(name+".pptx")
        edited = suffix == "-edited"
        check_package(source, edited, bands)
        item = result[name] = dict(sha256=sha(source))
        if browser and suffix == "-saved":
            continue
        if browser:
            for kind in ("canvas", "thumbnail"):
                png = folder/(name+"-"+kind+".png")
                item[kind] = dict(sha256=sha(png), samples=raster(pdf.Pixmap(str(png)), edited, bands))
        path = folder/(name+".pdf")
        item["pdf"] = dict(sha256=sha(path), samples=check_pdf(path, edited, bands))
    return result


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions required")
    folder = Path(sys.argv[1])
    bands = sys.argv[2] == "bands"
    browser = sys.argv[2] in ("browser", "bands")
    assert sys.argv[2] in ("impress","browser","bands")
    name = "merged-bands.pptx" if bands else "nested-geometry.pptx"
    assert sha(folder/name) == sha(Path(__file__).parent/"fixtures"/name)
    print(json.dumps(dict(checks=verify_folder(folder,browser,bands), result="passed", script_sha256=sha(Path(__file__)))))
