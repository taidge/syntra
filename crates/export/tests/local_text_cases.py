"""Independent DrawingML declaration checks for the multilingual rendering fixture."""
from io import BytesIO
from pathlib import Path

from pptx import Presentation

SOURCE = Path(__file__).parent / "fixtures" / "render-audit.pptx"
EDITED = "render-audit-edited.pptx"
NOTE = "页内文字样式 — local text defaults"


def character(node):
    if node is None:
        return None
    rgb = node.find("{*}solidFill/{*}srgbClr")
    face = node.find("{*}latin")
    return (node.get("sz"), node.get("b"), node.get("i"), node.get("u"),
            rgb.get("val") if rgb is not None else None,
            face.get("typeface") if face is not None else None)


def paragraph(node):
    if node is None:
        return None
    spacing = node.find("{*}lnSpc/{*}spcPct")
    return (node.get("lvl", "0"), node.get("algn"),
            spacing.get("val") if spacing is not None else None,
            character(node.find("{*}defRPr")))


def boxes(slide):
    for shape in slide.shapes:
        if shape.is_placeholder or not shape.has_text_frame or not shape.text:
            continue
        body = shape._element.find("{*}txBody")
        levels = body.find("{*}lstStyle")
        assert levels is not None
        assert [n.tag.split("}")[-1] for n in levels] == ["defPPr"] + [f"lvl{i}pPr" for i in range(1,10)]
        yield ([paragraph(n) for n in levels],
               [(paragraph(p.find("{*}pPr")),
                 [(r.findtext("{*}t"), character(r.find("{*}rPr"))) for r in p.findall("{*}r")])
                for p in body.findall("{*}p")])


def check(data):
    original = Presentation(SOURCE)
    deck = Presentation(BytesIO(data))
    assert len(deck.slides) == 4
    assert deck.slides[0].has_notes_slide and deck.slides[0].notes_slide.notes_text_frame.text == NOTE
    counts = []
    for before, after in zip(original.slides, deck.slides, strict=True):
        expected = list(boxes(before))
        actual = list(boxes(after))
        assert actual == expected, (after.slide_id, actual, expected)
        counts.append(len(actual))
    assert counts == [4, 2, 2, 3]
    return counts
