"""Measure the same three floating pictures as their paragraph moves between columns."""
from io import BytesIO
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile, ZipInfo

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
import make_writer_anchors as anchors
from writer_pictures import W, WP, A, R

# Lines before nextColumn, physical page of the anchor, column origin and width.
CASES = {"anchor-middle": (1, 1, 174, 230), "anchor-last": (6, 1, 434, 130),
         "anchor-next": (11, 2, 36, 126), "anchor-return": (16, 2, 174, 230)}
AXES = (("column", "right", "paragraph", 0), ("margin", "right", "paragraph", 406400),
        ("column", "center", "topMargin", "center"))


def picture(index, h, x, v, y):
    frame = anchors.drawing("Track"+str(index), index)
    frame = frame.replace('cx="952500" cy="1066800"', 'cx="381000" cy="304800"')
    frame = frame.replace('relativeFrom="column"><wp:align>left', f'relativeFrom="{h}"><wp:align>{x}')
    pos = f'<wp:align>{y}</wp:align>' if isinstance(y, str) else f'<wp:posOffset>{y}</wp:posOffset>'
    return frame.replace('relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset>', f'relativeFrom="{v}">{pos}')


def fixture(name):
    lines = CASES[name][0]
    with ZipFile(Path(anchors.__file__).with_name("fixtures")/"writer-anchors.docx") as src:
        parts = {p: src.read(p) for p in src.namelist()}
    xml = parts["word/document.xml"].decode()
    section = ('<w:sectPr><w:pgSz w:w="12000" w:h="4320"/>'
               '<w:pgMar w:top="1200" w:bottom="1200" w:left="720" w:right="720" '
               'w:header="300" w:footer="300" w:gutter="0"/>'
               '<w:cols w:equalWidth="0" w:sep="1"><w:col w:w="2520" w:space="240"/>'
               '<w:col w:w="4600" w:space="600"/><w:col w:w="2600" w:space="0"/></w:cols></w:sectPr>')
    next_column = section.replace("<w:sectPr>", '<w:sectPr><w:type w:val="nextColumn"/>')
    spacing = '<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
    lead = "<w:br/>".join(f"<w:t>Row{i}</w:t>" for i in range(lines))
    pictures = "".join(picture(i, *axes) for i, axes in enumerate(AXES, 1))
    body = (f"<w:p><w:pPr>{spacing}{section}</w:pPr><w:r>{lead}</w:r></w:p>"
            f"<w:p><w:pPr>{spacing}</w:pPr><w:r>{pictures}<w:t>Mark</w:t></w:r></w:p>")
    parts["word/document.xml"] = xml[:xml.index("<w:body>")+8]+body+next_column+"</w:body></w:document>"
    data = BytesIO()
    with ZipFile(data, "w") as dst:
        for part, content in parts.items():
            info = ZipInfo(part)
            info.create_system = 0
            dst.writestr(info, content)
    return data.getvalue()


def check_package(path):
    with ZipFile(path) as src:
        root = ET.fromstring(src.read("word/document.xml"))
        rels = {e.get("Id"): e.get("Target") for e in ET.fromstring(src.read("word/_rels/document.xml.rels"))}
    left, right = root.findall(".//"+W+"sectPr")
    assert right.find(W+"type").get(W+"val") == "nextColumn"
    for section in left, right:
        cols = section.find(W+"cols")
        assert [(int(c.get(W+"w")), int(c.get(W+"space","0"))) for c in cols] == [(2520,240),(4600,600),(2600,0)]
    lead, mark = root.findall(".//"+W+"body/"+W+"p")
    assert [e.text for e in lead.iter(W+"t")] == ["Row"+str(i) for i in range(CASES[path.stem][0])]
    assert len(list(lead.iter(W+"br"))) == CASES[path.stem][0]-1
    assert "".join(e.text for e in mark.iter(W+"t")) == "Mark"
    for i, (frame, axes) in enumerate(zip(mark.iter(WP+"anchor"), AXES, strict=True), 1):
        h, x, v, y = axes
        assert frame.find(WP+"docPr").get("descr") == "Track"+str(i)
        assert frame.find(WP+"wrapNone") is not None
        size = frame.find(WP+"extent")
        assert (size.get("cx"),size.get("cy")) == ("381000","304800")
        for axis, kind, value in (("H", h, x), ("V", v, y)):
            pos = frame.find(WP+"position"+axis)
            tag = "posOffset" if isinstance(value, int) else "align"
            assert pos.get("relativeFrom") == kind and pos.findtext(WP+tag) == str(value)
        link = frame.find(WP+"docPr/"+A+"hlinkClick")
        assert rels[link.attrib[R+"id"]] == URL


