"""Generate and inspect vertical tab stops without the Writer model."""
from io import BytesIO
from xml.etree import ElementTree as ET
from zipfile import ZipFile
from writer_tabs import W, package

MODES = ("tbRl", "btLr", "tbLrV", "tbRlV")
TEXT = ["A\tOne\t12.50", "B\tTwo\t34.50", "C\tSix\t56.50", "78.50", "90.50"]


def source():
    def paragraph(text, section=""):
        explicit = '<w:tab w:val="left" w:pos="1920" w:leader="dot"/>' if "\t" in text else ""
        runs = text[:-3].replace("\t", "</w:t><w:tab/><w:t>")
        return (f'<w:p><w:pPr><w:tabs>{explicit}<w:tab w:val="decimal" w:pos="4320"/></w:tabs>'
                '<w:spacing w:before="0" w:after="0"/><w:ind w:start="240"/>'
                f'{section}</w:pPr><w:r><w:t>{runs}</w:t></w:r>'
                f'<w:r><w:rPr><w:b/></w:rPr><w:t>{text[-3:]}</w:t></w:r></w:p>')

    section = ('<w:sectPr><w:pgSz w:w="12240" w:h="15840"/>'
               '<w:pgMar w:left="1080" w:right="1080" w:top="1080" w:bottom="1080" '
               'w:header="360" w:footer="360" w:gutter="0"/><w:textDirection w:val="tbRl"/></w:sectPr>')
    cells = "".join(f'<w:tc><w:tcPr><w:tcW w:w="2520" w:type="dxa"/><w:textDirection w:val="{mode}"/>'
                    f'</w:tcPr>{paragraph(text)}</w:tc>' for mode, text in zip(MODES, TEXT[1:], strict=True))
    table = ('<w:tbl><w:tblPr><w:tblW w:w="10080" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
             '<w:tblGrid>' + '<w:gridCol w:w="2520"/>' * 4 + '</w:tblGrid>'
             '<w:tr><w:trPr><w:trHeight w:val="7200" w:hRule="exact"/></w:trPr>'
             + cells + '</w:tr></w:tbl>')
    return package([paragraph(TEXT[0], section), table])


def check(data, edited=True):
    with ZipFile(BytesIO(data)) as archive:
        body = ET.fromstring(archive.read("word/document.xml")).find(W+"body")
    def val(node):
        return node.get(W+"val")
    assert val(body.find(f"{W}p/{W}pPr/{W}sectPr/{W}textDirection")) == "tbRl"
    assert body.find(f"{W}sectPr/{W}textDirection") is None
    row = body.find(f"{W}tbl/{W}tr")
    height = row.find(f"{W}trPr/{W}trHeight")
    assert (val(height), height.get(W+"hRule")) == ("7200", "exact")
    if edited:
        margins = body.find(f"{W}tbl/{W}tblPr/{W}tblCellMar")
        assert [(n.tag, n.get(W+"w")) for n in margins] == [
            (W+"top", "0"), (W+"left", "108"), (W+"bottom", "0"), (W+"right", "108")]
        for props in row.findall(f"{W}tc/{W}tcPr"):
            tags = [e.tag for e in props]
            assert W+"tcMar" not in tags and tags.index(W+"textDirection") < tags.index(W+"vAlign")
    assert tuple(map(val, row.findall(f"{W}tc/{W}tcPr/{W}textDirection"))) == MODES
    for p, expected in zip([body.find(W+"p"), *row.findall(f"{W}tc/{W}p")], TEXT, strict=True):
        props = p.find(W+"pPr")
        stops = [(val(t), t.get(W+"pos"), t.get(W+"leader")) for t in props.find(W+"tabs")]
        assert stops == ([("left","1920","dot")] if "\t" in expected else []) + [("decimal","4320",None)]
        text = "".join("\t" if t.tag == W+"tab" else t.text or "" for r in p.findall(W+"r") for t in r)
        assert text == (expected.replace("One","OneMore") if edited else expected), text
