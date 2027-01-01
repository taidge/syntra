"""Hand-authored WordprocessingML for the D03 table tests. No Syntra writer."""
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile, ZipInfo


def p(text):
    return ('<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/></w:pPr>'
            f'<w:r><w:t>{text}</w:t></w:r></w:p>')


def cell(body, props=""):
    return f'<w:tc><w:tcPr>{props}</w:tcPr>{body}</w:tc>'


def row(cells, props=""):
    return f'<w:tr><w:trPr>{props}</w:trPr>{cells}</w:tr>'


def document():
    rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    header = row(cell(p("GridHeader"), '<w:gridSpan w:val="4"/>'), '<w:cantSplit/><w:tblHeader/>')
    nested = ('<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="1400"/><w:gridCol w:w="1400"/></w:tblGrid>'
              + row(cell(p("InnerLeft")) + cell('<w:p><w:hyperlink r:id="site"><w:r>'
                    '<w:t>InnerLink</w:t></w:r></w:hyperlink></w:p>')) + '</w:tbl>')
    before = '<w:gridBefore w:val="1"/>'
    after = '<w:gridAfter w:val="1"/>'
    owner = row(cell(p("Owner") + nested + '<w:p/>',
                     '<w:gridSpan w:val="2"/><w:vMerge w:val="restart"/>'
                     '<w:tcMar><w:left w:type="dxa" w:w="0"/></w:tcMar><w:vAlign w:val="center"/>'
                     '<w:tcPrChange w:id="10" w:author="Lee"><w:tcPr><w:gridSpan w:val="3"/></w:tcPr></w:tcPrChange>'),
                before + after + '<w:trPrChange w:id="11" w:author="Lee"><w:trPr>'
                '<w:gridBefore w:val="0"/><w:cantSplit/></w:trPr></w:trPrChange>')
    continuation = row(cell(p("LeftEdge"), '<w:tcMar/>') +
                       cell('<w:p/>', '<w:gridSpan w:val="2"/><w:vMerge/>') +
                       cell(p("RightEdge")), '<w:cantSplit w:val="off"/>')
    whole = '<w:gridSpan w:val="4"/>'
    rows = header + owner + continuation + row(cell(p("EditHere"), '<w:gridSpan w:val="3"/>'), before)
    rows += row(cell(''.join(p(f"Kept{i:02d}") for i in range(12)), whole), '<w:cantSplit/>')
    rows += row(cell(''.join(p(f"Split{i:02d}") for i in range(50)), whole))
    grid = ''.join(f'<w:gridCol w:w="{w}"/>' for w in [1800, 1600, 1600, 1800])
    return f'''<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{rel}">
<w:body><w:tbl><w:tblPr><w:tblW w:type="dxa" w:w="6800"/><w:tblLayout w:type="fixed"/>
<w:tblCellMar><w:top w:w="60" w:type="dxa"/><w:left w:w="140" w:type="dxa"/>
<w:bottom w:w="80" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tblCellMar>
</w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>
<w:sectPr><w:pgSz w:w="8400" w:h="7200"/><w:pgMar w:left="720" w:right="720" w:top="720" w:bottom="720" w:header="300" w:footer="300" w:gutter="0"/></w:sectPr>
</w:body></w:document>'''


def build():
    def part(name):
        entry = ZipInfo(name)
        entry.create_system = 0
        return entry

    data = BytesIO()
    with ZipFile(data, "w") as z:
        z.writestr(part("[Content_Types].xml"), '''<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>''')
        z.writestr(part("_rels/.rels"), '''<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="main" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>''')
        z.writestr(part("word/document.xml"), document())
        z.writestr(part("word/_rels/document.xml.rels"), '''<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="site" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/grid?a=1&amp;b=2" TargetMode="External"/>
</Relationships>''')
    return data.getvalue()


if __name__ == "__main__":
    (Path(__file__).with_name("fixtures") / "writer-grid.docx").write_bytes(build())
