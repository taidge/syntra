"""Continuous and next-column DOCX sections, shared pages and section-local fields."""
from io import BytesIO
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile, ZipInfo

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
from make_writer_citations import W, R, PKG, TYPE

TWO_PAGES = [["HeadA/1/1/2", "Alpha/1/1/2"], ["HeadB/2/1/2", "Beta/2/1/2"]]
PARAGRAPHS = {"flow-lines": 8, "flow-long": 18, "flow-deep": 33, "flow-offset": 13, "flow-soft": 18}
VARYING = {"flow-tracks": "flow-deep", "flow-gaps": "flow-offset"}
PARAGRAPHS.update({key: PARAGRAPHS[base] for key, base in VARYING.items()})
PARAGRAPHS["flow-wrap"] = 23
FLOW = {**PARAGRAPHS, "flow-six": 6, "flow-eleven": 11, "flow-sixteen": 16}
MULTI = ("chain", "equivalent", "mixed", "hard", *FLOW)
PAIR = [(180,24), (324,0)]
TRIPLE = [(126,12), (230,30), (130,0)]
GAPS = [(160,12), (160,36), (160,0)]
EXPLICIT = {
    "flow-wrap": dict.fromkeys("ABCD", TRIPLE),
    "flow-tracks": dict.fromkeys("ABCD", TRIPLE),
    "flow-gaps": dict.fromkeys("ABCD", GAPS),
    "equivalent": {"B": [(164,18), (164,18), (164,0)]},
    "unequal": {"B": PAIR, "C": TRIPLE},
    "different": {"A": PAIR, "B": TRIPLE, "C": TRIPLE, "D": PAIR},
    "variable": {"A": TRIPLE},
    "variable-soft": {"A": TRIPLE},
    "variable-long": {"A": TRIPLE},
}
WIDE = {*MULTI, *EXPLICIT, "switch"}
EXPECTED = {
    "flow-wrap": [["HeadA/1/2/3", *(f"Row{i:02}mmmmmmm" for i in range(20))],
                  ["HeadA/2/2/3", "Row20mmmmmmm", "Row21mmmmmmm", "Row22/2/2/3", "Beta/7/1/3", "Gamma/7/1/3"],
                  ["HeadD/8/1/3", "Delta/8/1/3"]],
    "flow-soft": [["HeadA/1/2/3", *(f"Row{i}mmmmmmmmmmmm" for i in range(15))],
                  ["HeadA/2/2/3", "Row15mmmmmmmmmmmm", "Row16mmmmmmmmmmmm", "Row17/2/2/3", "Beta/7/1/3", "Gamma/7/1/3"],
                  ["HeadD/8/1/3", "Delta/8/1/3"]],
    "flow-long": [["HeadA/1/2/3", *(f"Row{i}" for i in range(15))],
                  ["HeadA/2/2/3", "Row15", "Row16", "Row17/2/2/3", "Beta/7/1/3", "Gamma/7/1/3"],
                  ["HeadD/8/1/3", "Delta/8/1/3"]],
    "flow-deep": [["HeadA/1/3/4", *(f"Row{i}" for i in range(15))],
                  ["HeadA/2/3/4", *(f"Row{i}" for i in range(15, 30))],
                  ["HeadA/3/3/4", "Row30", "Row31", "Row32/3/3/4", "Beta/7/1/4", "Gamma/7/1/4"],
                  ["HeadD/8/1/4", "Delta/8/1/4"]],
    "flow-offset": [["HeadA/1/1/2", "Alpha/1/1/2", *(f"Row{i}" for i in range(10))],
                    ["HeadB/8/2/2", "Row10", "Row11", "Row12/8/2/2", "Gamma/8/1/2", "Delta/8/1/2"]],
    "flow-lines": [["HeadA/1/1/2", *(f"Row{i}" for i in range(7)), "Row7/1/1/2", "Beta/7/1/2"],
                   ["HeadC/8/1/2", "Gamma/8/1/2", "Delta/8/1/2"]],
    "flow-six": [["HeadA/1/1/2", *(f"Row{i}/1/1/2" for i in range(6)), "Beta/7/1/2"],
                 ["HeadC/8/1/2", "Gamma/8/1/2", "Delta/8/1/2"]],
    "flow-eleven": [["HeadA/1/1/2", *(f"Row{i}/1/1/2" for i in range(11))],
                    ["HeadB/7/1/2", "Beta/7/1/2", "Gamma/7/1/2", "Delta/7/1/2"]],
    "flow-sixteen": [["HeadA/1/2/3", *(f"Row{i}/1/2/3" for i in range(15))],
                     ["HeadA/2/2/3", "Row15/2/2/3", "Beta/7/1/3", "Gamma/7/1/3"],
                     ["HeadD/8/1/3", "Delta/8/1/3"]],
    "chain": [["HeadA/1/1/2", "Alpha/1/1/2", "Beta/7/1/2", "Gamma/7/1/2"],
              ["HeadD/8/1/2", "Delta/8/1/2"]],
    "mixed": [["HeadA/1/1/2", "Alpha/1/1/2", "Lead/1/1/2", "Beta/7/2/2"],
              ["HeadB/8/2/2", "Gamma/8/2/2", "Delta/8/1/2"]],
    "hard": [["HeadA/1/1/2", "Alpha/1/1/2", "Beta/7/2/2"],
             ["HeadB/8/2/2", "Gamma/8/2/2", "Delta/8/1/2"]],
    "shared": [
        ["HeadA/1/1/4", "Alpha/1/1/4", "Beta/7/2/4"],
        ["HeadB/8/2/4", "Gamma/8/2/4", "Delta/8/1/4"],
        [],
        ["HeadD/10/1/4", "Echo/10/1/4"],
    ],
    "overflow": [
        ["HeadA/1/1/2", *(f"Lead{i}/1/1/2" for i in range(4)), "Alpha/1/1/2"],
        ["HeadB/2/1/2", "Beta/2/1/2"],
    ],
    "signed": [["HeadA/1/1/1", "Alpha/1/1/1", "Beta/1/1/1"]],
    "switch": [
        ["HeadA/1/1/2", "Alpha/1/1/2", "Left1/7/1/2", "Right1/7/1/2",
         "Left2/7/1/2", "Right2/7/1/2", "Sun/7/1/2", "Moon/7/1/2", "Star/7/1/2", "Delta/7/2/2"],
        ["HeadD/8/2/2", "End/8/2/2"],
    ],
    "different": [
        ["HeadA/1/1/3", "Alpha/1/1/3"],
        ["HeadB/7/1/3", "Beta/7/1/3", "Gamma/7/1/3", "Star/7/1/3"],
        ["HeadD/8/1/3", "Delta/8/1/3"],
    ],
    "variable-long": [
        ["HeadA/1/2/2", *(f"Row{i:02}mmmmmmm" for i in range(20))],
        ["HeadA/2/2/2", *(f"Row{i}mmmmmmm" for i in range(20,31)), "Row31/2/2/2", "Beta/7/1/2"],
    ],
    "variable-soft": [["HeadA/1/1/1", *(f"Row{i:02}mmmmmmm" for i in range(11)), "Row11/1/1/1", "Beta/7/1/1"]],
    "variable": [["HeadA/1/1/1", *(f"Row{i}" for i in range(8)), "Row8/1/1/1", "Beta/7/1/1"]],
    "single": TWO_PAGES,
    "resize": TWO_PAGES,
}

