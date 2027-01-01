"""Compare native SVG and printed text cutoffs against visible literal lines."""
from pathlib import Path
from hashlib import sha256
from io import BytesIO
import json
import sys

import pymupdf as pdf
from pptx import Presentation

BIDI = "ABC אבג 42"
LINES = ("Item 258", "Line 513", BIDI, BIDI, BIDI)


def package(data):
    deck = Presentation(BytesIO(data))
    assert len(deck.slides) == 1
    shapes = deck.slides[0].shapes
    assert len(shapes) == 10
    for i, (shape, height) in enumerate(zip(shapes, (7284, 12324, 36, 36, 60))):
        assert (shape.top, shape.height) == ((108 - height) * 9525, height * 9525), (i, shape.top, shape.height)
        props = shape._element.find("{*}txBody/{*}bodyPr")
        assert props.get("vertOverflow") == "ellipsis"
        assert shapes[5 + i].text == LINES[i] + "…"
        for box in (shape, shapes[5 + i]):
            p = box._element.find("{*}txBody/{*}p/{*}pPr")
            assert p.get("rtl") == ("1" if i >= 3 else "0") and p.get("algn") == "l"
    paragraphs = shapes[0].text_frame.paragraphs
    assert [p.text for p in paragraphs] == ["a\vb\vc"] + [f"Item {i}" for i in range(2, 266)]
    assert [p.line_spacing.pt for p in paragraphs] == [18, 24] * 132 + [18]
    assert shapes[1].text == "\v".join(f"Line {i}" for i in range(1, 516)) + "\nfooter"
    assert shapes[2].text == shapes[3].text == BIDI + "\nhidden"
    assert shapes[4].text == BIDI + "\v" + BIDI + "\vhidden"
    assert shapes[3]._element.findall("{*}txBody/{*}p/{*}pPr")[1].get("rtl") == "0"


def raster(pm):
    assert pm.width >= 1280 and pm.height >= 184
    result = {}
    for i, label in enumerate(("Item 258", "Line 513", "ltr", "rtl", "rtl-lines")):
        # Test the actual ink. Text extraction also includes clipped glyphs.
        def mask(top, bottom):
            return {(x, y) for y in range(top, bottom) for x in range(240)
                    if min(pm.pixel(260 * i + x, y)[:3]) < 160}

        actual = mask(72, 96)
        reference = {(x, y - 64) for x, y in mask(136, 160)}
        assert len(reference) > 50 and len(actual) > 50, (label, "missing text")
        assert not mask(96, 120), (label, "partial line")
        # The reference is offset by an integer number of pixels in this
        # same rendering. A single missing dot must fail even on a long line.
        assert actual == reference, (label, "glyphs", len(actual ^ reference))
        if i >= 2:
            # A matching reference alone cannot detect a direction ignored
            # in both rows. The leftmost 14 px contain dots or a capital A.
            ys = [y for x, y in actual if x < 14]
            assert ys and (max(ys) - min(ys) <= 3 if i >= 3 else max(ys) - min(ys) >= 8), (label, "direction")
        if i == 4:
            first = {(x, y + 24) for x, y in mask(48, 72)}
            assert first == {(x - 16, y) for x, y in actual if x >= 16}, "marker shifted the first line"
        result[label] = dict(edge=max(x for x, _ in actual), ink=len(actual))
    return result


FILES = ("overflow.pptx", "overflow.png", "overflow.pdf")


def verify(files):
    assert set(files) == set(FILES)
    package(files["overflow.pptx"])
    screen = raster(pdf.Pixmap(files["overflow.png"]))
    with pdf.open(stream=files["overflow.pdf"], filetype="pdf") as doc:
        assert len(doc) == 1
        printed = raster(doc[0].get_pixmap(matrix=pdf.Matrix(4 / 3, 4 / 3), clip=pdf.Rect(0, 0, 960, 140)))
    return dict(thumbnail=screen, pdf=printed, validator=sha256(Path(__file__).read_bytes()).hexdigest(),
                digests={name: sha256(data).hexdigest() for name, data in files.items()})


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Text checks require assertions")
    print(json.dumps(verify({name: (Path(sys.argv[1]) / name).read_bytes() for name in FILES})))