URL = "https://example.org/Floating?a=1&b=2"


def measure(name, path, *, native=False):
    import pymupdf

    count, sheet, start, width = CASES[name]
    differences, rows, anchors = [], [], []
    with pymupdf.open(path) as doc:
        # Evaluate the marker independently of link geometry. A correctly sized
        # drawing on the wrong physical sheet must not satisfy the comparison.
        for n, page in enumerate(doc, 1):
            assert abs(page.rect.width-600) < .6 and abs(page.rect.height-216) < .6
            words = page.get_text("words")
            marks = [w for w in words if w[4] == "Mark"]
            rows.extend(w[4] for w in words if w[4] != "Mark")
            links = sorted(page.get_links(), key=lambda link: link["from"].y0)
            if not marks:
                assert not links and not page.get_image_info(), (path, "orphan", n)
                continue
            mark, = marks
            assert len(links) == len(page.get_image_info()) == 3, (path, "count", n)
            targets = [(start+(width-30)/2,18), (start+width-30,60), (534,92)]
            observed = []
            shifted = False
            pixels = page.get_pixmap()
            for link, (x,y) in zip(links, targets, strict=True):
                frame = link["from"]
                assert link.get("uri") == URL, (path, "url", n)
                assert abs(frame.width-30) < .6 and abs(frame.height-24) < .6, (path, "extent", frame)
                if abs(frame.x0-x) > .6 or abs(frame.y0-y) > .6:
                    assert native, (path, "position", n, x, y, frame)
                    shifted = True
                r,g,b = pixels.pixel(round(frame.x0+5),round(frame.y0+5))
                assert r < 50 and g > 145 and b < 100, (path, "ink", n, frame)
                observed.append([round(frame.x0,2),round(frame.y0,2)])
            result = dict(page=n, pages=len(doc), mark=[round(mark[0],2),round(mark[1],2)], links=observed)
            anchors.append(result)
            if n != sheet or len(doc) != sheet or abs(mark[0]-start) > .6 or abs(mark[1]-63) > 3 or shifted:
                assert native, (path, "sheet", result)
                differences.append(dict(expected=dict(page=sheet, start=start, links=targets), actual=result))
    assert len(anchors) == 1 and sorted(rows) == sorted("Row"+str(i) for i in range(count)), (path, "text")
    return dict(anchors_pt=anchors, differences=differences)


CONTROLS = {"wrong-column":"anchor-middle", "paint-missing":"anchor-last",
            "missing-link":"anchor-next", "wrong-sheet":"anchor-return", "wrong-url":"anchor-middle"}


def damage(name, pdf):
    if name == "wrong-sheet":
        pdf.select([1,0])
        return
    page = pdf[-1]
    link = min(page.get_links(),key=lambda l:l["from"].y0)
    if name == "paint-missing":
        page.draw_rect(link["from"], fill=(1,1,1), color=None)
    elif name == "missing-link":
        page.delete_link(link)
    else:
        if name == "wrong-column":
            link["from"] += (10,0,10,0)
        else:
            link["uri"] = "https://example.invalid/"
        page.update_link(link)


def check_failure(name, path, error):
    reason = {"wrong-column":"position", "paint-missing":"ink", "missing-link":"count",
              "wrong-sheet":"sheet", "wrong-url":"url"}[name]
    assert error.args[0][:2] == (path, reason), error


if __name__ == "__main__":
    import print_probes
    print_probes.compare(tuple(CASES), fixture, check_package, measure, controls=(CONTROLS, damage, check_failure))
