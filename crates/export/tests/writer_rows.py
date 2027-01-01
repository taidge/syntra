"""Independent fixed-height and minimum-height DOCX table rows."""
from io import BytesIO
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from writer_tabs import W, package

CLIPPED = {"Hidden", "Buried", "V6", "OffGrid"}
ROWS = [
    (("Keep", "Shown", "Edge", "Hidden", "Buried"), ("Center",), ("V1", "V2", "V3", "V4", "V5", "V6")),
    (("Grow", "Next", "Third", "Fourth", "Reach"), ("Tail",), ("Side",)),
    (("Merge", "M2", "M3", "M4", "M5", "OffGrid"), ("RowThree",), ("Right",)),
    ((), ("RowFour",), ("End",)),
]


def source():
    def paragraph(word):
        color = '<w:color w:val="FF0000"/>' if word in CLIPPED else ""
        return ('<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/></w:pPr>'
                f'<w:r><w:rPr>{color}<w:sz w:val="20"/></w:rPr><w:t>{word}</w:t></w:r></w:p>')

    widths = [5400, 3600, 1080]
    rows = []
    for i, row in enumerate(ROWS):
        rule = "atLeast" if i == 1 else "exact"
        cells = []
        for j, words in enumerate(row):
            props = f'<w:tcW w:w="{widths[j]}" w:type="dxa"/>'
            if j == 0 and i >= 2:
                props += '<w:vMerge w:val="restart"/>' if i == 2 else '<w:vMerge/>'
            if (i, j) == (0, 0):
                props += '<w:tcMar><w:top w:w="40" w:type="dxa"/></w:tcMar>'
            if (i, j) == (0, 2):
                props += '<w:textDirection w:val="tbRl"/>'
            if j == 1:
                props += '<w:vAlign w:val="center"/>' if i == 0 else '<w:vAlign w:val="bottom"/>'
            content = "".join(map(paragraph, words)) or "<w:p/>"
            cells.append(f"<w:tc><w:tcPr>{props}</w:tcPr>{content}</w:tc>")
        rows.append(f'<w:tr><w:trPr><w:trHeight w:val="720" w:hRule="{rule}"/></w:trPr>'
                    + "".join(cells) + "</w:tr>")
    grid = "".join(f'<w:gridCol w:w="{width}"/>' for width in widths)
    return package(['<w:tbl><w:tblPr><w:tblW w:w="10080" w:type="dxa"/>'
                    f'<w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>'
                    + "".join(rows) + "</w:tbl>"])


def check(data, edited=True):
    with ZipFile(BytesIO(data)) as archive:
        body = ET.fromstring(archive.read("word/document.xml")).find(W+"body")
    red = [t.text for r in body.iter(W+"r")
           if r.find(f"{W}rPr/{W}color[@{W}val='FF0000']") is not None for t in r.iter(W+"t")]
    assert len(red) == len(CLIPPED) and set(red) == CLIPPED
    for i, (row, expected) in enumerate(zip(body.findall(f"{W}tbl/{W}tr"), ROWS, strict=True)):
        height = row.find(f"{W}trPr/{W}trHeight")
        assert height.get(W+"val") == "720"
        assert height.get(W+"hRule") == ("atLeast" if i == 1 else "exact")
        for j, (cell, words) in enumerate(zip(row.findall(W+"tc"), expected, strict=True)):
            props = cell.find(W+"tcPr")
            if j == 0 and i >= 2:
                assert props.find(W+"vMerge").get(W+"val", "continue") == ("restart" if i == 2 else "continue")
            if (i, j) == (0, 2):
                assert props.find(W+"textDirection").get(W+"val") == "tbRl"
            if (i, j) == (0, 0):
                assert props.find(f"{W}tcMar/{W}top").get(W+"w") == "40"
            actual = ["".join(t.text or "" for t in p.iter(W+"t")) for p in cell.findall(W+"p")]
            assert actual == [w.replace("Keep", "KeepEdit") if edited else w for w in words] or (
                not words and actual == [""]), actual
