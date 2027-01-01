"""Mixed forced and balanced DOCX columns, restarting tracks at each hard page."""
from io import BytesIO
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
import writer_tabs
from make_writer_columns import section

CASES = ("mixed-columns", "mixed-short", "mixed-overflow")
# First and third pages have one manual break, the second has two.
COLUMNS = [(2400, 360), (3600, 600), (3600, 0)]


def fixture(name):
    assert name in CASES
    rows = []
    for page in (1, 2, 3):
        start = "<w:pageBreakBefore/>" if page > 1 else ""
        fields = [f"<w:t>Lead{page}</w:t>"]
        for i in range(6):
            br = '<w:br w:type="column"/>' if i == 0 or (i == 3 and page == 2) else "<w:br/>"
            fields.append(f"{br}<w:t>Cell{page}{i}</w:t>")
        if name == "mixed-overflow" and page == 1:
            for i in range(9):
                br = '<w:br w:type="column"/>' if i in (3,6) else "<w:br/>"
                fields.append(f"{br}<w:t>Spill{i}</w:t>")
        rows.append(f'<w:p><w:pPr>{start}<w:spacing w:before="0" w:after="0" w:line="360" '
                    f'w:lineRule="exact"/></w:pPr><w:r>{"".join(fields)}</w:r></w:p>')
    tracks = "".join(f'<w:col w:w="{w}" w:space="{space}"/>' for w, space in COLUMNS)
    props = section(f'<w:cols w:equalWidth="0" w:sep="1">{tracks}</w:cols>')
    if name != "mixed-columns":
        # 60pt of printable height admits exactly three 18pt lines.
        props = props.replace('w:h="9600"', 'w:h="2640"')
    result = BytesIO()
    with ZipFile(BytesIO(writer_tabs.source())) as src, ZipFile(result, "w") as dst:
        for info in src.infolist():
            content = src.read(info)
            if info.filename == "word/document.xml":
                content = (f'<w:document xmlns:w="{writer_tabs.NS}"><w:body>{"".join(rows)}'
                           f'{props}</w:body></w:document>')
            dst.writestr(info, content)
    return result.getvalue()


def check_package(path):
    w = writer_tabs.W
    with ZipFile(path) as src:
        root = ET.fromstring(src.read("word/document.xml"))
    cols, = root.findall(".//"+w+"cols")
    assert cols.get(w+"sep") in ("1", "true")
    assert [(int(col.get(w+"w")), int(col.get(w+"space", "0"))) for col in cols] == COLUMNS
    breaks = [b.get(w+"type") for b in root.iter(w+"br")]
    assert breaks.count("column") == (6 if path.stem == "mixed-overflow" else 4)
    assert breaks.count("page") + len(root.findall(".//"+w+"pageBreakBefore")) == 2


def measure(name, path, *, native=False):
    import pymupdf
    pages, differences = [], []
    with pymupdf.open(path) as document:
        overflow = name == "mixed-overflow"
        assert len(document) == 3+overflow, (path, len(document))
        for n, page in enumerate(document, 1):
            words = page.get_text("words")
            extra = overflow and n == 2
            group = n - int(overflow and n > 2)
            cells = ([f"Spill{i}" for i in range(9)] if extra else
                     [f"Lead{group}"] + [f"Cell{group}{i}" for i in range(6)])
            assert sorted(w[4] for w in words) == sorted(cells), (path, n, words)
            coords = {w[4]: [round(w[0], 2), round(w[1], 2)] for w in words}
            pages.append(coords)
            y0 = coords[cells[0]][1]
            # Check visible line ink. Chrome may include a clipped drawing
            # for a following page outside the printable area.
            for x in (165, 369):
                strip = page.get_pixmap(clip=pymupdf.Rect(x-1, 38, x+1, 88),
                                        dpi=144, colorspace=pymupdf.csGRAY)
                assert min(strip.samples) < 200, (path, n, x)
            if not native:
                # An automatic continuation consumes the entire 60pt body.
                # A balanced final row ends at 3 x 18pt.
                end = 96 if overflow and n == 1 else 90
                for x in (165, 369):
                    tip = page.get_pixmap(clip=(x-1,end-1,x+1,end), dpi=144, colorspace=pymupdf.csGRAY)
                    assert min(tip.samples) < 200, (path, n, "short rule", x)
                bottom = page.get_pixmap(clip=pymupdf.Rect(0, end+1, 600, page.rect.height),
                                         colorspace=pymupdf.csGRAY)
                assert min(bottom.samples) == 255, (path, n, "extra rule or text")
            unbalanced = native and name == "mixed-columns" and n != 2 and abs(coords[cells[4]][0]-174) < .6
            if unbalanced:
                differences.append(dict(page=n, field=cells[4], expected=384, actual=coords[cells[4]][0]))
            for i, key in enumerate(cells):
                x, y = coords[key]
                expected = 36 if not i else 174 if i <= 3 else 384
                line = (i-1) % 3 if i else 0
                if extra:
                    expected, line = (36,174,384)[i//3], i%3
                if unbalanced and i > 3:
                    expected, line = 174, i-1
                assert abs(x-expected) < .6 and abs(y-y0-18*line) < .8, (path, key, coords)
    return dict(anchors_pt=pages, differences=differences)


CONTROLS = dict.fromkeys(("missing-rule", "missing-row", "swapped-pages"), "mixed-columns")

CONTROLS.update({"rule-in-margin": "mixed-overflow", "short-rule": "mixed-overflow"})


def damage(name, pdf):
    import pymupdf

    if name == "short-rule":
        pdf[0].draw_rect((163,91,167,96),color=None,fill=(1,1,1))
    elif name == "rule-in-margin":
        pdf[0].draw_rect((165,96,166,99),color=None,fill=(0,0,0))
    elif name == "swapped-pages":
        pdf.select([2, 1, 0])
    else:
        page = pdf[0]
        # Hide the gutter without changing text extraction. The
        # rendered strip must still detect the missing separator.
        if name == "missing-rule":
            page.draw_rect(pymupdf.Rect(367, 35, 371, 92), color=None, fill=(1,1,1))
        else:
            rect, = page.search_for("Cell14")
            page.add_redact_annot(rect)
            page.apply_redactions()


def check_failure(name, path, error):
    if name == "short-rule":
        assert error.args[0] == (path, 1, "short rule", 165), error
    if name == "rule-in-margin":
        assert error.args[0] == (path, 1, "extra rule or text"), error
    if name == "missing-rule":
        assert error.args[0] == (path, 1, 369), error


if __name__ == "__main__":
    import print_probes
    print_probes.compare(CASES, fixture, check_package, measure, controls=(CONTROLS, damage, check_failure))
