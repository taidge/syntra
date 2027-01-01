"""Independent D01 checks for editable list references, rules and spacing."""
from xml.etree import ElementTree as ET

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"


def value(node, tag):
    child = node.find(W + tag)
    return child.get(W + "val") if child is not None else None


MIXED = {
    "pending": "I. I-E 1.5.8 • • I-F 1.6.9 • I. I.c 1.3.2 1.6.10 II. II-G 2.7.8 • 1.3.3",
    "accepted": "I. I-E • • I-F 1.6.8 • I. I.c 1.3.2 1.6.9 II. II-G 2.7.8 • 1.3.3",
    "rejected": "I. I-E 1.5.8 • • 1.5.9 • I. I.c 1.3.2 1.5.10 II. II-F 2.6.8 • 1.3.3",
}


def contents(stage):
    texts = [f"item{i}" for i in range(17)]
    if stage != "pending":
        left = {"accepted": 1, "rejected": 4}[stage]
        texts[left:left+2] = [texts[left] + texts[left+1]]
    return list(zip(MIXED[stage].split(), texts, strict=True))


def check(parts, case):
    body = ET.fromstring(parts["word/document.xml"]).find(W + "body")
    grid = body.find(f"{W}sectPr/{W}docGrid")
    assert grid is not None and (grid.get(W + "type"), grid.get(W + "linePitch")) == ("lines", "320")
    paragraphs = body.findall(W + "p")
    stage = case["fixture"].removeprefix("list-").removesuffix(".docx")
    mixed = stage in MIXED
    source_order = list(range(17))
    if stage in {"accepted", "rejected"}:
        source_order.remove(2 if stage == "accepted" else 5)
    assert len(paragraphs) == len(source_order)
    series = []
    if mixed:
        expected_text = [body for _, body in contents(stage)]
    else:
        edit = {"numbering-edited.docx": "edited0", "numbering-saved.docx": "saved0"}[case["fixture"]]
        expected_text = [edit] + [f"item{i}" for i in range(1, 17)]
    marks = []
    for i, paragraph, expected in zip(source_order, paragraphs, expected_text, strict=True):
        text = "".join(node.text or "" for node in paragraph.iter(W + "t"))
        assert text == expected
        for kind in ("ins", "del"):
            for mark in paragraph.findall(f"{W}pPr/{W}rPr/{W}{kind}"):
                assert paragraph.find(f"{W}pPr/{W}rPr")[0] is mark
                marks.append((i, kind, mark.get(W + "author")))
        props = paragraph.find(W + "pPr")
        ref = props.find(W + "numPr")
        assert ref is not None
        series.append(value(ref, "numId"))
        if mixed:
            stops = [(tab.get(W+"pos"), tab.get(W+"val")) for tab in props.findall(f"{W}tabs/{W}tab")]
            expected_pts = {9: [3, 9, 48], 10: [4, 11, 21, 43.5, 60],
                            11: [6, 14, 26], 16: [19, 26, 32]}
            expected_stops = [(str(int(p*20)), "num") for p in expected_pts.get(i, [])]
            if i == 13:
                expected_stops = [("1080", "clear"), ("1440", "num")]
            assert stops == expected_stops, (i, stops)
            if i == 16:
                ind = props.find(W + "ind")
                assert ind is not None and (ind.get(W+"left"), ind.get(W+"hanging")) == ("540", "240")
            assert (props.find(W+"bidi") is not None) == (i == 9)
        if mixed and i in (1, 5, 13):
            ind = props.find(W + "ind")
            assert ind is not None and (ind.get(W + "left"), ind.get(W + "hanging")) == ("720", "360")
        assert value(ref, "ilvl") == "01233123012201232"[i]
        gap = props.find(W + "spacing")
        assert gap is not None
        assert (gap.get(W + "line"), gap.get(W + "lineRule"), value(props, "snapToGrid")) == (
            ("360", "auto", None), ("400", "exact", None), ("340", "atLeast", None), ("240", "auto", "0")
        )[i % 4]
    assert marks == ([(1, "del", "Reviewer"), (4, "ins", "Reviewer")] if stage == "pending" else [])
    first, second = series[0], series[source_order.index(8)]
    assert first and second and first != second
    assert series == [second if i in (8, 9, 10, 16) else first for i in source_order]
    numbering = ET.fromstring(parts["word/numbering.xml"])
    for instance, start in ((first, "8"), (second, "2")):
        link = numbering.find(f"{W}num[@{W}numId='{instance}']")
        assert link is not None and link.find(W + "lvlOverride") is None
        definition = value(link, "abstractNumId")
        abstract = numbering.find(f"{W}abstractNum[@{W}abstractNumId='{definition}']")
        assert abstract is not None
        levels = abstract.findall(W + "lvl")
        assert [node.get(W + "ilvl") for node in levels] == list("0123")
        rules = {
            "numFmt": ["decimal"]*4, "start": ["1", "3", start, "1"],
            "lvlRestart": [None, "0", "1", None], "lvlText": ["%1.", "%1.%2", "<%3>", "(%4)"],
        }
        if mixed:
            custom = instance == first
            rules.update(numFmt=["upperRoman", "upperLetter" if custom else "lowerLetter", "decimal", "bullet"],
                         lvlText=["%1.", "%1-%2" if custom else "%1.%2", "%1.%2.%3", "•"])
            assert levels[2].find(W + "isLgl") is not None
            rules["suff"] = ["space", "tab" if custom else None, None, "nothing"]
            if custom:
                stop = levels[1].find(f"{W}pPr/{W}tabs/{W}tab")
                assert stop is not None and (stop.get(W+"val"), stop.get(W+"pos")) == ("num","1080")
                rules["start"][1] = "5"
                assert value(levels[1], "suff") == "tab"
                props = levels[1].find(W + "rPr")
                assert props is not None
                for tag in ("b", "i"):
                    flag = props.find(W+tag)
                    assert flag is not None and flag.get(W+"val","1") == "1"
                assert value(props, "sz") == "24" and value(props, "lang") == "en-US"
                fonts = props.find(W + "rFonts")
                assert fonts is not None and fonts.get(W + "ascii") == "Arial"
        for tag, expected in rules.items():
            assert [value(node, tag) for node in levels] == expected
