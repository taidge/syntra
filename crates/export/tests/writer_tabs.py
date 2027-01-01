"""Independent Writer body-tab fixture, package checks and rendered anchors."""
from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile, ZipInfo

NS = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
W = "{"+NS+"}"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
STOPS = [
    [(96, "left", "dot"), (186, "center", "hyphen"), (282, "right", "underscore"), (393, "decimal", "heavy")],
    [(96, "start", "dot"), (186, "center", "hyphen"), (282, "end", "underscore"), (393, "decimal", "heavy")],
    [(72, "clear", None), (156, "start", "middleDot"), (312, "decimal", None)],
    [(105, "right", None), (216, "left", None), (340, "decimal", None)],
    [],
    [(189, "center", "dot"), (360, "end", None)],
    *[[(180, "decimal", None)] for _ in range(5)],
    [(90, "start", None), (180, "decimal", None)],
    [(360, "start", None), (456, "end", None)],
]
TEXT = ["A\tOne\tMid\tEnd\t12.75", "B\tOne\tMid\tEnd\t12.75", "C\tABC\t42kg",
        "D\tEdge\tNext\t45.3", "E\tGo\tLast", "F\tFirst\tDone\nG\tAgain\tDone",
        "14.75", "123456.75", "42kg", "465.75", "\t76.03", "93.5",
        "W"*34+" "+"W"*22+"\tLast"]
BODY = 6
RTL = (1, 3, 9)


def source():
    rows = []
    for i, stops in enumerate(STOPS):
        tabs = "".join(f'<w:tab w:val="{kind}" w:pos="{pt*20}"' +
                       (f' w:leader="{leader}"' if leader else "") + "/>" for pt, kind, leader in stops)
        props = f"<w:tabs>{tabs}</w:tabs>" if tabs else ""
        if i in RTL:
            props += "<w:bidi/>"
        props += '<w:spacing w:after="300"/>'
        if i in (0, 1):
            props += '<w:ind w:start="360" w:firstLine="180"/>'
        # Split the first decimal across styles, keeping the other tabs inside runs.
        runs = ""
        for j, chunk in enumerate([TEXT[i][:-3], ".75"] if i in (0, 1, 6, 9) else [TEXT[i]]):
            bold = "<w:b/>" if j else ""
            text = chunk.replace("\t", "</w:t><w:tab/><w:t>").replace("\n", "</w:t><w:br/><w:t>")
            runs += (f'<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/>{bold}'
                     f'<w:sz w:val="24"/></w:rPr><w:t>{text}</w:t></w:r>')
        rows.append(f"<w:p><w:pPr>{props}</w:pPr>{runs}</w:p>")
    # Zero cell margins give each row the same reference edges as the body.
    cells = "".join('<w:tr><w:tc><w:tcPr><w:tcW w:w="10080" w:type="dxa"/>'
                    '<w:tcMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tcMar>'
                    '</w:tcPr>'+p+'</w:tc></w:tr>' for p in rows[BODY:])
    rows[BODY:] = ['<w:tbl><w:tblPr><w:tblW w:w="10080" w:type="dxa"/>'
                   '<w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="10080"/></w:tblGrid>'
                   +cells+'</w:tbl>']
    return package(rows)


def package(rows, *, styles=""):
    types = "application/vnd.openxmlformats-officedocument.wordprocessingml."
    rels = "http://schemas.openxmlformats.org/package/2006/relationships"
    parts = {
        "[Content_Types].xml": f'''<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
        <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
        <Default Extension="xml" ContentType="application/xml"/>
        <Override PartName="/word/document.xml" ContentType="{types}document.main+xml"/>
        <Override PartName="/word/settings.xml" ContentType="{types}settings+xml"/></Types>''',
        "_rels/.rels": f'<Relationships xmlns="{rels}"><Relationship Id="main" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>',
        "word/_rels/document.xml.rels": f'<Relationships xmlns="{rels}"><Relationship Id="settings" Type="{REL}/settings" Target="settings.xml"/></Relationships>',
        "word/settings.xml": f'<w:settings xmlns:w="{NS}"><w:defaultTabStop w:val="600"/></w:settings>',
        "word/document.xml": f'''<w:document xmlns:w="{NS}"><w:body>{"".join(rows)}
        <w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:left="1080" w:right="1080" w:top="1080" w:bottom="1080" w:header="360" w:footer="360" w:gutter="0"/></w:sectPr></w:body></w:document>''',
    }
    if styles:
        parts["word/styles.xml"] = f'<w:styles xmlns:w="{NS}">{styles}</w:styles>'
        parts["[Content_Types].xml"] = parts["[Content_Types].xml"].replace(
            "</Types>", f'<Override PartName="/word/styles.xml" ContentType="{types}styles+xml"/></Types>')
        path = "word/_rels/document.xml.rels"
        parts[path] = parts[path].replace(
            "</Relationships>", f'<Relationship Id="styles" Type="{REL}/styles" Target="styles.xml"/></Relationships>')
    result = BytesIO()
    with ZipFile(result, "w") as package:
        for path, xml in parts.items():
            entry = ZipInfo(path)
            entry.create_system = 0
            package.writestr(entry, xml)
    return result.getvalue()


def check(data, edited=False):
    with ZipFile(BytesIO(data)) as z:
        assert ET.fromstring(z.read("word/settings.xml")).find(W+"defaultTabStop").get(W+"val") == "600"
        root = ET.fromstring(z.read("word/document.xml"))
    rows = root.findall(f"{W}body/{W}p")
    assert len(rows) == BODY
    rows.extend(root.findall(f"{W}body/{W}tbl/{W}tr/{W}tc/{W}p"))
    for i, (p, stops, text) in enumerate(zip(rows, STOPS, TEXT, strict=True)):
        props = p.find(W+"pPr")
        actual = [(int(t.get(W+"pos"))/20, t.get(W+"val"), t.get(W+"leader"))
                  for t in props.findall(f"{W}tabs/{W}tab")]
        assert actual == stops, (i, actual)
        assert (props.find(W+"bidi") is not None) == (i in RTL)
        values = {W+"tab":"\t", W+"br":"\n"}
        body = "".join((n.text or "") if n.tag == W+"t" else values.get(n.tag, "")
                       for run in p.iter(W+"r") for n in run)
        assert body == (text.replace("ABC", "ABCDEF") if edited else text), (i, body)


if __name__ == "__main__":
    data = source()
    check(data)
    Path(__file__).with_name("fixtures").joinpath("writer-body-tabs.docx").write_bytes(data)
