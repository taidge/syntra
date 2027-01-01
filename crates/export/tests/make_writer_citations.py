"""D02. Definitions are deliberately out of reading order and use nonstandard paths."""
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo

from make_writer_pictures import bitmap, drawing

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG = "http://schemas.openxmlformats.org/package/2006/relationships"
TYPE = "application/vnd.openxmlformats-officedocument.wordprocessingml."


def build():
    body = f"""<w:document xmlns:w="{W}"><w:body>
      <w:p><w:r><w:t>Heading</w:t></w:r></w:p>
      <w:p><w:r><w:t>EditHere</w:t><w:footnoteReference w:id="9"/><w:t>After</w:t></w:r></w:p>
      <w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid>
        <w:tr><w:tc><w:p><w:r><w:t>Cell</w:t><w:endnoteReference w:id="9"/>
          <w:t>Middle</w:t><w:footnoteReference w:id="3"/><w:t>Tail</w:t></w:r></w:p></w:tc></w:tr>
      </w:tbl>
      <w:p><w:r><w:t>Closing</w:t></w:r></w:p>
      <w:sectPr>
        <w:footnotePr><w:numFmt w:val="upperRoman"/><w:numStart w:val="4"/><w:numRestart w:val="eachSect"/></w:footnotePr>
        <w:endnotePr><w:numFmt w:val="upperLetter"/><w:numStart w:val="2"/><w:numRestart w:val="continuous"/></w:endnotePr>
      </w:sectPr>
    </w:body></w:document>"""
    return package(body, {"footnote": [(3, "SecondNote"), (9, "FirstNote")], "endnote": [(9, "LastNote")]}, pictures=True)


def package(body, entries, pictures=False, *, body_badge=False, blocks=None):
    types = f"""<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
      <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
      <Override PartName="/word/document.xml" ContentType="{TYPE}document.main+xml"/>"""
    if pictures or body_badge:
        types += '<Default Extension="png" ContentType="image/png"/>'
    links = f'<Relationships xmlns="{PKG}">'
    data = BytesIO()
    with ZipFile(data, "w") as z:
        def put(path, content):
            part = ZipInfo(path)
            part.create_system = 0
            z.writestr(part, content)
        put("_rels/.rels", f'<Relationships xmlns="{PKG}"><Relationship Id="doc" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>')
        put("word/document.xml", body)
        if body_badge:
            links += f'<Relationship Id="badge" Type="{R}/image" Target="media/badge.png"/>'
            put("word/media/badge.png", bitmap(False))
        for tag, notes in entries.items():
            path = f"notes/{tag}-entries.xml"
            types += f'<Override PartName="/word/{path}" ContentType="{TYPE}{tag}s+xml"/>'
            links += f'<Relationship Id="{tag}" Type="{R}/{tag}s" Target="{path}"/>'
            content = f'<w:{tag}s xmlns:w="{W}" xmlns:r="{R}"><w:{tag} w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:{tag}>'
            for index, text in notes:
                if pictures and index == 9:
                    prefix = ""
                    if tag == "footnote":
                        prefix = ('<w:r><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:b/>'
                                  '<w:color w:val="1A5276"/><w:sz w:val="26"/><w:shd w:val="clear" w:fill="FFE499"/>'
                                  '</w:rPr><w:t>First</w:t></w:r>')
                        text = "Note"
                    runs = (prefix + '<w:hyperlink r:id="noteLink"><w:r><w:rPr><w:i/><w:u w:val="single"/>'
                            f'</w:rPr><w:t>{text}</w:t></w:r></w:hyperlink>')
                    ns = "http://schemas.openxmlformats.org/drawingml/2006/"
                    runs += (f'<w:r xmlns:wp="{ns}wordprocessingDrawing" xmlns:a="{ns}main" '
                             f'xmlns:pic="{ns}picture">{drawing(False, tag)}</w:r>')
                else:
                    paragraphs = [text] if isinstance(text, str) else text
                    runs = '</w:p><w:p>'.join(f'<w:r><w:t>{p}</w:t></w:r>' for p in paragraphs)
                content += f'<w:{tag} w:id="{index}"><w:p><w:r><w:{tag}Ref/></w:r>{runs}</w:p>{(blocks or {}).get(index, "")}</w:{tag}>'
            if pictures and any(index == 9 for index, _ in notes):
                image = f'<Relationship Id="badge" Type="{R}/image" Target="../media/{tag}.png"/>'
                put(f"word/media/{tag}.png", bitmap(tag == "endnote"))
                put(f"word/notes/_rels/{tag}-entries.xml.rels",
                    f'<Relationships xmlns="{PKG}"><Relationship Id="noteLink" Type="{R}/hyperlink" '
                    f'Target="https://example.org/{tag}" TargetMode="External"/>{image}</Relationships>')
            put("word/" + path, content + f"</w:{tag}s>")
        put("word/_rels/document.xml.rels", links + "</Relationships>")
        put("[Content_Types].xml", types + "</Types>")
    return data.getvalue()


if __name__ == "__main__":
    Path(__file__).with_name("fixtures").joinpath("writer-citations.docx").write_bytes(build())
