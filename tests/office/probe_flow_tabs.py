"""Check tab stops after automatic column and square-wrap line breaks in DOCX."""
from io import BytesIO
from pathlib import Path
import sys
from zipfile import ZipFile, ZipInfo

from lxml import etree as ET
import pymupdf

import body_tabs
import print_probes

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
import writer_anchors
import writer_tabs

CASES = ("columns", "square", "body-tabs")


def fixture(name):
    if name == "body-tabs":
        return writer_tabs.source()
    columns = name == "columns"
    base = BytesIO(writer_tabs.source()) if columns else writer_anchors.SOURCE
    with ZipFile(base) as package:
        parts = {p: package.read(p) for p in package.namelist() if p != "word/media/Inline.png"}
    document = "word/document.xml"
    if columns:
        before, after = "<w:t>Intro</w:t><w:br/>", "<w:br/><w:t>Bottom</w:t>"
        cols = '<w:cols w:num="2" w:space="480"/>'
    else:
        root = ET.fromstring(parts[document])
        drawing, = root.xpath("//*[local-name()='drawing'][.//*[local-name()='wrapSquare']]")
        before, after, cols = ET.tostring(drawing, encoding="unicode", with_tail=False), "", ""
        rels = "word/_rels/document.xml.rels"
        links = ET.fromstring(parts[rels])
        for link in list(links):
            if link.get("Id").endswith("Inline"):
                links.remove(link)
        parts[rels] = ET.tostring(links)
    # Both text areas are 240pt wide. The leading word fits but Next must wrap.
    lead = "W" * (22 if columns else 14)
    parts[document] = f"""<w:document xmlns:w="{writer_tabs.NS}"><w:body>
      <w:p><w:pPr><w:tabs><w:tab w:val="start" w:pos="1800"/>
      <w:tab w:val="start" w:pos="3240"/><w:tab w:val="end" w:pos="4200"/></w:tabs>
      <w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/></w:pPr>
      <w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="22"/></w:rPr>
      {before}<w:t>{lead} Next</w:t><w:tab/><w:t>Last</w:t><w:tab/><w:t>End</w:t>{after}</w:r></w:p>
      <w:sectPr><w:pgSz w:w="{12240 if columns else 6960}" w:h="{3000 if columns else 15840}"/>
      <w:pgMar w:left="1080" w:right="1080" w:top="1080" w:bottom="1080"
      w:header="360" w:footer="360" w:gutter="0"/>{cols}</w:sectPr></w:body></w:document>"""
    data = BytesIO()
    with ZipFile(data, "w") as package:
        for path, part in parts.items():
            entry = ZipInfo(path)
            entry.create_system = 0
            package.writestr(entry, part)
    return data.getvalue()


def check_package(path):
    if path.stem == "body-tabs":
        writer_tabs.check(path.read_bytes())
        return
    w = writer_tabs.W
    with ZipFile(path) as package:
        root = ET.fromstring(package.read("word/document.xml"))
    tabs = root.findall(f".//{w}tabs/{w}tab")
    assert [(t.get(w+"val"), t.get(w+"pos")) for t in tabs] == [
        ("start", "1800"), ("start", "3240"), ("end", "4200")]
    assert len(root.findall(f".//{w}r/{w}tab")) == 2
    if path.stem == "columns":
        cols = root.find(f".//{w}cols")
        assert cols.get(w+"num") == "2" and cols.get(w+"space") == "480"
        breaks = root.findall(f".//{w}br")
        assert len(breaks) == 2 and all(b.get(w+"type") is None for b in breaks)
    else:
        assert not root.findall(f".//{w}br")
        assert len(root.findall(".//{*}wrapSquare")) == 1


def measure(name, path, *, native=False):
    if name == "body-tabs":
        return body_tabs.measure(path.read_bytes(), False)
    columns = name == "columns"
    with pymupdf.open(path) as doc:
        assert len(doc) == 1
        page = doc[0]

        def word(text):
            rect, = page.search_for(text)
            return rect

        lead = word("W" * (22 if columns else 14))
        first, last, end = map(word, ("Next", "Last", "End"))
        assert max(abs(r.y0-first.y0) for r in (last, end)) < .6
        if columns:
            intro, bottom = word("Intro"), word("Bottom")
            assert abs(intro.y0-first.y0) < .6 and abs(lead.y0-bottom.y0) < .6
            assert abs(lead.y0-intro.y0-18) < .6
            coords = [intro.x0, lead.x0, first.x0, last.x0, end.x0, bottom.x0]
            expected = [54, 54, 318, 408, 480, 318]
        else:
            image, = page.get_image_info()
            assert image["bbox"][1] < lead.y0 < first.y1 < image["bbox"][3]
            assert abs(first.y0-lead.y0-18) < .6
            # 75pt image plus 6pt padding consumes the 90pt stop after Next.
            coords = [lead.x0, first.x0, last.x0, end.x1]
            expected = [135, 135, 216, 264]
        assert all(abs(x-y) < .6 for x, y in zip(coords, expected, strict=True)), (path, coords, expected)
        return dict(anchors_pt=[round(v, 3) for v in coords])


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure, skip_native={"body-tabs"})
