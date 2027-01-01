"""Vertical pagination with independent line numbers and known physical page boxes."""
from copy import deepcopy
from io import BytesIO
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from browser_inputs import FIXTURES

sys.path.insert(0, str(FIXTURES.parent))
from writer_tabs import W, package

MODES = ("tbRl", "tbLrV", "btLr")


def source():
    rows = []
    for code, mode in zip("ABC", MODES, strict=True):
        section = ('<w:sectPr><w:pgSz w:w="8164" w:h="10205"/>'
                   '<w:pgMar w:left="567" w:right="567" w:top="567" w:bottom="567" '
                   'w:header="240" w:footer="240" w:gutter="0"/>'
                   f'<w:textDirection w:val="{mode}"/></w:sectPr>')
        spacing = '<w:spacing w:before="0" w:after="0" w:line="480" w:lineRule="exact"/>'
        for start, end in [(0, 2), (2, 32), (32, 33)]:
            lines = "</w:t><w:br/><w:t>".join(f"{code}{n:02}" for n in range(start, end))
            rows.append(f'<w:p><w:pPr>{spacing}{section if end == 33 else ""}</w:pPr>'
                        f'<w:r><w:t>{lines}</w:t></w:r></w:p>')
    return package([*rows, '<w:p><w:r><w:t>END</w:t></w:r></w:p>'])


CSS = ("vertical-rl", "vertical-lr", "sideways-lr")
PT = 72/25.4


def labels(section, edited=True):
    return [f"{'ABC'[section]}{i:02}" + ("X" if edited and section == 0 and i == 18 else "")
            for i in range(33)]


def paragraphs(index, edited=True):
    lines = labels(index, edited)
    return ["\n".join(lines[:2]), "\n".join(lines[2:32]), lines[32]]


def check_docx(data, edited):
    with ZipFile(BytesIO(data)) as z:
        body = ET.fromstring(z.read("word/document.xml")).find(W+"body")
    assert [node.tag for node in body] == [W+"p"]*10 + [W+"sectPr"]
    for i, node in enumerate(body[:-1]):
        parts = []
        for item in node.iter():
            if item.tag == W+"t":
                parts.append(item.text or "")
            elif item.tag == W+"br":
                assert item.get(W+"type", "textWrapping") == "textWrapping"
                parts.append("\n")
        section, paragraph = divmod(i, 3)
        assert "".join(parts) == (paragraphs(section, edited)[paragraph] if i < 9 else "END")
        directions = [d.get(W+"val") for d in node.iter(W+"textDirection")]
        assert directions == ([MODES[section]] if paragraph == 2 else [])
    assert body[-1].find(W+"textDirection") is None


def expected(page, edited=True):
    # The body is 124 mm across. At 24 pt per line only 14 fit.
    section, index = divmod(page, 3)
    return labels(section, edited)[index*14:(index+1)*14]


def geometry(sheets, stage):
    assert len(sheets) == 9
    for i, sheet in enumerate(sheets):
        assert sheet["mode"] == CSS[i//3]
        assert abs(sheet["width"]-124*PT) < .5 and abs(sheet["height"]-160*PT) < .5
        if i:
            # Standalone HTML collapses the gap between successive sections.
            pitch = sheet["top"] - sheets[i-1]["top"]
            assert abs(pitch-(180 if i%3 or stage != "html" else 160)*PT) < .5
        for j, (label, (actual, left, top)) in enumerate(zip(expected(i, stage != "initial"), sheet["fields"], strict=True)):
            assert actual == label
            assert abs(left - (124*PT-18-24*j if i < 3 else 6+24*j)) < 1
            assert (430 < top < 435) if i >= 6 else abs(top) < .5


def printed(data, *, edited=True, native=False):
    import pymupdf
    differences = []
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == 10
        for i, page in enumerate(doc):
            if i == 9:
                assert page.get_text().strip() == "END"
                assert abs(page.rect.width-612) < 1 and abs(page.rect.height-792) < 1
                break
            assert abs(page.rect.width-144*PT) < 1 and abs(page.rect.height-180*PT) < 1
            lines = [line for block in page.get_text("dict")["blocks"] for line in block.get("lines", [])]
            # Some readers replace btLr with tbRl. Still require the full
            # page, line pitch, start edge, glyph direction and visible ink.
            assert len(lines) == len(expected(i, edited))
            fallback = native and i >= 6 and tuple(lines[0]["dir"]) == (0, 1)
            if fallback:
                differences.append(dict(page=i+1, expected="btLr", actual="tbRl"))
            reverse = i >= 6 and not fallback
            for j, (label, line) in enumerate(zip(expected(i, edited), lines, strict=True)):
                assert "".join(span["text"] for span in line["spans"]) == label
                assert tuple(line["dir"]) == (0, -1 if reverse else 1)
                x, y, x2, y2 = line["bbox"]
                center = 134*PT-12-24*j if i < 3 or fallback else 10*PT+12+24*j
                delta = (x+x2)/2 - center
                # Writer sometimes shifts the final line of a paragraph to
                # the left, including the sole line of a short paragraph.
                if native and label[1:] in ("01", "31", "32") and -6 < delta <= -1.5:
                    differences.append(dict(page=i+1, label=label, offset_pt=round(delta, 2)))
                else:
                    assert abs(delta) < 1.5, (label, delta)
                assert abs((y2 if reverse else y) - (170 if reverse else 10)*PT) < 1
                assert min(page.get_pixmap(clip=line["bbox"]).samples) < 150
    return differences


def collect(folder, reports, uno_python, soffice):
    from writer_readback import collect_layout

    def check(tree, pdf, edited):
        texts = [text for i in range(3) for text in paragraphs(i, edited)] + ["END"]
        assert tree == [["body", text] for text in texts]
        return printed(pdf, edited=edited, native=True)

    return collect_layout(folder, reports, uno_python, soffice, original=source(),
                          attachment="vertical-flow-edited.docx", check=check)


def check_html(root):
    sections = root.xpath('//section[@data-writer-column-flow="vertical"]/div[@data-writer-track]')
    for i, (section, mode) in enumerate(zip(sections, CSS, strict=True)):
        assert "writing-mode:"+mode+";" in section.get("style")
        assert [p.text_content() for p in section.xpath("./p")] == paragraphs(i)
    assert root.xpath("//p")[-1].text_content() == "END"


def verify(office, reports):
    from writer_readback import verify_layout
    return verify_layout(reports, stem="vertical-flow", original=source(), check_docx=check_docx,
                         geometry=geometry, check_html=check_html, printed=printed)


def controls(reports):
    import pymupdf
    shifted = deepcopy(reports)
    shifted[0][2]["stages"]["reopened"][1]["fields"][4][1] += 24
    lost = deepcopy(reports)
    lost[0][3]["vertical-flow-edited.docx"] = source()
    swapped = deepcopy(reports)
    files = swapped[0][3]
    with pymupdf.open(stream=files["vertical-flow.pdf"], filetype="pdf") as doc:
        doc.move_page(2, 1)
        files["vertical-flow.pdf"] = doc.tobytes()
    return {"vertical-continuation-offset": (verify, shifted), "vertical-edit-lost": (verify, lost),
            "vertical-pages-swapped": (verify, swapped)}


if __name__ == "__main__":
    sys.stdout.buffer.write(source())
