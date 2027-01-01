"""Compare physical page parity, wrap sides and picture links after a DOCX round trip."""
from io import BytesIO
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile, ZipInfo

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
import make_writer_anchors as anchors

CASES = ("binding", "restart", "natural")
ROWS = (("Square", "inside"), ("Square", "inside"), ("Square", "outside"), ("Square", "outside"),
        ("Tight", "inside"), ("Tight", "inside"), ("Through", "outside"), ("Through", "outside"))


def fixture(name):
    restart = name == "restart"
    with ZipFile(Path(anchors.__file__).with_name("fixtures")/"writer-anchors.docx") as src:
        parts = {p: src.read(p) for p in src.namelist()}
    xml = parts["word/document.xml"].decode()
    section = xml[xml.index("<w:sectPr>"):xml.index("</w:sectPr>")+len("</w:sectPr>")]
    if name == "natural":
        section = section.replace('w:h="7200"', 'w:h="5100"')
    body = []
    for i, (kind, side) in enumerate(ROWS):
        # The second section starts on physical sheet 3 but restarts numbering at 2.
        page = i + 1 + int(restart and i > 0)
        right = (side == "inside") == (page % 2 == 0)
        br = "<w:pageBreakBefore/>" if name != "natural" and i and not (restart and i == 1) else ""
        spacing = '<w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>'
        body.append(f"<w:p><w:pPr>{br}{spacing}</w:pPr><w:r><w:t>Title{i}</w:t></w:r></w:p>")
        image = (anchors.drawing(kind, i+1)
                 .replace('relativeFrom="column"><wp:align>left', f'relativeFrom="margin"><wp:align>{side}')
                 .replace('wrapText="right"', 'wrapText="largest"' if i % 2 else 'wrapText="bothSides"')
                 .replace('distL="0"', 'distL="127000"'))
        lines = "<w:br/>".join(f"<w:t>Row{n}</w:t>" for n in range(9))
        align = "right" if right else "left"
        paragraph = spacing + f'<w:jc w:val="{align}"/>'
        if restart and not i:
            paragraph += section
        body.append(f"<w:p><w:pPr>{paragraph}</w:pPr><w:r>{image}{lines}</w:r></w:p>")
    if restart:
        section = section.replace("<w:sectPr>", '<w:sectPr><w:type w:val="oddPage"/>')
        section = section.replace("</w:sectPr>", '<w:pgNumType w:start="2"/></w:sectPr>')
    parts["word/document.xml"] = xml[:xml.index("<w:body>")+8]+"".join(body)+section+"</w:body></w:document>"
    data = BytesIO()
    with ZipFile(data, "w") as dst:
        for part, content in parts.items():
            info = ZipInfo(part)
            info.create_system = 0
            dst.writestr(info, content)
    return data.getvalue()


def check_package(path):
    from writer_anchors import W, WP

    with ZipFile(path) as src:
        root = ET.fromstring(src.read("word/document.xml"))
    frames = root.findall(".//"+WP+"anchor")
    for i, (frame, (kind, side)) in enumerate(zip(frames, ROWS, strict=True)):
        axis = frame.find(WP+"positionH")
        assert axis.get("relativeFrom") == "margin" and axis.findtext(WP+"align") == side
        assert [frame.get(k) for k in ("distL", "distR")] == ["127000", "76200"]
        wrap = frame.find(WP+"wrap"+kind)
        assert wrap.get("wrapText") == ("largest" if i % 2 else "bothSides")
        if kind != "Square":
            points = [(int(p.get("x")), int(p.get("y"))) for p in wrap.find(WP+"wrapPolygon")]
            assert points == [(0,0), (21600,0), (10800,21600), (0,21600), (0,0)]
    if path.stem == "restart":
        _, section = root.findall(".//"+W+"sectPr")
        assert section.find(W+"type").get(W+"val") == "oddPage"
        assert section.find(W+"pgNumType").get(W+"start") == "2"
    if path.stem == "natural":
        assert not root.findall(".//"+W+"pageBreakBefore")
        assert all(b.get(W+"type") != "page" for b in root.iter(W+"br"))


def measure(name, path, *, native=False):
    import pymupdf

    # Independent physical edge order, including the blank after sheet 1.
    sides = "LLLRRLLR" if name == "restart" else "LRRLLRRL"
    rows, differences = [], []
    with pymupdf.open(path) as doc:
        blank = len(doc) == 9
        if name == "restart" and native and not blank:
            differences.append(dict(page=2, missing="blank"))
        else:
            assert blank == (name == "restart"), (path, len(doc))
        assert len(doc) == 8 + int(blank)
        if blank:
            assert not doc[1].get_text().strip() and not doc[1].get_links() and not doc[1].get_image_info()
        for i, side in enumerate(sides):
            page = doc[i+int(blank and i > 0)]
            words = page.get_text("words", sort=True)
            assert [w[4] for w in words] == [f"Title{i}"] + [f"Row{j}" for j in range(9)], (path, i, words)
            link, = page.get_links()
            assert link["uri"] == "https://example.org/Floating?a=1&b=2"
            frame = link["from"]
            right = side == "R"
            assert abs(frame.x0-(327 if right else 54)) < .6 and abs(frame.width-75) < .6, (path, i, frame)
            assert abs(frame.height-84) < .6 and frame.y0 < words[1][3] < frame.y1
            pixel = page.get_pixmap().pixel(round(frame.x0+15), round(frame.y0+18))
            assert pixel[1] > 145 and pixel[0] < 50 and pixel[2] < 100
            assert all(abs(b[1]-a[1]-16) < .8 for a, b in zip(words[1:], words[2:]))
            edges = [round(w[2 if right else 0], 2) for w in words[1:]]
            rows.append(dict(x=round(frame.x0, 2), y=round(frame.y0, 2), edges=edges))
            assert all(abs(x-(402 if right else 54)) < .6 for x in edges[6:]), (path, i, edges)
            target = 317 if right else 135
            # Only the right edge of the tight/through polygon slopes.
            sloped = not right and i >= 4
            if native and all(abs(x-(327 if right else 129)) < .6 for x in edges[:6]):
                differences.append(dict(title=i, first=edges[0], expected=target, lost_slope=sloped))
                continue
            assert abs(edges[0]-target) < .6, (path, i, edges)
            if sloped:
                assert all(5 < a-b < 9 for a,b in zip(edges[:5], edges[1:6])), (path, i, edges)
            else:
                assert all(abs(x-target) < .6 for x in edges[:6]), ('wrap', path, i, edges)
    return dict(anchors_pt=rows, differences=differences)


CONTROLS = dict.fromkeys(("bad-url", "bad-position", "bad-page", "bad-gap", "row-deleted"), "binding")


def damage(name, pdf):
    import pymupdf

    page = pdf[1]
    if name in ("bad-gap", "row-deleted"):
        rect, = page.search_for("Row2")
        page.add_redact_annot(rect)
        page.apply_redactions()
        if name == "bad-gap":
            top = rect.y0 + 11*pymupdf.Font("helv").ascender
            page.insert_text((rect.x0-10, top), "Row2", fontsize=11)
    elif name == "bad-page":
        pdf.delete_page(1)
    else:
        link, = page.get_links()
        if name == "bad-url":
            link["uri"] = "https://example.invalid/"
        else:
            link["from"] = link["from"] + (8, 0, 8, 0)
        page.update_link(link)


def check_failure(name, path, error):
    if name == "bad-gap":
        assert error.args[0][0] == "wrap", error


if __name__ == "__main__":
    import print_probes
    print_probes.compare(CASES, fixture, check_package, measure, controls=(CONTROLS, damage, check_failure))
