"""Hand-authored DrawingML in a blank python-pptx package, independent of Syntra."""
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
from pptx import Presentation
from pptx.oxml import parse_xml
from pptx.oxml.ns import nsdecls


def fill(owner, geometry, extra="", linear=False):
    canvas = owner._element.find("{*}cSld")
    previous = canvas.find("{*}bg")
    if previous is not None:
        canvas.remove(previous)
    stops = [(0,"FF0000"), (50000,"00FF00"), (100000,"0000FF")]
    if linear:
        stops = [(0,"FF0000"), (30000,"00FF00"), (30000,"0000FF"), (100000,"FFFF00")]
    entries = ""
    for pos, color in stops:
        alpha = '<a:alpha val="60000"/>' if color == "FFFF00" else ""
        entries += f'<a:gs pos="{pos}"><a:srgbClr val="{color}">{alpha}</a:srgbClr></a:gs>'
    xml = f"""<p:bg {nsdecls("p","a")}><p:bgPr><a:gradFill {extra}>
    <a:gsLst>{entries}</a:gsLst>{geometry}</a:gradFill></p:bgPr></p:bg>"""
    canvas.insert(0, parse_xml(xml))


def blank_deck():
    deck = Presentation()
    master = deck.slide_master
    for i, item in reversed(list(enumerate(master._element.find("{*}sldLayoutIdLst")))):
        if i >= 2:
            master.part.drop_rel(item.rId)
            item.getparent().remove(item)
    first, second = deck.slide_layouts
    for template in (master, first, second):
        for shape in list(template.shapes):
            shape.element.getparent().remove(shape.element)
    return deck


def patterns():
    deck = blank_deck()
    first, second = deck.slide_layouts

    def pattern(owner, preset=None, color='<a:srgbClr val="FF0000"/>', paper=True):
        canvas = owner._element.find("{*}cSld")
        previous = canvas.find("{*}bg")
        if previous is not None:
            canvas.remove(previous)
        attr = f' prst="{preset}"' if preset else ""
        fg = f"<a:fgClr>{color}</a:fgClr>" if color else ""
        bg = '<a:bgClr><a:srgbClr val="0000FF"/></a:bgClr>' if paper else ""
        canvas.insert(0, parse_xml(f"""<p:bg {nsdecls("p","a")}><p:bgPr>
          <a:pattFill{attr}>{fg}{bg}</a:pattFill>
        </p:bgPr></p:bg>"""))

    pattern(deck.slide_master, "horz", '<a:schemeClr val="accent1"/>')
    pattern(second, "vert")
    deck.slides.add_slide(first)
    deck.slides.add_slide(second)
    pattern(deck.slides.add_slide(second), "dnDiag", '<a:srgbClr val="FF0000"><a:alpha val="50000"/></a:srgbClr>')
    for preset in (
        "upDiag", "diagCross", "cross", "smGrid", "lgGrid", "smCheck",
        "lgCheck",
        "pct5", "pct10", "pct20", "pct25", "pct30", "pct40",
        "pct50", "pct60", "pct70", "pct75", "pct80", "pct90",
        "ltHorz", "ltVert", "dkHorz", "dkVert", "narHorz", "narVert",
        "dashHorz", "dashVert", "ltDnDiag", "ltUpDiag", "dkDnDiag", "dkUpDiag",
        "wdDnDiag", "wdUpDiag", "dashDnDiag", "dashUpDiag", "dotGrid", "smConfetti",
        "lgConfetti", "horzBrick", "diagBrick", "solidDmnd", "openDmnd", "dotDmnd",
        "plaid", "sphere", "weave", "divot", "shingle", "wave",
        "trellis", "zigZag",
    ):
        pattern(deck.slides.add_slide(first), preset)
    # Each omission is independent. The last slide contains an empty pattFill.
    pattern(deck.slides.add_slide(first))
    pattern(deck.slides.add_slide(first), "horz", color=None)
    pattern(deck.slides.add_slide(first), "vert", paper=False)
    pattern(deck.slides.add_slide(first), color=None, paper=False)
    return deck


