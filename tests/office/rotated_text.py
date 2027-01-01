"""DOCX horizontal East Asian rotation in sections and table cells."""
from copy import deepcopy
from io import BytesIO
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from browser_inputs import FIXTURES

sys.path.insert(0, str(FIXTURES.parent))
from writer_tabs import W, package

TEXT = ("A文中B12", "C日あカD", "E漢F", "G文H", "I人J", "K字L", "M字N")
ROTATED = (True, True, False, True, False, True, False)


def source():
    def paragraph(i, end=""):
        return (f'<w:p><w:pPr><w:spacing w:after="180"/>{end}</w:pPr>'
                f'<w:r><w:rPr><w:sz w:val="32"/></w:rPr><w:t>{TEXT[i]}</w:t></w:r></w:p>')

    def row(start, fixed):
        cells = ""
        for i in (start, start+1):
            # A1 overrides the first-row rule. B1 uses that rule. A2 uses
            # the parent table style. B2 explicitly cancels the parent.
            mode = {1:"lrTbV", 4:"lrTb"}.get(i)
            direction = f'<w:textDirection w:val="{mode}"/>' if mode else ""
            cells += (f'<w:tc><w:tcPr><w:tcW w:w="5040" w:type="dxa"/>{direction}</w:tcPr>'
                      f'{paragraph(i)}</w:tc>')
        height = '<w:trPr><w:trHeight w:val="1200" w:hRule="exact"/></w:trPr>' if fixed else ""
        return f'<w:tr>{height}{cells}</w:tr>'

    styles = ('<w:style w:type="table" w:styleId="Base"><w:name w:val="Base"/>'
              '<w:tcPr><w:textDirection w:val="lrTbV"/></w:tcPr></w:style>'
              '<w:style w:type="table" w:styleId="Mixed"><w:name w:val="Mixed"/><w:basedOn w:val="Base"/>'
              '<w:tblStylePr w:type="firstRow"><w:tcPr><w:textDirection w:val="lrTb"/>'
              '</w:tcPr></w:tblStylePr></w:style>')
    table = ('<w:tbl><w:tblPr><w:tblStyle w:val="Mixed"/><w:tblW w:w="10080" w:type="dxa"/>'
             '<w:tblLayout w:type="fixed"/><w:tblLook w:val="0620"/></w:tblPr>'
             '<w:tblGrid><w:gridCol w:w="5040"/><w:gridCol w:w="5040"/></w:tblGrid>'
             + row(1, False) + row(3, True) + '</w:tbl>')
    section = ('<w:sectPr><w:pgSz w:w="12240" w:h="15840"/>'
               '<w:pgMar w:left="1080" w:right="1080" w:top="1080" w:bottom="1080" '
               'w:header="360" w:footer="360" w:gutter="0"/>'
               '<w:textDirection w:val="lrTbV"/></w:sectPr>')
    return package([paragraph(0), table, paragraph(5, section), paragraph(6)], styles=styles)


def texts(edited):
    return (("A文字X中B12" if edited else TEXT[0]), *TEXT[1:])


def check_docx(data, edited):
    with ZipFile(BytesIO(data)) as z:
        body = ET.fromstring(z.read("word/document.xml")).find(W+"body")
        styles = ET.fromstring(z.read("word/styles.xml"))
    if edited:
        assert list(styles.iter(W+"textDirection")) == []
        assert list(body.iter(W+"tblStyle")) == []
    else:
        base, derived = styles.findall(W+"style")
        assert base.get(W+"styleId") == derived.find(W+"basedOn").get(W+"val") == "Base"
        assert derived.get(W+"styleId") == body.find(f".//{W}tblStyle").get(W+"val") == "Mixed"
        assert base.find(f"{W}tcPr/{W}textDirection").get(W+"val") == "lrTbV"
        first = derived.find(W+"tblStylePr")
        assert first.get(W+"type") == "firstRow"
        assert first.find(f"{W}tcPr/{W}textDirection").get(W+"val") == "lrTb"
    assert [e.tag for e in body] == [W+t for t in ("p", "tbl", "p", "p", "sectPr")]
    assert tuple("".join(t.text or "" for t in p.iter(W+"t")) for p in body.iter(W+"p")) == texts(edited)
    directions = [e.find(W+"textDirection") for e in body.iter(W+"sectPr")]
    assert directions[0].get(W+"val") == "lrTbV" and directions[1] is None
    assert len(directions) == 2
    direct = [(node.get(W+"val") if (node := cell.find(W+"textDirection")) is not None else None)
              for cell in body.iter(W+"tcPr")]
    assert direct == (["lrTbV", "lrTb", "lrTbV", "lrTb"] if edited else ["lrTbV", None, None, "lrTb"])
    fixed, = body.iter(W+"trHeight")
    assert fixed.get(W+"val") == "1200" and fixed.get(W+"hRule") == "exact"


