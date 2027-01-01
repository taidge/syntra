"""Independent D03 oracles for physical DOCX cells and the rendered page breaks."""
from io import BytesIO
from pathlib import Path
import re
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

SOURCE = Path(__file__).with_name("fixtures") / "writer-grid.docx"
W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
KEPT = [f"Kept{i:02d}" for i in range(12)]
SPLIT = [f"Split{i:02d}" for i in range(50)]


def value(node, path, default=0):
    field = node.find(path)
    return default if field is None else int(field.get(W+"val"))


def enabled(row, name):
    field = row.find(W+"trPr/"+W+name)
    return field is not None and field.get(W+"val") not in ("0", "false", "off")


def check_docx(data, edited):
    with ZipFile(BytesIO(data)) as archive:
        doc = ET.fromstring(archive.read("word/document.xml"))
        links = ET.fromstring(archive.read("word/_rels/document.xml.rels"))
    table, = doc.findall(W+"body/"+W+"tbl")
    assert [int(e.get(W+"w")) for e in table.findall(W+"tblGrid/"+W+"gridCol")] == [1800, 1600, 1600, 1800]
    rows = table.findall(W+"tr")
    assert [i for i, row in enumerate(rows) if enabled(row, "tblHeader")] == [0]
    assert [i for i, row in enumerate(rows) if enabled(row, "cantSplit")] == [0, 4]
    physical = []
    for row in rows:
        col = value(row, W+"trPr/"+W+"gridBefore")
        cells = []
        for cell in row.findall(W+"tc"):
            assert cell[-1].tag == W+"p"
            width = value(cell, W+"tcPr/"+W+"gridSpan", 1)
            merge = cell.find(W+"tcPr/"+W+"vMerge")
            texts = ["".join(t.text or "" for t in p.iter(W+"t")) for p in cell.iter(W+"p")]
            cells.append((col, width, None if merge is None else merge.get(W+"val", "continue"), list(filter(bool, texts))))
            col += width
        assert col + value(row, W+"trPr/"+W+"gridAfter") == 4
        physical.append(cells)
    assert physical == [
        [(0, 4, None, ["GridHeader"])],
        [(1, 2, "restart", ["Owner", "InnerLeft", "InnerLink"])],
        [(0, 1, None, ["LeftEdge"]), (1, 2, "continue", []), (3, 1, None, ["RightEdge"])],
        [(1, 3, None, ["EditHere!" if edited else "EditHere"])],
        [(0, 4, None, KEPT)], [(0, 4, None, SPLIT)],
    ]
    owner = rows[1].find(W+"tc")
    assert owner.find(W+"tcPr/"+W+"vAlign").get(W+"val") == "center"
    margins = owner.find(W+"tcPr/"+W+"tcMar")
    assert margins.find(W+"left").get(W+"w") == "0"
    if edited:
        continuation = rows[2].findall(W+"tc")[1].find(W+"tcPr/"+W+"tcMar")
        for side, expected in (("top",60), ("right",100), ("bottom",80), ("left",0)):
            assert int(margins.find(W+side).get(W+"w")) == expected
            assert int(continuation.find(W+side).get(W+"w")) == expected
    inner = owner.find(W+"tbl/"+W+"tr").findall(W+"tc")
    assert len(inner) == 2
    hyperlink, = inner[1].iter(W+"hyperlink")
    rel, = [r for r in links if r.get("Id") == hyperlink.get(R+"id")]
    assert rel.get("Type") == R[1:-1]+"/hyperlink" and rel.get("TargetMode") == "External"
    assert rel.get("Target") == "https://example.org/grid?a=1&b=2"


def check_pdf(data, edited=True):
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        pages = [page.get_text("words") for page in doc]
        links = [(page.number, link) for page in doc for link in page.get_links()]
        assert len(links) == 1
        page, link = links[0]
        assert link.get("uri") == "https://example.org/grid?a=1&b=2"
        labels = doc[page].search_for("InnerLink")
        assert len(labels) == 1 and labels[0].get_area() > 0
        coverage = (labels[0] & link["from"]).get_area() / labels[0].get_area()
        assert coverage >= 0.85, coverage
    assert len(pages) >= 3
    locations = {}
    for i, words in enumerate(pages):
        assert [w[4] for w in words].count("GridHeader") == 1, (i, words[:4])
        for x, y, right, bottom, text, *_ in words:
            if text != "GridHeader":
                assert text not in locations, text
                locations[text] = (i, x, y, right, bottom)
    edit = "EditHere!" if edited else "EditHere"
    assert set(locations) == {"Owner","InnerLeft","InnerLink","LeftEdge","RightEdge",edit,*KEPT,*SPLIT}, locations
    assert locations["LeftEdge"][3] < locations["InnerLeft"][1] < locations["InnerLink"][1] < locations["RightEdge"][1]
    assert locations["LeftEdge"][3] < locations[edit][1]
    assert len({locations[name][0] for name in KEPT}) == 1
    assert len({locations[name][0] for name in SPLIT}) >= 2
    ordered = sorted((name for name in locations if re.fullmatch(r"(?:Kept|Split)\d\d", name)),
                     key=lambda name: (locations[name][0], locations[name][2]))
    assert ordered == KEPT + SPLIT
    return dict(pages=len(pages), link_coverage=coverage, kept_page=locations["Kept00"][0]+1,
                split_pages=sorted({locations[name][0]+1 for name in SPLIT}))


def verify(files):
    assert files[SOURCE.name] == SOURCE.read_bytes()
    check_docx(files[SOURCE.name], False)
    check_docx(files["grid-edited.docx"], True)
    return check_pdf(files["grid-reopened.pdf"])
