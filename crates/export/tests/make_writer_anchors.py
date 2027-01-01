"""D03 host paragraphs start below an editable line. All page margins differ."""
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo
import make_writer_pictures as base

CASES = ("Paper", "Content", "Simple", "Square", "Tight", "Through", "TopBottom", "Layers",
         "InOdd", "InEven", "OutOdd", "OutEven",
         "GutterOdd", "GutterEven", "EdgeOdd", "EdgeEven")


def drawing(name, index):
    source = base.drawing(True)
    start = source.index("<wp:anchor")
    end = source.index("<wp:extent")
    simple = name=="Simple"
    layer = 88 if name=="Front" else 12
    behind = int(name=="Back")
    def axis(direction, ref, value):
        kind = "align" if isinstance(value,str) else "posOffset"
        return f'<wp:position{direction} relativeFrom="{ref}"><wp:{kind}>{value}</wp:{kind}></wp:position{direction}>'
    if name=="Paper":
        axes = axis("H","page","center")+axis("V","page","center")
    elif name=="Content":
        axes = axis("H","margin","right")+axis("V","margin","bottom")
    elif name.startswith(("In", "Out")):
        side = "inside" if name.startswith("In") else "outside"
        axes = axis("H","margin",side)+axis("V","margin",side)
    elif name.startswith(("Gutter","Edge")):
        band = "insideMargin" if name.startswith("Gutter") else "outsideMargin"
        axes = axis("H",band,"center")+axis("V",band,"center")
        source = source.replace('cx="952500" cy="1066800"', 'cx="228600" cy="304800"')
    elif name in ("Front","Back","Simple"):
        axes = axis("H","page",1524000)+axis("V","page",1524000)
    else:
        axes = axis("H","column","left")+axis("V","paragraph",0)
    tag = f"""<wp:anchor distL="0" distT="0" distR="76200" distB="76200" simplePos="{int(simple)}" relativeHeight="{layer}" behindDoc="{behind}" locked="0" layoutInCell="1" allowOverlap="1">
<wp:simplePos x="{1219200 if simple else 0}" y="{1143000 if simple else 0}"/>{axes}"""
    wrap = '<wp:wrapNone/>'
    if name in ("Tight","Through"):
        wrap = f"""<wp:wrap{name} wrapText="right"><wp:wrapPolygon edited="1">
<wp:start x="0" y="0"/><wp:lineTo x="21600" y="0"/><wp:lineTo x="10800" y="21600"/>
<wp:lineTo x="0" y="21600"/><wp:lineTo x="0" y="0"/></wp:wrapPolygon></wp:wrap{name}>"""
    if name=="Square":
        wrap = '<wp:wrapSquare wrapText="right"/>'
    if name=="TopBottom":
        wrap = '<wp:wrapTopAndBottom/>'
    result = (source[:start]+tag+source[end:]).replace('<wp:wrapNone/>',wrap)
    result = result.replace('id="2" name="Floating"',f'id="{index}" name="{name}"').replace('descr="Floating"',f'descr="{name}"')
    if name=="Back":
        result = result.replace('imgFloating','imgInline').replace('linkFloating','linkInline')
        result = result.replace('l="30000" t="20000" r="20000" b="10000"', 'l="20000" t="10000" r="30000" b="20000"')
    return result


def build():
    data = BytesIO()
    with ZipFile(BytesIO(base.build())) as src, ZipFile(data,"w") as dst:
        for name in src.namelist():
            body = src.read(name)
            if name=="word/document.xml":
                xml = body.decode()
                paras = []
                for index,label in enumerate(CASES):
                    before = "<w:pageBreakBefore/>" if index else ""
                    paras.append(f"<w:p><w:pPr>{before}</w:pPr><w:r><w:t>{label}Title</w:t></w:r></w:p>")
                    pics = (drawing("Front",8)+drawing("Back",9)) if label=="Layers" else drawing(label,index+1+int(index>7))
                    lines = "<w:br/>".join(f"<w:t>Row{i}</w:t>" for i in range(9))
                    paras.append(f'<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/></w:pPr><w:r>{pics}{lines}</w:r></w:p>')
                xml = xml[:xml.index("<w:body>")+8]+"".join(paras)+xml[xml.index("<w:sectPr>"):]
                body = xml.replace('w:left="720" w:right="720"','w:left="1080" w:right="600"').replace('w:bottom="720"','w:bottom="960"').encode()
            part=ZipInfo(name)
            part.create_system=0
            dst.writestr(part,body)
    return data.getvalue()


if __name__ == "__main__":
    (Path(__file__).with_name("fixtures")/"writer-anchors.docx").write_bytes(build())
