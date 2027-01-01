"""Hand-authored D01 four-level lists. Build independently of Syntra."""
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo

NUMBERING = """<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:abstractNum w:abstractNumId="9">
        <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
        <w:lvl w:ilvl="1"><w:start w:val="3"/><w:numFmt w:val="decimal"/><w:lvlRestart w:val="0"/><w:lvlText w:val="%1.%2"/></w:lvl>
        <w:lvl w:ilvl="2"><w:start w:val="2"/><w:numFmt w:val="decimal"/><w:lvlRestart w:val="1"/><w:lvlText w:val="&lt;%3&gt;"/></w:lvl>
        <w:lvl w:ilvl="3"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="(%4)"/></w:lvl>
      </w:abstractNum>
      <w:num w:numId="2"><w:abstractNumId w:val="9"/><w:lvlOverride w:ilvl="2"><w:startOverride w:val="8"/></w:lvlOverride></w:num>
      <w:num w:numId="7"><w:abstractNumId w:val="9"/></w:num>
    </w:numbering>"""
SPACING = (
    '<w:spacing w:line="360" w:lineRule="auto"/>',
    '<w:spacing w:line="400" w:lineRule="exact"/>',
    '<w:spacing w:line="340" w:lineRule="atLeast"/>',
    '<w:snapToGrid w:val="0"/><w:spacing w:line="240" w:lineRule="auto"/>',
)
ORDER = ((2, 0), (2, 1), (2, 2), (2, 3), (2, 3), (2, 1), (2, 2), (2, 3),
         (7, 0), (7, 1), (7, 2), (2, 2), (2, 0), (2, 1), (2, 2), (2, 3), (7, 2))


def document(*, mixed=False):
    body = []
    stops = {9: (60, 180, 960), 10: (80, 220, 420, 870, 1200),
             11: (120, 280, 520), 16: (380, 520, 640)}
    for index, (series, level) in enumerate(ORDER):
        spacing = SPACING[index % 4]
        if mixed and index in stops:
            tabs = ''.join(f'<w:tab w:val="num" w:pos="{p}"/>' for p in stops[index])
            spacing = f'<w:tabs>{tabs}</w:tabs>' + ('<w:bidi/>' if index == 9 else '') + spacing
            if index == 16:
                spacing += '<w:ind w:left="540" w:hanging="240"/>'
        if mixed and index == 13:
            spacing = ('<w:tabs><w:tab w:val="clear" w:pos="1080"/>'
                       '<w:tab w:val="num" w:pos="1440"/></w:tabs>' + spacing)
        body.append(f'<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{series}"/></w:numPr>{spacing}</w:pPr><w:r><w:t>item{index}</w:t></w:r></w:p>')
    return f"""<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{''.join(body)}<w:sectPr><w:docGrid w:type="lines" w:linePitch="320"/></w:sectPr></w:body></w:document>"""


def mixed():
    numbering = (NUMBERING.replace('w:val="decimal"', 'w:val="upperRoman"', 1)
                 .replace('<w:lvlText w:val="%1."/>', '<w:suff w:val="space"/><w:lvlText w:val="%1."/>')
                 .replace('w:val="decimal"', 'w:val="lowerLetter"', 1)
                 .replace('<w:lvlText w:val="&lt;%3&gt;"/>', '<w:isLgl/><w:lvlText w:val="%1.%2.%3"/>')
                 .replace('<w:numFmt w:val="decimal"/><w:lvlText w:val="(%4)"/>',
                          '<w:numFmt w:val="bullet"/><w:suff w:val="nothing"/><w:lvlText w:val="•"/>')
                 .replace('<w:lvlOverride w:ilvl="2">', """<w:lvlOverride w:ilvl="1">
                    <w:startOverride w:val="5"/><w:lvl w:ilvl="1">
                    <w:start w:val="99"/><w:numFmt w:val="upperLetter"/><w:lvlRestart w:val="1"/>
                    <w:suff w:val="tab"/><w:lvlText w:val="%1-%2"/>
                    <w:pPr><w:tabs><w:tab w:val="num" w:pos="1080"/></w:tabs><w:ind w:left="720" w:hanging="360"/></w:pPr>
                    <w:rPr><w:rFonts w:ascii="Arial"/><w:b/><w:i/><w:sz w:val="24"/><w:lang w:val="en-US"/></w:rPr>
                    </w:lvl></w:lvlOverride><w:lvlOverride w:ilvl="2">"""))
    body = document(mixed=True)
    for i, kind in [(1, "del"), (4, "ins")]:
        before = f'</w:pPr><w:r><w:t>item{i}</w:t>'
        mark = f'<w:rPr><w:{kind} w:id="{i}" w:author="Reviewer"/></w:rPr>'
        body = body.replace(before, mark + before)
    return build(body, numbering)


def build(body=None, numbering=NUMBERING):
    data = BytesIO()
    with ZipFile(data, "w") as package:
        def write(name, text):
            entry = ZipInfo(name)
            entry.create_system = 0
            package.writestr(entry, text)

        write("[Content_Types].xml", """<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>
</Types>""")
        write("_rels/.rels", """<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="main" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>""")
        write("word/document.xml", body or document())
        write("word/numbering.xml", numbering)
        write("word/_rels/document.xml.rels", """<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="num" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>
</Relationships>""")
    return data.getvalue()


if __name__ == "__main__":
    root = Path(__file__).with_name("fixtures")
    (root / "writer-numbering.docx").write_bytes(build())
    (root / "writer-list-overrides.docx").write_bytes(mixed())
