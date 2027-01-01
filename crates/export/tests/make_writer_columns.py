"""D03. Independent DOCX with inline column breaks and mirrored floats."""
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo
from make_writer_anchors import base, drawing


def section(cols):
    return ('<w:sectPr><w:type w:val="nextPage"/><w:pgSz w:w="12000" w:h="9600"/>'
            '<w:pgMar w:left="720" w:right="720" w:top="720" w:bottom="720" '
            'w:header="300" w:footer="300" w:gutter="0"/>' + cols + '</w:sectPr>')


def columns(*labels):
    return '<w:p><w:r>' + '<w:br w:type="column"/>'.join(
        f'<w:t>{label}</w:t>' for label in labels) + '</w:r></w:p>'


def build():
    pair = section('<w:cols w:num="2" w:space="480" w:sep="1"/>')
    triple = section('<w:cols w:num="3" w:space="240"/>')
    custom = section('<w:cols w:equalWidth="0"><w:col w:w="3600" w:space="360"/>'
                     '<w:col w:w="6600"/></w:cols>')
    def float_lines(label, i):
        pic = drawing("Square", i)
        if i == 2:
            pic = (pic.replace(">left<", ">right<").replace('wrapText="right"', 'wrapText="left"')
                   .replace('distL="0"', 'distL="76200"'))
        lines = "<w:br/>".join(f"<w:t>{label}{j}</w:t>" for j in range(9))
        return f'<w:p><w:r>{pic}{lines}</w:r></w:p>'
    def end(layout):
        return f'<w:p><w:pPr>{layout}</w:pPr></w:p>'
    body = (columns('West') + float_lines('LeftRow', 1) + columns('', 'East')
            + float_lines('RightRow', 2) + end(pair) + columns('Alpha', 'Bravo', 'Delta')
            + end(triple) + columns('Narrow', 'Wide') + custom)
    data = BytesIO()
    with ZipFile(BytesIO(base.build())) as src, ZipFile(data, "w") as dst:
        for name in src.namelist():
            content = src.read(name)
            if name == "word/document.xml":
                content = content.split(b"<w:body>")[0] + b"<w:body>" + body.encode() + b"</w:body></w:document>"
            part = ZipInfo(name)
            part.create_system = 0
            dst.writestr(part, content)
    return data.getvalue()


if __name__ == "__main__":
    (Path(__file__).with_name("fixtures") / "writer-columns.docx").write_bytes(build())
