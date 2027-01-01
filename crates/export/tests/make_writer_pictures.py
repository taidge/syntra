"""Two drawings in text runs, in different paragraphs and on different pages."""
from io import BytesIO
from pathlib import Path
from struct import pack
from zipfile import ZipFile, ZipInfo
from zlib import adler32, crc32


def bitmap(floating):
    def chunk(tag, data):
        return pack(">I",len(data)) + tag + data + pack(">I", crc32(tag + data))
    # Four color fields inside an asymmetric black crop border.
    x0, y0 = (30, 16) if floating else (20, 8)
    def rgb(x, y):
        u, v = x-x0, y-y0
        if not (0 <= u < 50 and 0 <= v < 56):
            return bytes(3)
        return bytes([(240,40,40),(0,180,60),(0,80,240),(240,200,0)][
            ((u >= 25) + 2*(v >= 28)) ^ int(floating)])
    raw = b"".join(b"\0"+b"".join(rgb(x,y) for x in range(100)) for y in range(80))
    # One stored DEFLATE block for deterministic output across zlib versions.
    data = b"\x78\x01\x01"+pack("<HH",len(raw),65535-len(raw))+raw+pack(">I",adler32(raw))
    return (b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",pack(">IIBBBBB",100,80,8,2,0,0,0))
            +chunk(b"IDAT",data)+chunk(b"IEND",b""))


def drawing(floating, note=None):
    name = "Floating" if floating else "Inline"
    start = """<wp:anchor distL="9525" distT="19050" distR="28575" distB="38100" simplePos="0" relativeHeight="42" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1">
<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>1371600</wp:posOffset></wp:positionH>
<wp:positionV relativeFrom="paragraph"><wp:posOffset>457200</wp:posOffset></wp:positionV>""" if floating else "<wp:inline>"
    tag = "anchor" if floating else "inline"
    wrap = "<wp:wrapNone/>" if floating else ""
    variant = floating or note == "endnote"
    if note:
        name = "End badge" if variant else "Foot badge"
    size = 'cx="381000" cy="304800"' if note else 'cx="952500" cy="1066800"'
    embed = "badge" if note else "img"+name
    link = "" if note else f'<a:hlinkClick r:id="link{name}"/>'
    crop = 'l="30000" t="20000" r="20000" b="10000"' if variant else 'l="20000" t="10000" r="30000" b="20000"'
    return f"""<w:drawing>{start}<wp:extent {size}/>{wrap}
<wp:docPr id="{1+variant}" name="{name}" descr="{name}">{link}</wp:docPr>
<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
<pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr>
<pic:blipFill><a:blip r:embed="{embed}"/><a:srcRect {crop}/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext {size}/></a:xfrm>
<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>
</a:graphicData></a:graphic></wp:{tag}></w:drawing>"""


def build():
    ns = "http://schemas.openxmlformats.org/"
    rel = ns+"officeDocument/2006/relationships"
    rels = f'<Relationships xmlns="{ns}package/2006/relationships">'
    data = BytesIO()
    with ZipFile(data,"w") as z:
        def put(name, body):
            part = ZipInfo(name)
            part.create_system = 0
            z.writestr(part,body)
        put("[Content_Types].xml", f"""<Types xmlns="{ns}package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>""")
        put("_rels/.rels",rels+f'<Relationship Id="main" Type="{rel}/officeDocument" Target="word/document.xml"/></Relationships>')
        put("word/document.xml", f"""<w:document xmlns:w="{ns}wordprocessingml/2006/main" xmlns:r="{rel}"
 xmlns:a="{ns}drawingml/2006/main" xmlns:pic="{ns}drawingml/2006/picture" xmlns:wp="{ns}drawingml/2006/wordprocessingDrawing">
<w:body><w:p><w:r><w:t>LeftText</w:t>{drawing(False)}<w:t>RightText</w:t></w:r></w:p>
<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:r><w:t>AnchorTop</w:t>{drawing(True)}</w:r></w:p>
<w:sectPr><w:pgSz w:w="8640" w:h="7200"/><w:pgMar w:left="720" w:right="720" w:top="720" w:bottom="720" w:header="300" w:footer="300" w:gutter="0"/></w:sectPr>
</w:body></w:document>""")
        for index,name in enumerate(("Inline","Floating")):
            put(f"word/media/{name}.png",bitmap(bool(index)))
            rels += f'<Relationship Id="img{name}" Type="{rel}/image" Target="media/{name}.png"/>'
            rels += f'<Relationship Id="link{name}" Type="{rel}/hyperlink" Target="https://example.org/{name}?a=1&amp;b=2" TargetMode="External"/>'
        put("word/_rels/document.xml.rels",rels+"</Relationships>")
    return data.getvalue()


if __name__ == "__main__":
    (Path(__file__).with_name("fixtures")/"writer-pictures.docx").write_bytes(build())
