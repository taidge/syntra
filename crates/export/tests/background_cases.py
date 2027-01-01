"""Independent DrawingML checks for master, layout and local slide fills."""
from fractions import Fraction
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile

from PIL import Image
from pptx import Presentation
from pptx.oxml.ns import qn


def signature(node):
    tag = node.tag.split("}")[-1]
    attrs = dict(node.attrib)
    if tag == "gradFill":
        attrs.setdefault("flip", "none")
    return tag, attrs, [signature(child) for child in node]


def bitmap(owner, bg):
    fill = bg.find("{*}bgPr/{*}blipFill")
    assert fill is not None
    blip = fill.find("{*}blip")
    rid = blip.get(qn("r:embed"))
    assert rid and owner.part.rels[rid].reltype.endswith("/image")
    with Image.open(BytesIO(owner.part.related_part(rid).blob)) as image:
        size = image.size
        density = tuple(round(d) for d in image.info.get("dpi", ()))
        assert density == (192,192), ("missing or changed intrinsic DPI", density)
        dpi = int(fill.get("dpi",0)) or density[0]
        rgb = image.convert("RGB")
        colors = [rgb.getpixel((size[0]*x//4, size[1]*y//4)) for y in (1,3) for x in (1,3)]
    def edges(path):
        node = fill.find(path)
        return tuple(int(node.get(k,0)) if node is not None else 0 for k in "ltrb")
    source = edges("{*}srcRect")
    alpha = [int(node.get("amt")) for node in blip.findall("{*}alphaModFix")]
    tile = fill.find("{*}tile")
    if tile is None:
        assert fill.find("{*}stretch") is not None
        mode = ("stretch", edges("{*}stretch/{*}fillRect"))
    else:
        assert fill.find("{*}stretch") is None
        # The raster may be downsampled. Compare exact physical periods on
        # each axis, including DPI, rather than equating raw scale attributes.
        periods = tuple(Fraction(size[i]*int(tile.get("s"+axis,100000)), dpi)
                        for i,axis in enumerate("xy"))
        mode = ("tile", periods, tile.get("algn","tl"), tile.get("flip","none"),
                int(tile.get("tx",0)), int(tile.get("ty",0)))
    return source, alpha, colors, mode


def check_formats(deck):
    # Expected dimensions are independent of the file emitted by Syntra.
    for page, (slide, (w,h,fmt), (width,height)) in enumerate(zip(deck.slides, FORMAT_SIZES, PERIODS, strict=True), 1):
        fill = slide._element.find("{*}cSld/{*}bg/{*}bgPr/{*}blipFill")
        assert fill is not None
        dpi = int(fill.get("dpi",0))
        tile = fill.find("{*}tile")
        assert tile is not None and dpi > 0
        assert w*96*int(tile.get("sx")) == width*dpi*100000
        assert h*96*int(tile.get("sy")) == height*dpi*100000
        assert tile.get("algn") == "tl" and tile.get("flip") == "none"
        assert (int(tile.get("tx")),int(tile.get("ty"))) == (0,0)
        relation = slide.part.rels[fill.find("{*}blip").get(qn("r:embed"))]
        assert not relation.is_external and relation.reltype.endswith("/image")
        part = relation.target_part
        assert part.content_type == "image/"+fmt.lower()
        with Image.open(BytesIO(part.blob)) as image:
            assert image.format == fmt and image.size == (w,h)
            pixels = image.convert("RGBA")
            for i,color in enumerate([RED,GREEN,BLUE,YELLOW]):
                alpha = 128 if i == 0 and page == 3 else 255
                assert pixels.getpixel((w*(1+2*(i%2))//4,h*(1+2*(i//2))//4)) == (*color,alpha)


def color_layers(deck):
    from lxml import etree
    from pptx.opc.constants import RELATIONSHIP_TYPE as RT

    for slide in deck.slides:
        master = slide.slide_layout.slide_master
        root = etree.fromstring(master.part.part_related_by(RT.THEME).blob)
        yield signature(root.find(".//{*}clrScheme"))[2]
        for layer in (master, slide.slide_layout, slide):
            xml = layer._element
            for name in ("clrMap", "clrMapOvr", "cSld/{*}bg/{*}bgPr/{*}solidFill"):
                node = xml.find("{*}"+name)
                yield None if node is None else signature(node)
            for shape in xml.findall("{*}cSld/{*}spTree/{*}sp"):
                yield signature(shape.find("{*}spPr/{*}solidFill"))
                for run in shape.findall("{*}txBody/{*}p/{*}r"):
                    yield signature(run.find("{*}rPr/{*}solidFill"))


def scheme_paints(deck):
    assert len(deck.slides) == 1
    page = deck.slides[0]
    assert len(page.shapes) == 9
    for shape in list(page.shapes)[:7]:
        yield signature(shape.element.find("{*}spPr/{*}solidFill"))
    for cell in page.shapes[7].table.iter_cells():
        for path in ("{*}tcPr/{*}solidFill", "{*}tcPr/{*}lnT/{*}solidFill",
                     "{*}txBody/{*}p/{*}r/{*}rPr/{*}solidFill"):
            yield signature(cell._tc.find(path))
    chart = page.shapes[8].chart._element
    series, = chart.findall(".//{*}ser")
    point, = series.findall("{*}dPt")
    assert point.find("{*}idx").get("val") == "1"
    yield signature(series.find("{*}spPr/{*}solidFill"))
    yield signature(point.find("{*}spPr/{*}solidFill"))
    yield signature(chart.find(".//{*}valAx/{*}majorGridlines/{*}spPr/{*}ln/{*}solidFill"))


def check_schemes(deck, source):
    from lxml import etree
    from pptx.opc.constants import RELATIONSHIP_TYPE as RT
    assert list(scheme_paints(deck)) == list(scheme_paints(Presentation(source)))
    master = deck.slides[0].slide_layout.slide_master
    theme = etree.fromstring(master.part.part_related_by(RT.THEME).blob)
    palette = theme.find(".//{*}clrScheme")
    assert [palette.find(f"{{*}}accent{i}/{{*}}srgbClr").get("val") for i in range(1,7)] == [
        "38BDF8","A78BFA","34D399","FBBF24","FB7185","22D3EE"]


class BackgroundCase:
    def __init__(self, stem, note, probes, expected):
        self.stem = stem
        self.source = Path(__file__).parent / "fixtures" / (stem+".pptx")
        self.edited = stem+"-edited.pptx"
        self.note = note
        self.probes = probes
        self.expected = expected

    def backgrounds(self, deck):
        assert len(deck.slides) == len(self.probes)
        for slide in deck.slides:
            for owner in (slide, slide.slide_layout, slide.slide_layout.slide_master):
                bg = owner._element.find("{*}cSld/{*}bg")
                if bg is None:
                    yield None
                elif self.stem == "tiles":
                    yield bitmap(owner, bg)
                else:
                    kind = "pattFill" if self.stem == "patterns" else "gradFill"
                    fill = bg.find("{*}bgPr/{*}"+kind)
                    assert fill is not None
                    yield signature(fill)

    def check(self, data):
        deck = Presentation(BytesIO(data))
        assert deck.slides[0].notes_slide.notes_text_frame.text == self.note
        if self.stem == "patterns":
            for slide, preset in zip(deck.slides, PATTERNS, strict=True):
                layout = slide.slide_layout
                bg = next(bg for layer in (slide, layout, layout.slide_master)
                          if (bg := layer._element.find("{*}cSld/{*}bg")) is not None)
                tile = bg.find("{*}bgPr/{*}pattFill")
                assert tile is not None and tile.get("prst") == preset
        if self.stem == "schemes":
            check_schemes(deck, self.source)
            return
        if self.stem == "formats":
            check_formats(deck)
            return
        if self.stem == "maps":
            assert len(deck.slides) == len(self.probes)
            assert list(color_layers(deck)) == list(color_layers(Presentation(self.source)))
            return
        assert list(self.backgrounds(deck)) == list(self.backgrounds(Presentation(self.source)))
        if self.stem == "tiles":
            with ZipFile(BytesIO(data)) as package:
                assert len([n for n in package.namelist() if n.startswith("ppt/media/")]) == 2

    def text_colors(self, data):
        import pymupdf
        colors = []
        with pymupdf.open(stream=data, filetype="pdf") as doc:
            assert len(doc) == len(self.probes)
            for page in doc:
                spans = [s for b in page.get_text("dict")["blocks"]
                         for line in b.get("lines", []) for s in line["spans"]]
                assert "".join(s["text"] for s in spans) == "Text"
                color, = {s["color"] for s in spans}
                colors.append(list(color.to_bytes(3, "big")))
        return colors

    def text_differences(self, colors):
        # The text and the third patch have the same tx1 role, but travel
        # through separate paragraph and drawing pipelines.
        return [dict(slide=i, actual=rgb, expected=row[3])
                for i,(rgb,row) in enumerate(zip(colors, self.expected, strict=True),1)
                if rgb != row[3]]

    def pixels(self, data, original=False):
        import pymupdf
        samples = []
        with pymupdf.open(stream=data, filetype="pdf") as doc:
            assert len(doc) == len(self.probes)
            for page, points in zip(doc, self.probes, strict=True):
                if self.stem == "schemes":
                    spans = [(s["text"], s["color"]) for block in page.get_text("dict")["blocks"]
                             for line in block.get("lines", []) for s in line["spans"]
                             if s["text"] in ("Sun","Ice")]
                    sun, ice = (0x6D548B, 0x4F81BD) if original else (0xF0AE04, 0x38BDF8)
                    assert sorted(spans) == [("Ice", ice), ("Sun", sun)], spans
                # A 96 dpi pixel footprint straddles adjacent one-unit hatches.
                # Sample its center on a finer grid, rendering just the probe area.
                scale = 5 if self.stem == "patterns" else 1
                w, h = page.rect.width/960, page.rect.height/720
                clip = None
                if scale > 1:
                    xs, ys = zip(*points)
                    clip = pymupdf.Rect((min(xs)-2)*w, (min(ys)-2)*h, (max(xs)+3)*w, (max(ys)+3)*h)
                pix = page.get_pixmap(matrix=pymupdf.Matrix(scale/w, scale/h), clip=clip)
                samples.append([list(pix.pixel(x*scale+scale//2-pix.x, y*scale+scale//2-pix.y))
                                for x,y in points])
        return samples


    def differences(self, samples, original=False):
        schemes = self.stem == "schemes"
        palette = ORIGINAL_SCHEMES if original and schemes else self.expected
        tolerance = 2 if schemes else 12
        assert len(samples) == len(palette)
        result = []
        for index, (actual, wanted) in enumerate(zip(samples, palette, strict=True)):
            assert len(actual) == len(wanted)
            for point, rgb, expected in zip(self.probes[index], actual, wanted, strict=True):
                assert len(rgb) == 3 and all(type(v) is int and 0 <= v <= 255 for v in rgb)
                if max(abs(a-b) for a,b in zip(rgb, expected, strict=True)) > tolerance:
                    result.append(dict(slide=index+1, point=point, actual=rgb, expected=expected))
        return result


    def verify_colors(self, samples, original=False):
        errors = self.differences(samples, original)
        assert not errors, errors


# Coordinates are in 96 dpi slide space. Include both sides of the hard stop,
# the radial half-radius, a displaced center, both angle modes and mirrored cells.
PROBES = [
    [(276,210), (303,220), (957,717), (406,72)],
    [(480,360), (780,360), (4,4)],
    [(240,360), (600,360), (240,180), (956,360)],
    [(4,360), (480,360), (956,360)],
    [(406,72), (480,360), (957,717)],
    [(4,30), (240,30), (476,30), (720,400), (956,400)],
]
RED, GREEN, BLUE = [255,0,0], [0,255,0], [0,0,255]
EXPECTED = [
    [[10,245,0], [4,4,251], [255,255,102], [2,2,253]],
    [RED, GREEN, BLUE], [RED, GREEN, GREEN, BLUE], [RED, GREEN, BLUE],
    [[110,145,0], GREEN, BLUE], [RED, GREEN, BLUE, GREEN, RED],
]


WHITE, YELLOW = [255,255,255], [255,255,0]
# Page 3 restores the master. Page 5 explicitly resets every role to the
# original theme. The last patch on each slide is a literal, never remapped.
DK1, LT1, DK2, LT2 = [16,32,48], [241,242,243], [64,80,96], [255,238,221]
A1,A2,A3,A4,A5,A6 = [208,32,64],[32,176,96],[32,64,208],[208,160,32],[136,34,170],[34,136,153]
LINK, VISITED = [170,68,136], [119,34,68]
MASTER = [LT2,A2,A1,DK2,VISITED,LT2,A2]
FORMAT_SIZES = [(160,120,"GIF"),(160,120,"PNG"),(160,120,"PNG"),
                (160,120,"PNG"),(96,72,"PNG"),(1024,768,"PNG")]
PERIODS = [(160,120),(80,120),(160,120),(160,120),(96,72),(256,192)]
# Independently calculated with HLS lightness and linear-light tint/shade.
SCHEME_POINTS = [[(85+130*i,100) for i in range(7)] + [(400,290),(790,290),(300,550),(650,550),(220,215)]]
FIXED = [79,129,189]
ORIGINAL_SCHEMES = [[
    [149,179,215],[90,137,193],[224,168,166],[187,207,154],[123,148,69],FIXED,FIXED,
    [137,65,6],FIXED,[129,48,46],[56,151,176],[63,146,169]]]
# Reference measurements taken with check-pattern-hatches.ps1. Store
# unmodified GDI+ rows separately from the phase observed in WPS 12.1.
# For the sphere, the reference is turned 180 degrees instead of shifted.
HATCHES = {
    "horz": ("Horizontal", 0xFF00000000000000, 0, 1),
    "vert": ("Vertical", 0x8080808080808080, 1, 0),
    "dnDiag": ("ForwardDiagonal", 0x8040201008040201, 0, 0),
    "upDiag": ("BackwardDiagonal", 0x0102040810204080, 0, 0),
    "diagCross": ("DiagonalCross", 0x8142241818244281, 0, 0),
    "cross": ("Cross", 0xFF80808080808080, 1, 1),
    "smGrid": ("SmallGrid", 0xFF888888FF888888, 1, 1),
    "lgGrid": ("LargeGrid", 0xFF80808080808080, 1, 1),
    "smCheck": ("SmallCheckerBoard", 0x9966669999666699, 0, 0),
    "lgCheck": ("LargeCheckerBoard", 0xF0F0F0F00F0F0F0F, 0, 0),
    "pct5": ("Percent05", 0x8000000008000000, 1, 1),
    "pct10": ("Percent10", 0x8000080080000800, 1, 1),
    "pct20": ("Percent20", 0x8800220088002200, 1, 1),
    "pct25": ("Percent25", 0x8822882288228822, 1, 1),
    "pct30": ("Percent30", 0xAA44AA11AA44AA11, 1, 1),
    "pct40": ("Percent40", 0xAA55AA51AA55AA15, 3, 7),
    "pct50": ("Percent50", 0xAA55AA55AA55AA55, 0, 0),
    "pct60": ("Percent60", 0xEE55BB55EE55BB55, 1, 3),
    "pct70": ("Percent70", 0x77DD77DD77DD77DD, 1, 1),
    "pct75": ("Percent75", 0x77FFDDFF77FFDDFF, 1, 1),
    "pct80": ("Percent80", 0xEFFFFEFFEFFFFEFF, 3, 3),
    "pct90": ("Percent90", 0xFFFFFFF7FFFFFF7F, 1, 7),
    "ltHorz": ("LightHorizontal", 0xFF000000FF000000, 0, 1),
    "ltVert": ("LightVertical", 0x8888888888888888, 1, 0),
    "dkHorz": ("DarkHorizontal", 0xFFFF0000FFFF0000, 0, 2),
    "dkVert": ("DarkVertical", 0xCCCCCCCCCCCCCCCC, 2, 0),
    "narHorz": ("NarrowHorizontal", 0xFF00FF00FF00FF00, 0, 1),
    "narVert": ("NarrowVertical", 0x5555555555555555, 1, 0),
    "dashHorz": ("DashedHorizontal", 0xF00000000F000000, 0, 5),
    "dashVert": ("DashedVertical", 0x8080808008080808, 1, 4),
    "ltDnDiag": ("LightDownwardDiagonal", 0x8844221188442211, 0, 0),
    "ltUpDiag": ("LightUpwardDiagonal", 0x1122448811224488, 0, 0),
    "dkDnDiag": ("DarkDownwardDiagonal", 0xCC663399CC663399, 0, 3),
    "dkUpDiag": ("DarkUpwardDiagonal", 0x3366CC993366CC99, 0, 3),
    "wdDnDiag": ("WideDownwardDiagonal", 0xC1E070381C0E0783, 0, 0),
    "wdUpDiag": ("WideUpwardDiagonal", 0x83070E1C3870E0C1, 0, 0),
    "dashDnDiag": ("DashedDownwardDiagonal", 0x0000884422110000, 0, 0),
    "dashUpDiag": ("DashedUpwardDiagonal", 0x0000112244880000, 0, 0),
    "dotGrid": ("DottedGrid", 0xAA00800080008000, 1, 1),
    "smConfetti": ("SmallConfetti", 0x8008400210012004, 0, 6),
    "lgConfetti": ("LargeConfetti", 0xB130031BD8C00C8D, 0, 0),
    "horzBrick": ("HorizontalBrick", 0xFF808080FF080808, 1, 5),
    "diagBrick": ("DiagonalBrick", 0x0102040818244281, 4, 4),
    "solidDmnd": ("SolidDiamond", 0x10387CFE7C381000, 7, 7),
    "openDmnd": ("OutlinedDiamond", 0x8244281028448201, 3, 3),
    "dotDmnd": ("DottedDiamond", 0x8000220008002200, 1, 1),
    "plaid": ("Plaid", 0xAA55AA55F0F0F0F0, 4, 4),
    "sphere": ("Sphere", 0x77898F8F7798F8F8, 0, 0),
    "weave": ("Weave", 0x8854224588142251, 0, 0),
    "divot": ("Divot", 0x0010081000800180, 4, 1),
    "shingle": ("Shingle", 0x038448300C020101, 0, 0),
    "wave": ("Wave", 0x001825C0001825C0, 5, 1),
    "trellis": ("Trellis", 0xFF66FF99FF66FF99, 0, 3),
    "zigZag": ("ZigZag", 0x8142241881422418, 4, 0),
}
BLACK = [0,0,0]
TILE = [(64+x,64+y) for y in range(8) for x in range(8)]
# Check both repetition axes and their intersection outside the first tile.
TILE += [(72,64),(64,72),(79,79)]
PATTERNS = [*HATCHES, None, "horz", "vert", None]


def pattern_geometry(pdf):
    """Explain external render differences independently of our raster tile model."""
    from hashlib import sha256
    from math import atan2, cos, degrees, radians, sin
    from statistics import median
    import pymupdf

    def rgb(value):
        return [round(c*255) for c in value[:3]]

    pages = []
    with pymupdf.open(pdf) as doc:
        assert len(doc) == len(CASES["patterns"].probes)
        for page in doc:
            strokes = {}
            groups, fills = [], []
            geometry = sha256()
            for path in page.get_cdrawings(extended=True):
                kind = path["type"]
                if kind == "group" and path["opacity"] != 1:
                    groups.append(path["opacity"])
                if path.get("fill"):
                    fills.append((rgb(path["fill"]), path["fill_opacity"]))
                if "s" not in kind or not path.get("color"):
                    continue
                for item in path["items"]:
                    if item[0] != "l":
                        continue
                    _, (x, y), (end_x, end_y) = item
                    # Coordinates are in PDF points with the origin at top left.
                    angle = round(degrees(atan2(end_y-y, end_x-x))) % 180
                    normal = y*cos(radians(angle)) - x*sin(radians(angle))
                    key = (angle, round(path["width"], 4), tuple(rgb(path["color"])), path["stroke_opacity"])
                    strokes.setdefault(key, []).append(normal)
                    geometry.update(repr((key, item)).encode("ascii"))
            lines = []
            for (angle, width, color, alpha), offsets in sorted(strokes.items()):
                offsets.sort()
                steps = [b-a for a,b in zip(offsets, offsets[1:]) if b-a > .01]
                lines.append(dict(angle=angle, width_pt=width, rgb=list(color), opacity=alpha,
                                  segments=len(offsets), pitch_pt=round(median(steps),3) if steps else None))
            pages.append(dict(lines=lines, fills=fills, group_opacity=groups,
                              images=len(page.get_images()), line_sha256=geometry.hexdigest()))
    return pages


def pattern_tiles():
    for i, preset in enumerate(PATTERNS, 1):
        _, bits, dx, dy = HATCHES[preset or "pct5"]
        ink = {1: FIXED, 3: [255,127,127], 56: BLACK, 58: BLACK}.get(i, RED)
        paper = WHITE if i in (57,58) else BLUE
        colors = []
        for x,y in TILE:
            bit = ((y+dy)%8)*8 + (x+dx)%8
            if preset != "sphere":
                bit = 63-bit
            colors.append(ink if bits & (1<<bit) else paper)
        yield colors


CASES = {
    "patterns": BackgroundCase("patterns", "Pattern notes", [TILE]*len(PATTERNS), list(pattern_tiles())),
    "schemes": BackgroundCase("schemes", "Scheme notes", SCHEME_POINTS, [[
        [136,215,251],[57,189,248],[211,197,252],[143,223,186],[39,168,121],[56,189,248],FIXED,
        [9,100,114],FIXED,[69,10,242],[250,60,87],[214,95,113]]]),
    "formats": BackgroundCase("formats", "Format notes",
        [[(w*x//4,h*y//4) for x,y in [(1,1),(3,1),(1,3),(3,3),(5,1),(1,5),(7,7)]] for w,h in PERIODS],
        [[first,GREEN,BLUE,YELLOW,first,first,YELLOW] for first in [RED,RED,[255,127,127],RED,RED,RED]]),
    "maps": BackgroundCase("maps", "Color notes",
        [[(24,24)] + [(120+i*140,360) for i in range(6)]] * 6, [
            MASTER, [A4,A3,A1,A2,LINK,LT2,A2], MASTER,
            [A6,A1,A5,A3,A2,LT2,A2], [LT1,A1,A2,DK1,LINK,LT2,A2],
            [LT1,A2,A3,LINK,A6,LT2,A2],
        ]),
    "gradients": BackgroundCase("gradients", "Gradient notes", PROBES, EXPECTED),
    "tiles": BackgroundCase("tiles", "Picture notes", [
        [(40,120), (112,90), (344,130), (360,130), (150,256), (150,272), (820,600), (890,400)],
        [(390,300), (448,300), (472,300), (560,370), (640,440), (800,440), (800,515), (390,545)],
        [(100,80), (330,120), (650,120), (400,580), (800,580)],
        [(690,630), (785,640), (815,640), (700,700), (940,700), (660,640), (700,555)],
        [(10,10), (60,10), (10,45), (60,45), (90,70), (950,710)],
        [(20,20), (220,20), (260,20), (20,200), (460,330), (500,380), (940,700)],
    ], [
        [WHITE,RED,RED,GREEN,RED,BLUE,YELLOW,WHITE],
        [RED,RED,GREEN,YELLOW,YELLOW,BLUE,RED,RED],
        [WHITE,[255,127,127],[127,255,127],[127,127,255],[255,255,127]],
        [RED,RED,GREEN,BLUE,YELLOW,RED,RED],
        [RED,GREEN,BLUE,YELLOW,RED,YELLOW],
        [RED,RED,GREEN,BLUE,YELLOW,RED,YELLOW],
    ]),
}


if __name__ == "__main__":
    import json
    import sys
    if not __debug__:
        raise RuntimeError("Assertions required")
    case = CASES[sys.argv[1]]
    if len(sys.argv) == 2:
        print(json.dumps(case.probes))
    elif sys.argv[2] == "--hatches":
        measured = json.load(sys.stdin)
        expected = {name: f"{bits:016X}" for name,bits,_,_ in HATCHES.values()}
        assert case.stem == "patterns" and len(expected) == 54
        assert measured == expected, sorted(set(expected.items()) ^ set(measured.items()))
        print("Verified all 54 Windows hatch references")
    elif sys.argv[2] in ("--png","--pattern-probe"):
        from hashlib import sha256
        probe = sys.argv[2] == "--pattern-probe"
        assert (case.stem == "patterns" if probe else sys.argv[3] in ("original", "edited"))
        files = sys.argv[3:] if probe else sys.argv[4:]
        colors, pages = [], []
        for file, points in zip(files, case.probes, strict=True):
            with Image.open(file) as image:
                assert image.size == (960,720)
                rgb = image.convert("RGB")
                colors.append([list(rgb.getpixel(point)) for point in points])
                if probe:
                    pages.append(sha256(rgb.tobytes()).hexdigest())
        if probe:
            # Compare every pixel across a notes edit separately from tile fidelity.
            from collections import Counter
            assert len(set(pages)) > 1, "All pattern renders are identical"
            errors = Counter(e["slide"] for e in case.differences(colors))
            # An omitted preset can select horizontal lines in WPS. Require
            # either complete tile and keep any departure from pct5 visible.
            for page in errors:
                assert page in (55,58), (page,errors)
                ink, paper = (RED, BLUE) if page == 55 else (BLACK, WHITE)
                assert colors[page-1] == [ink if y%8 == 7 else paper for x,y in TILE]
            print(json.dumps(dict(pages=pages, differences=errors)))
        else:
            print(json.dumps(colors))
            case.verify_colors(colors, original=sys.argv[3] == "original")
    else:
        case.check(Path(sys.argv[2]).read_bytes())
        case.verify_colors(json.load(sys.stdin))
        pdf = Path(sys.argv[3]).read_bytes()
        case.verify_colors(case.pixels(pdf))
        if case.stem == "maps":
            errors = case.text_differences(case.text_colors(pdf))
            assert not errors, errors