EXPECTED["equivalent"] = EXPECTED["chain"]
EXPECTED["unequal"] = EXPECTED["switch"]
EXPECTED.update({key: EXPECTED[base] for key, base in VARYING.items()})


def fixture(name):
    assert name in EXPECTED
    parts, links, types = {}, [], []

    def section(key, kind="continuous", restart=None, width=360):
        columns = ""
        if name in MULTI:
            width = 600
            columns = '<w:cols w:num="3" w:space="360" w:sep="1"/>'
        if name == "switch":
            width = 600
            if key in "BC":
                count, gap = (2, 480) if key == "B" else (3, 360)
                columns = f'<w:cols w:num="{count}" w:space="{gap}" w:sep="1"/>'
        if name in EXPLICIT:
            width = 600
            if spec := EXPLICIT[name].get(key):
                tracks = "".join(f'<w:col w:w="{20*w}" w:space="{20*g}"/>' for w,g in spec)
                columns = f'<w:cols w:equalWidth="0" w:sep="1">{tracks}</w:cols>'
        edge = -1200 if name == "signed" and key == "B" else 1200
        part = "header"+key+".xml"
        links.append(f'<Relationship Id="r{key}" Type="{R}/header" Target="{part}"/>')
        types.append(f'<Override PartName="/word/{part}" ContentType="{TYPE}header+xml"/>')
        parts["word/"+part] = f'<w:hdr xmlns:w="{W}"><w:p>{fields("Head"+key)}</w:p></w:hdr>'
        start = f'<w:pgNumType w:start="{restart}"/>' if restart else ""
        return (f'<w:sectPr><w:headerReference w:type="default" r:id="r{key}"/>'
                f'<w:type w:val="{kind}"/><w:pgSz w:w="{width*20}" w:h="4320"/>'
                f'<w:pgMar w:top="{edge}" w:bottom="{edge}" w:left="720" w:right="720" '
                f'w:header="300" w:footer="300" w:gutter="0"/>{start}{columns}</w:sectPr>')

    def fields(label):
        return f"<w:r><w:t>{label}</w:t></w:r>" + "".join(
            f'<w:r><w:t>/</w:t></w:r><w:fldSimple w:instr=" {code} ">'
            '<w:r><w:t>999</w:t></w:r></w:fldSimple>' for code in ("PAGE", "SECTIONPAGES", "NUMPAGES"))

    def row(label, end="", new=False, column=False):
        marker = '<w:r><w:br w:type="column"/></w:r>' if column else ""
        br = '<w:pageBreakBefore/>' if new else ''
        return (f'<w:p><w:pPr>{br}<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                f'{end}</w:pPr>{marker}{fields(label)}</w:p>')

    first = section("A", "nextPage")
    body = row("Alpha", first)
    if name in ("chain", "equivalent") or name in FLOW:
        second = section("B", "nextColumn", 7)
        if name in PARAGRAPHS:
            last = PARAGRAPHS[name]-1
            if name in ("flow-soft", "flow-wrap"):
                words = " ".join(f"Row{i:02}mmmmmmm" if name == "flow-wrap" else f"Row{i}mmmmmmmmmmmm"
                                 for i in range(last))
                lines = f'<w:t xml:space="preserve">{words} </w:t>'
            else:
                lines = "".join(f"<w:t>Row{i}</w:t><w:br/>" for i in range(last))
            offset = name in ("flow-offset", "flow-gaps")
            paragraph = row(f"Row{last}", second if offset else first)
            body = (body if offset else "") + paragraph.replace("<w:r>", f"<w:r>{lines}", 1)
        elif name in FLOW:
            body = "".join(row(f"Row{i}", first if i+1 == FLOW[name] else "") for i in range(FLOW[name]))
        if name not in ("flow-offset", "flow-gaps"):
            body += row("Beta", second)
        body += row("Gamma", section("C", "nextColumn"))
        body += row("Delta") + section("D", "nextColumn")
    elif name in ("mixed", "hard"):
        if name == "mixed":
            body = row("Alpha") + row("Lead", first, column=True)
        body += row("Beta") + row("Gamma", section("B", "nextColumn", 7), name == "hard", name == "mixed")
        body += row("Delta") + section("C", "nextColumn")
    elif name == "different":
        body += row("Beta", section("B", "nextColumn", 7))
        body += row("Gamma") + row("Star", section("C", "nextColumn"))
        body += row("Delta") + section("D", "nextColumn")
    elif name in ("variable", "variable-soft", "variable-long"):
        if name == "variable":
            lines = "".join(f"<w:t>Row{i}</w:t><w:br/>" for i in range(8))
            last = "Row8"
        else:
            end = 31 if name == "variable-long" else 11
            words = " ".join(f"Row{i:02}mmmmmmm" for i in range(end))
            lines = f'<w:t xml:space="preserve">{words} </w:t>'
            last = f"Row{end}"
        body = row(last, first).replace("<w:r>", f"<w:r>{lines}", 1)
        body += row("Beta") + section("B", restart=7)
    elif name in ("switch", "unequal"):
        body += row("Left1") + row("Left2") + row("Right1") + row("Right2", section("B", restart=7))
        body += row("Sun") + row("Moon") + row("Star", section("C"))
        body += row("Delta") + row("End") + section("D")
    elif name == "shared":
        body += row("Beta") + row("Gamma", section("B", restart=7), True)
        body += row("Delta", section("C")) + row("Echo") + section("D", "evenPage")
    elif name == "overflow":
        body = "".join(row(f"Lead{i}") for i in range(4)) + body + row("Beta") + section("B")
    else:
        body += row("Beta") + section("B", "nextColumn" if name == "single" else "continuous",
                                     width=420 if name == "resize" else 360)
    parts["word/document.xml"] = f'<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>'
    parts["_rels/.rels"] = (f'<Relationships xmlns="{PKG}"><Relationship Id="main" '
                            f'Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>')
    parts["word/_rels/document.xml.rels"] = f'<Relationships xmlns="{PKG}">{"".join(links)}</Relationships>'
    parts["[Content_Types].xml"] = ('<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        f'<Override PartName="/word/document.xml" ContentType="{TYPE}document.main+xml"/>{"".join(types)}</Types>')
    out = BytesIO()
    with ZipFile(out, "w") as z:
        for path, data in parts.items():
            info = ZipInfo(path)
            info.create_system = 0
            z.writestr(info, data)
    return out.getvalue()


def check_package(path):
    ns = {"w": W, "r": R}
    shared = path.stem == "shared"
    with ZipFile(path) as z:
        doc = ET.fromstring(z.read("word/document.xml"))
        rels = {r.get("Id"): r for r in ET.fromstring(z.read("word/_rels/document.xml.rels"))}
        kinds = ["nextPage", "nextColumn" if path.stem == "single" else "continuous"] + (["continuous", "evenPage"] if shared else [])
        if path.stem in ("switch", "unequal"):
            kinds = ["nextPage"] + ["continuous"] * 3
        if path.stem in MULTI or path.stem == "different":
            kinds = ["nextPage"] + ["nextColumn"] * (2 if path.stem in ("mixed", "hard") else 3)
        assert len(doc.findall('.//w:br[@w:type="column"]', ns)) == (2 if path.stem == "mixed" else 0)
        if path.stem in PARAGRAPHS:
            rows = doc.findall("w:body/w:p", ns)
            assert len(rows) == 4
            paragraph = rows[int(path.stem in ("flow-offset", "flow-gaps"))]
            assert len(paragraph.findall(".//w:br", ns)) == (0 if path.stem in ("flow-soft", "flow-wrap") else PARAGRAPHS[path.stem]-1)
        if path.stem in ("variable", "variable-soft", "variable-long"):
            paragraph, _ = doc.findall("w:body/w:p", ns)
            assert len(paragraph.findall(".//w:br", ns)) == (8 if path.stem == "variable" else 0)
        sections = doc.findall(".//w:sectPr", ns)
        breaks = [p.find(".//w:t", ns).text for p in doc.findall("w:body/w:p", ns)
                  if p.find("w:pPr/w:pageBreakBefore", ns) is not None
                  or p.find('.//w:br[@w:type="page"]', ns) is not None]
        assert breaks == (["Gamma"] if shared or path.stem == "hard" else [])
        for i, (section, kind) in enumerate(zip(sections, kinds, strict=True)):
            assert section.find("w:type", ns).get(f"{{{W}}}val") == kind
            width = 420 if i and path.stem == "resize" else 360
            if path.stem in WIDE:
                width = 600
                cols = section.find("w:cols", ns)
                if spec := EXPLICIT.get(path.stem, {}).get("ABCD"[i]):
                    assert cols.get(f"{{{W}}}equalWidth") == "0" and cols.get(f"{{{W}}}sep") == "1"
                    assert [(int(c.get(f"{{{W}}}w")), int(c.get(f"{{{W}}}space", 0)))
                            for c in cols.findall("w:col",ns)] == [(20*w, 20*g) for w,g in spec]
                elif path.stem in MULTI or (path.stem == "switch" and i in (1,2)):
                    expected = ["2", "480", "1"] if path.stem == "switch" and i == 1 else ["3", "360", "1"]
                    assert [cols.get(f"{{{W}}}"+k) for k in ("num", "space", "sep")] == expected
                else:
                    assert cols is None
            edge = "-1200" if path.stem == "signed" and i else "1200"
            margins = section.find("w:pgMar", ns)
            assert all(margins.get(f"{{{W}}}"+side) == edge for side in ("top", "bottom"))
            size = section.find("w:pgSz", ns)
            assert [size.get(f"{{{W}}}"+k) for k in "wh"] == [str(width*20), "4320"]
            start = section.find("w:pgNumType", ns)
            assert (None if start is None else start.get(f"{{{W}}}start")) == ("7" if (shared or path.stem in WIDE) and i == 1 else None)
            ref, = section.findall("w:headerReference", ns)
            rel = rels[ref.get(f"{{{R}}}id")]
            assert rel.get("Type") == R+"/header"
            header = ET.fromstring(z.read("word/"+rel.get("Target")))
            assert header.find(".//w:t", ns).text == "Head"+"ABCD"[i]
            check_fields(header, ns)
        for row in doc.findall("w:body/w:p", ns):
            check_fields(row, ns)


def check_fields(node, ns):
    fields = [e.get(f"{{{W}}}instr", e.text).strip() for e in node.iter()
              if e.tag in (f"{{{W}}}fldSimple", f"{{{W}}}instrText")]
    assert fields == ["PAGE", "SECTIONPAGES", "NUMPAGES"], fields


def measure(name, path, *, native=False):
    import pymupdf
    from itertools import zip_longest

    expected = EXPECTED[name]
    anchors, differences, labels = [], [], []
    with pymupdf.open(path) as pdf:
        for n, (page, target) in enumerate(zip_longest(pdf, expected), 1):
            width = 600 if name in WIDE else 420 if name == "resize" and n == 2 else 360
            if page is None:
                assert native, (path, n, "missing page")
                differences.append(dict(page=n, expected=target, actual=None, expected_pt=[width, 216], actual_pt=None))
                continue
            words = page.get_text("words", sort=True)
            if name in FLOW and name != "flow-wrap":
                words.sort(key=lambda w: (not w[4].startswith("Head"), round(w[0]), w[1]))
            if name in ("variable", "variable-soft", "variable-long", "flow-wrap"):
                words.sort(key=lambda w: (not w[4].startswith("Head"), name != "flow-wrap" and w[4].startswith("Beta"),
                                          int(w[0] >= 168) + int(w[0] >= 419), round(w[1]), w[0]))
            actual = [word[4] for word in words]
            labels.extend(label.split("/")[0] for label in actual if not label.startswith("Head"))
            size = [round(page.rect.width, 2), round(page.rect.height, 2)]
            if actual != target or abs(size[0]-width) > .6 or abs(size[1]-216) > .6:
                assert native, (path, n, actual, target, size)
                differences.append(dict(page=n, expected=target, actual=actual, expected_pt=[width, 216], actual_pt=size))
            anchors.append([[w[4], round(w[0], 2), round(w[1], 2)] for w in words])
            if not native:
                if not target:
                    assert min(page.get_pixmap(colorspace=pymupdf.csGRAY).samples) == 255
                if name in MULTI:
                    dividers = {"flow-tracks": (168,419), "flow-wrap": (168,419), "flow-gaps": (202,386)}
                    for divider, x in enumerate(dividers.get(name, (209,391)), 1):
                        strip = page.get_pixmap(clip=(x-1, 61, x+1, 77), dpi=144, colorspace=pymupdf.csGRAY)
                        visible = min(strip.samples) < 180
                        assert visible == (divider < min(len(target)-1, 3)), (path, n, "column rule", x)
                rules = {
                    ("switch", 1): [(300, 78), (209, 114), (391, 114)],
                    ("unequal", 1): [(228, 78), (168, 114), (419, 114)],
                    ("different", 2): [(168, 60), (419, 60)],
                    ("variable-long", 1): [(168,60), (419,60)],
                    ("variable-long", 2): [(168,60), (419,60)],
                    ("variable-soft", 1): [(168, 60), (419, 60)],
                    ("variable", 1): [(168, 60), (419, 60)],
                }
                for x, top in rules.get((name, n), []):
                    line = page.get_pixmap(clip=(x-1, top+1, x+1, top+17), dpi=144, colorspace=pymupdf.csGRAY)
                    assert min(line.samples) < 180, (path, "missing separator", x, top)
                for i, (label, x, y) in enumerate(anchors[-1]):
                    top = 15 if i == 0 else 63 if name in MULTI else 63+18*(i-1)
                    left = 36+182*(i-1) if name in MULTI and i else 36
                    if name == "switch" and n == 1 and i:
                        left, top = [(36,63), (36,81), (312,81), (36,99), (312,99),
                                     (36,117), (218,117), (400,117), (36,135)][i-1]
                    if name == "unequal" and n == 1 and i:
                        left, top = [(36,63), (36,81), (240,81), (36,99), (240,99),
                                     (36,117), (174,117), (434,117), (36,135)][i-1]
                    if name == "different" and n == 2 and i:
                        left, top = [36,174,434][i-1], 63
                    if name in ("variable", "variable-soft", "variable-long") and i:
                        soft = name != "variable"
                        if i <= 3:
                            left, top = 36, 63+18*(i-1)
                        elif i <= (9 if soft else 6):
                            line, word = divmod(i-4, 2 if soft else 1)
                            left, top = 174+101.4*word, 63+18*line
                        elif i == len(target)-1:
                            left, top = 36, 117
                        else:
                            left, top = 434, 63+18*(i-len(target)+4)
                    if name in ("flow-wrap", "variable-long") and i and n == 1:
                        if i <= 5:
                            left, top = 36, 63+18*(i-1)
                        elif i <= 15:
                            line, word = divmod(i-6, 2)
                            # Arial kerns the 11 in Row11. The next word starts
                            # one space after the previous ink box.
                            left = words[i-1][2]+3.06 if word else 174
                            top = 63+18*line
                        else:
                            left, top = 434, 63+18*(i-16)
                    elif name in FLOW and i:
                        starts = {"flow-tracks": (36,174,434), "flow-wrap": (36,174,434), "flow-gaps": (36,208,404)}.get(name,(36,218,400))
                        if label.startswith("Row"):
                            offset = 5 if name in ("flow-offset", "flow-gaps") else -20 if name == "flow-wrap" else 0
                            column, line = divmod((int(label[3:].split("/")[0].rstrip("m"))+offset) % 15, 5)
                            left, top = starts[column], 63+18*line
                        else:
                            rows = sum(s.startswith("Row") for s in target)
                            column = i-1-rows+(rows+4)//5 if target[1].startswith("Row") else i-1
                            left = starts[column]
                    assert abs(x-left) < .6 and abs(y-top) < 3, (path, label, x, y)
    assert labels == [s.split("/")[0] for p in expected for s in p if not s.startswith("Head")], (path, labels)
    return dict(anchors_pt=anchors, differences=differences)


CONTROLS = {
    "missing-header": "shared", "missing-blank": "shared", "painted-blank": "shared",
    "swapped-pages": "shared", "missing-rule": "chain", "shifted-line": "flow-six",
    "missing-double-rule": "switch", "missing-unequal-rule": "unequal",
    "lost-continuation-rule": "flow-tracks", "wrong-restart": "flow-gaps",
    "shifted-wide-word": "flow-wrap", "stale-balanced-line": "variable-long",
}


def damage(name, pdf):
    if name == "lost-continuation-rule":
        pdf[1].draw_rect((417, 60, 421, 78), color=None, fill=(1,1,1))
    elif name in ("wrong-restart", "shifted-wide-word", "stale-balanced-line"):
        n, label, x = {"wrong-restart": (1,"Gamma/8/1/2",218),
                       "shifted-wide-word": (0,"Row06mmmmmmm",285),
                       "stale-balanced-line": (1,"Beta/7/1/2",48)}[name]
        page = pdf[n]
        rect, = page.search_for(label)
        page.add_redact_annot(rect)
        page.apply_redactions()
        page.insert_text((x, rect.y0+11), label, fontsize=10)
    elif name == "shifted-line":
        page = pdf[0]
        rect, = page.search_for("Row5/1/1/2")
        page.add_redact_annot(rect)
        page.apply_redactions()
        page.insert_text((226, 74), "Row5/1/1/2", fontsize=10)
    elif name == "missing-unequal-rule":
        pdf[0].draw_rect((417, 114, 421, 132), color=None, fill=(1, 1, 1))
    elif name == "missing-double-rule":
        pdf[0].draw_rect((298, 78, 302, 114), color=None, fill=(1, 1, 1))
    elif name == "missing-rule":
        pdf[0].draw_rect((389, 60, 393, 78), color=None, fill=(1, 1, 1))
    elif name == "swapped-pages":
        pdf.select([1, 0, 2, 3])
    elif name == "missing-blank":
        pdf.delete_page(2)
    elif name == "painted-blank":
        pdf[2].draw_rect((10, 10, 20, 20))
    else:
        page = pdf[1]
        rect, = page.search_for("HeadB/8/2/4")
        page.add_redact_annot(rect)
        page.apply_redactions()


def check_failure(name, path, error):
    if name == "lost-continuation-rule":
        assert error.args[0] == (path, 2, "column rule", 419), error
    if name == "wrong-restart":
        assert error.args[0][:3] == (path, "Gamma/8/1/2", 218), error
    if name == "shifted-wide-word":
        assert error.args[0][:3] == (path, "Row06mmmmmmm", 285), error
    if name == "stale-balanced-line":
        assert error.args[0][:3] == (path, "Beta/7/1/2", 48), error
    if name == "missing-unequal-rule":
        assert error.args[0] == (path, "missing separator", 419, 114), error
    if name == "missing-double-rule":
        assert error.args[0] == (path, "missing separator", 300, 78), error
    if name == "missing-rule":
        assert error.args[0] == (path, 1, "column rule", 391), error
    if name == "shifted-line":
        assert error.args[0][:3] == (path, "Row5/1/1/2", 226), error


if __name__ == "__main__":
    import print_probes
    print_probes.compare(tuple(EXPECTED), fixture, check_package, measure, controls=(CONTROLS, damage, check_failure))