def gradients():
    deck = blank_deck()
    master = deck.slide_master
    first, second = deck.slide_layouts
    fill(master, '<a:lin ang="2700000" scaled="1"/>', linear=True)
    focus = '<a:fillToRect l="50000" t="50000" r="50000" b="50000"/>'
    fill(second, f'<a:path path="circle">{focus}</a:path>')
    deck.slides.add_slide(first)
    deck.slides.add_slide(second)
    fill(deck.slides.add_slide(second), '<a:path path="rect"><a:fillToRect l="25000" t="50000" r="75000" b="50000"/></a:path>')
    fill(deck.slides.add_slide(first), f'<a:path path="shape">{focus}</a:path><a:tileRect l="-100000" t="0" r="0" b="0"/>')
    fill(deck.slides.add_slide(first), '<a:lin ang="2700000" scaled="0"/>')
    fill(deck.slides.add_slide(first), '<a:lin ang="0" scaled="0"/><a:tileRect l="0" t="0" r="50000" b="50000"/>', 'flip="xy"')
    return deck


def pictures():
    from PIL import Image
    deck = blank_deck()
    first, second = deck.slide_layouts

    def bitmap(owner, mode, source="", dpi=0, alpha="", large=False):
        w,h = (1920,1440) if large else (160,120)
        image = Image.new("RGB", (w,h), "red")
        image.paste("lime", (w//2,0,w,h//2))
        image.paste("blue", (0,h//2,w//2,h))
        image.paste("yellow", (w//2,h//2,w,h))
        data = BytesIO()
        image.save(data, "PNG", dpi=(192,192))
        _, rid = owner.part.get_or_add_image_part(data)
        canvas = owner._element.find("{*}cSld")
        previous = canvas.find("{*}bg")
        if previous is not None:
            canvas.remove(previous)
        xml = f"""<p:bg {nsdecls("p","a","r")}><p:bgPr><a:blipFill dpi="{dpi}">
        <a:blip r:embed="{rid}">{alpha}</a:blip>{source}{mode}</a:blipFill></p:bgPr></p:bg>"""
        canvas.insert(0, parse_xml(xml))

    bitmap(deck.slide_master, '<a:stretch><a:fillRect l="10000" t="10000" r="10000" b="10000"/></a:stretch>',
           '<a:srcRect l="25000" t="25000"/>')
    bitmap(second, '<a:tile sx="200000" sy="100000" algn="ctr" tx="190500" ty="-95250" flip="xy"/>',
           '<a:srcRect l="25000"/>', dpi=96)
    deck.slides.add_slide(first)
    deck.slides.add_slide(second)
    bitmap(deck.slides.add_slide(second), '<a:stretch><a:fillRect/></a:stretch>',
           '<a:srcRect l="-50000"/>', alpha='<a:alphaModFix amt="50000"/>')
    bitmap(deck.slides.add_slide(first),
           '<a:tile algn="br" tx="-381000" ty="190500" sx="300000" sy="200000" flip="x"/>', dpi=192)
    bitmap(deck.slides.add_slide(first), '<a:tile/>')
    bitmap(deck.slides.add_slide(first), '<a:tile sx="25000" sy="25000"/>', dpi=96, large=True)
    return deck


def maps():
    from lxml import etree
    from pptx.opc.constants import RELATIONSHIP_TYPE as RT
    deck = blank_deck()
    master = deck.slide_master
    first, second = deck.slide_layouts
    theme = master.part.part_related_by(RT.THEME)
    root = etree.fromstring(theme.blob)
    for entry, color in zip(root.find(".//{*}clrScheme"),
                            "102030 F1F2F3 405060 FFEEDD D02040 20B060 2040D0 D0A020 8822AA 228899 AA4488 772244".split(), strict=True):
        entry[:] = [parse_xml(f'<a:srgbClr {nsdecls("a")} val="{color}"/>')]
    theme.blob = etree.tostring(root)
    base = dict(master._element.find("{*}clrMap").attrib)
    master._element.find("{*}clrMap").attrib.update(dict(accent1="accent2", accent2="accent1", bg1="lt2", tx1="dk2", hlink="folHlink"))
    canvas = master._element.find("{*}cSld")
    canvas.remove(canvas.find("{*}bg"))
    canvas.insert(0,parse_xml(f'<p:bg {nsdecls("p","a")}><p:bgPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill></p:bgPr></p:bg>'))

    def mapping(owner, values=None):
        node = owner._element.find("{*}clrMapOvr")
        if values is None:
            owner._element.remove(node)
        else:
            attrs = " ".join(f'{k}="{v}"' for k,v in (base | values).items())
            node[:] = [parse_xml(f'<a:overrideClrMapping {nsdecls("a")} {attrs}/>')]

    def paint(owner, index, token, text=""):
        tag = "srgbClr" if token.startswith("#") else "schemeClr"
        body = ""
        if text:
            body = f'<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr sz="2800"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:rPr><a:t>{text}</a:t></a:r></a:p></p:txBody>'
        owner._element.find("{*}cSld/{*}spTree").append(parse_xml(f"""<p:sp {nsdecls("a","p")}>
        <p:nvSpPr><p:cNvPr id="{index+2}" name="Sample {index}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="{(60+140*index)*9525}" y="1905000"/><a:ext cx="1143000" cy="1905000"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:{tag} val="{token.lstrip("#")}"/></a:solidFill>
        <a:ln><a:noFill/></a:ln></p:spPr>{body}</p:sp>"""))

    mapping(first)
    mapping(second, dict(accent1="accent3",accent2="accent1",bg1="accent4",tx1="accent2"))
    paint(master,0,"accent1")
    for layout in (first,second):
        paint(layout,1,"accent2")
    for i,layout in enumerate((first,second,second,second,first,second)):
        page = deck.slides.add_slide(layout)
        if i in (0,1):
            mapping(page)
        elif i == 3:
            mapping(page,dict(accent1="accent1",accent2="accent5",bg1="accent6",tx1="accent3",hlink="accent2"))
        elif i == 4:
            mapping(page,{})
        elif i == 5:
            mapping(page,dict(accent1="accent2",accent2="accent3",bg1="lt1",tx1="hlink",hlink="accent6"))
        # Page 3 retains the explicit masterClrMapping emitted by python-pptx.
        paint(page,2,"tx1")
        paint(page,3,"hlink")
        paint(page,4,"lt2")
        paint(page,5,"#20B060","Text")
    return deck


def formats():
    from PIL import Image
    from pptx.opc.constants import RELATIONSHIP_TYPE as RT
    from pptx.opc.package import Part
    from pptx.opc.packuri import PackURI
    deck = blank_deck()

    def add(ext, mime, data, attrs=""):
        page = deck.slides.add_slide(deck.slide_layouts[0])
        path = PackURI(f"/ppt/media/source{len(deck.slides)}.{ext}")
        part = Part(path, "image/"+mime, page.part.package, data)
        rid = page.part.relate_to(part, RT.IMAGE)
        xml = f"""<p:bg {nsdecls("p","a","r")}><p:bgPr><a:blipFill>
        <a:blip r:embed="{rid}"/><a:tile {attrs}/></a:blipFill></p:bgPr></p:bg>"""
        page._element.find("{*}cSld").insert(0, parse_xml(xml))

    def vector(dimensions, attrs=""):
        data = f"""<svg xmlns="http://www.w3.org/2000/svg" {dimensions} viewBox="0 0 160 120">
        <rect width="160" height="120" fill="red"/>
        <rect x="80" width="80" height="60" fill="lime"/>
        <rect y="60" width="80" height="60" fill="blue"/>
        <rect x="80" y="60" width="80" height="60" fill="yellow"/></svg>"""
        add("svg","svg+xml",data.encode(),attrs)

    image = Image.new("RGB",(160,120),"red")
    image.paste("lime",(80,0,160,60))
    image.paste("blue",(0,60,80,120))
    image.paste("yellow",(80,60,160,120))
    for fmt in ("GIF","BMP","WEBP"):
        buffer = BytesIO()
        if fmt == "WEBP":
            image = image.convert("RGBA")
            image.paste((255,0,0,128),(0,0,80,60))
        image.save(buffer,fmt,lossless=True,dpi=(192,96))
        add(fmt.lower(),fmt.lower(),buffer.getvalue())
    vector("")
    vector('width="1in" height="0.75in"')
    vector('width="2048" height="1536"', 'sx="12500" sy="12500"')
    return deck


def schemes():
    from pptx.chart.data import CategoryChartData
    from pptx.enum.chart import XL_CHART_TYPE
    from pptx.enum.shapes import MSO_SHAPE

    deck = blank_deck()
    slide = deck.slides.add_slide(deck.slide_layouts[0])

    def paint(slot, **transforms):
        nodes = "".join(f'<a:{name} val="{value}"/>' for name,value in transforms.items())
        return f'<a:solidFill {nsdecls("a")}><a:schemeClr val="accent{slot}">{nodes}</a:schemeClr></a:solidFill>'

    fixed = f'<a:solidFill {nsdecls("a")}><a:srgbClr val="4F81BD"/></a:solidFill>'
    for i, color in enumerate([paint(1,lumMod=60000,lumOff=40000), paint(1,lumOff=40000,lumMod=60000),
                               paint(2,alpha=80000,alphaMod=50000,alphaOff=10000),
                               paint(3,tint=75000), paint(3,shade=60000), paint(1), fixed]):
        shape = slide.shapes.add_shape(MSO_SHAPE.RECTANGLE,(25+130*i)*9525,45*9525,120*9525,130*9525)
        node = shape.element
        node.remove(node.find("{*}style"))
        node.remove(node.find("{*}txBody"))
        props = node.find("{*}spPr")
        props.append(parse_xml(color))
        props.append(parse_xml(f'<a:ln {nsdecls("a")}><a:noFill/></a:ln>'))

    table = slide.shapes.add_table(1,2,80*9525,215*9525,800*9525,115*9525).table
    for i, (fill,text,label) in enumerate([(paint(6,lumMod=45000),paint(4,lumMod=85000),"Sun"),
                                           (fixed, paint(1), "Ice")]):
        cell = table.cell(0,i)._tc
        cell.clear()
        cell.append(parse_xml(f"""<a:txBody {nsdecls("a")}><a:bodyPr/><a:p><a:r>
          <a:rPr sz="2600">{text}</a:rPr><a:t>{label}</a:t></a:r></a:p></a:txBody>"""))
        cell.append(parse_xml(f"""<a:tcPr {nsdecls("a")}><a:lnT w="38100">
          {paint(5,shade=70000)}<a:prstDash val="solid"/></a:lnT>{fill}</a:tcPr>"""))

    data = CategoryChartData()
    data.categories = ["North", "South"]
    data.add_series("Stock", [4, 5])
    chart = slide.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED,
        80*9525,360*9525,800*9525,325*9525,data).chart
    # Give python-pptx axes and their references the same small positive IDs.
    axes = {}
    for tag in ("axId", "crossAx"):
        for node in chart._element.findall(".//{*}" + tag):
            node.set("val", axes.setdefault(node.get("val"), str(len(axes) + 1)))
    ser = chart._element.find(".//{*}ser")
    tx = ser.find("{*}tx")
    tx.addnext(parse_xml(f"""<c:dPt {nsdecls("c","a")}><c:idx val="1"/>
        <c:spPr>{paint(5,lumMod=85000)}</c:spPr></c:dPt>"""))
    tx.addnext(parse_xml(f'<c:spPr {nsdecls("c","a")}>{paint(2,lumMod=65000)}</c:spPr>'))
    grid = chart._element.find(".//{*}valAx/{*}majorGridlines")
    grid.append(parse_xml(f"""<c:spPr {nsdecls("c","a")}><a:ln>
        {paint(3,shade=80000)}</a:ln></c:spPr>"""))
    # python-pptx embeds a freshly timestamped workbook. Pin both core
    # properties to the fixture's original authoring time for stable digests.
    import re
    part = chart.part.chart_workbook.xlsx_part
    book = BytesIO()
    with ZipFile(BytesIO(part.blob)) as source, ZipFile(book, "w") as output:
        for entry in source.infolist():
            payload = source.read(entry)
            if entry.filename == "docProps/core.xml":
                payload = re.sub(rb'(?<=W3CDTF">)[^<]+', b'2026-12-27T02:48:45Z', payload)
            output.writestr(entry, payload)
    part.blob = book.getvalue()
    return deck


def save(deck, filename):
    data = BytesIO()
    deck.save(data)
    with ZipFile(data) as src, ZipFile(Path(__file__).with_name(filename),"w") as dst:
        for entry in src.infolist():
            entry.date_time = (2020,1,1,0,0,0)
            dst.writestr(entry, src.read(entry), compress_type=ZIP_DEFLATED)


if __name__ == "__main__":
    save(schemes(), "schemes.pptx")
    save(patterns(), "patterns.pptx")
    save(gradients(), "gradients.pptx")
    save(pictures(), "tiles.pptx")
    save(maps(), "maps.pptx")
    save(formats(),"formats.pptx")
    from PIL import Image
    frames = [Image.new("RGB", (16,16), color) for color in ("red","blue")]
    frames[0].save(Path(__file__).with_name("animated.webp"), save_all=True,
                   append_images=frames[1:], lossless=True, duration=300)