def geometry(rows, stage):
    for row, text, rotate in zip(rows, texts(stage != "initial"), ROTATED, strict=True):
        assert row["text"] == text and row["mode"] == "horizontal-tb"
        expected = [c for c in text if rotate and not c.isascii()]
        last = None
        for glyph, label in zip(row["glyphs"], expected, strict=True):
            assert glyph["text"] == label and glyph["matrix"] == [0, -1, 1, 0]
            assert 18 < glyph["height"] < 25 and 18 < glyph["width"] < 25
            if last:
                assert glyph["x"] > last["x"] + 15 and abs(glyph["y"] - last["y"]) < 1
            last = glyph


def check_html(root):
    assert tuple(p.text_content() for p in root.xpath("//p")) == texts(True)
    assert len(root.xpath("//script[@data-writer-default-tab]")) == 1
    for p, rotate in zip(root.xpath("//p"), ROTATED, strict=True):
        owner = p.xpath("ancestor::*[self::td or @data-writer-rotate][1]")
        assert bool(owner and "data-writer-rotate" in owner[0].attrib) == rotate


def printed(data, *, edited=True, native=False):
    import pymupdf
    differences = []
    labels = texts(edited)
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == 2
        for page, indexes in zip(doc, (range(6), [6]), strict=True):
            assert abs(page.rect.width-612) < 1 and abs(page.rect.height-792) < 1
            # The top of a fallback glyph on page two must not leak onto
            # the preceding page, even if the PDF extractor omits that ink.
            assert min(page.get_pixmap(matrix=pymupdf.Matrix(3,3), clip=(35,700,180,780)).samples) > 245
            flags = pymupdf.TEXTFLAGS_RAWDICT | pymupdf.TEXT_INHIBIT_SPACES
            chars = []
            for block in page.get_text("rawdict", flags=flags)["blocks"]:
                for line in block.get("lines", []):
                    for span in line["spans"]:
                        for c in span["chars"]:
                            x, y, right, bottom = c["bbox"]
                            chars.append((c["c"], (x+right)/2, (y+bottom)/2, tuple(line["dir"]), c["bbox"]))
            # Each paragraph starts with a unique Latin letter. Assign ink
            # by physical row and cell rather than PDF object order.
            assert len(chars) == sum(len(labels[i]) for i in indexes), chars
            for i in indexes:
                label = labels[i]
                head, = (c for c in chars if c[0] == label[0])
                assert (head[1] > 250) == (i in (2, 4))
                line = sorted((c for c in chars if abs(c[2]-head[2]) < 9 and (c[1] > 250) == (head[1] > 250)),
                              key=lambda char: char[1])
                assert "".join(c[0] for c in line) == label, line
                for value, _, _, direction, box in line:
                    rotated = ROTATED[i] and not value.isascii()
                    if native and rotated and direction == (1, 0):
                        differences.append(dict(line=i+1, glyph=value, expected=270, actual=0))
                    else:
                        assert direction == ((0, -1) if rotated else (1, 0)), (value, direction)
                    assert min(page.get_pixmap(clip=box).samples) < 160
    return differences


def collect(folder, reports, uno_python, soffice):
    from writer_readback import collect_layout

    def check(tree, pdf, edited):
        assert tree == [[address, text] for address, text in
                        zip(("body", "A1", "B1", "A2", "B2", "body", "body"), texts(edited), strict=True)]
        return printed(pdf, edited=edited, native=True)

    return collect_layout(folder, reports, uno_python, soffice, original=source(),
                          attachment="rotated-text-edited.docx", check=check)


def verify(office, reports):
    from writer_readback import verify_layout
    return verify_layout(reports, stem="rotated-text", original=source(), check_docx=check_docx,
                         geometry=geometry, check_html=check_html, printed=printed)


def controls(reports):
    import pymupdf
    backwards = deepcopy(reports)
    backwards[0][2]["stages"]["changed"][0]["glyphs"][0]["matrix"] = [0, 1, -1, 0]
    inherited = deepcopy(reports)
    files = inherited[0][3]
    cell = b'<td colspan="1" rowspan="1"'
    files["rotated-text.html"] = files["rotated-text.html"].replace(cell+b" style=", cell+b" data-writer-rotate style=", 1)
    lost = deepcopy(reports)
    files = lost[0][3]
    name = "rotated-text-edited.docx"
    buffer = BytesIO()
    with ZipFile(BytesIO(files[name])) as source_zip, ZipFile(buffer, "w") as broken:
        for part in source_zip.namelist():
            data = source_zip.read(part)
            if part == "word/document.xml":
                root = ET.fromstring(data)
                cell = list(root.iter(W+"tcPr"))[2]
                cell.remove(cell.find(W+"textDirection"))
                data = ET.tostring(root, encoding="utf-8")
            broken.writestr(part, data)
    files[name] = buffer.getvalue()
    leaked = deepcopy(reports)
    files = leaked[0][3]
    with pymupdf.open(stream=files["rotated-text.pdf"], filetype="pdf") as doc:
        doc[0].draw_rect((72,737,73,738), color=None, fill=(0,0,0))
        files["rotated-text.pdf"] = doc.tobytes()
    return {"reversed-east-asian-glyph": (verify, backwards), "leaked-table-rotation": (verify, inherited),
            "lost-parent-style-direction": (verify, lost), "glyph-on-previous-page": (verify, leaked)}


if __name__ == "__main__":
    sys.stdout.buffer.write(source())
