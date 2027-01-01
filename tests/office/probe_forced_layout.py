"""Physical column turns and shared footnotes in variable-width sections."""
import hashlib
import json
import subprocess
import sys
from functools import partial
from itertools import accumulate
from pathlib import Path
from tempfile import TemporaryDirectory

import print_probes
import probe_column_lines as lines
from writer_pagination import W, note_document, note_parts, note_section

# Widths, word counts between hard boundaries, reference indices, break types.
RULES = {"span":None, "fixed":"exact", "minimum":"atLeast"}
SPANS = {f"{prefix}-{side}":rule for prefix,rule in RULES.items() for side in ("left","right","label")}
SPANS["span-short"] = None
SIDE_ROWS = {"parallel":66}
for case in SPANS:
    SIDE_ROWS[case] = {"left":95, "right":66, "short":2, "label":1}[case.split("-")[1]]
# Every section uses 194 pt including the gutters. A narrow track takes
# one word per line, the 87 and 108 pt tracks take two, including a mark.
# A 194 pt single column takes four.
NARROW = (66,108)
WIDE = (108,66)
EQUAL = (87,87)
THREE = (154/3,)*3
SINGLE = (194,)
CONTINUOUS = {
    "single-first": ((SINGLE, NARROW), (40,130), (1,48,148)),
    "single-last": ((NARROW, SINGLE), (30,154), (1,48,180)),
    "single-between": ((NARROW, SINGLE, WIDE), (30,60,90), (1,60,170)),
    "single-both": ((SINGLE, NARROW, SINGLE), (40,45,90), (1,60,170)),
    "single-edge": ((SINGLE, NARROW), (168,30), (1,168,193)),
    "single-long": ((SINGLE, WIDE), (200,70), (1,184,260)),
    "single-equal": ((SINGLE, EQUAL), (40,154), (1,48,180)),
    "single-three": ((THREE, SINGLE), (30,154), (1,48,180)),
    "single-short": ((SINGLE, NARROW, SINGLE), (16,18,24), (1,18,55)),
    "small": ((NARROW, NARROW), (12,15), (2,14,24)),
    "flow": ((NARROW, NARROW), (30,130), (1,48,148)),
    "reverse-flow": ((WIDE, WIDE), (30,130), (1,48,148)),
    "flip": ((NARROW, WIDE), (30,130), (1,48,148)),
    "long": ((NARROW, NARROW), (150,210), (10,160,300)),
    "full": ((NARROW, NARROW), (129,30), (1,140,147)),
    "first-ref": ((NARROW, NARROW), (126,30), (1,126,140)),
    "blocks": ((NARROW, NARROW, NARROW), (30,45,90), (1,60,150)),
    "equal-first": ((EQUAL, NARROW), (40,130), (1,48,148)),
    "equal-last": ((NARROW, EQUAL), (30,154), (1,48,180)),
    "equal-both": ((EQUAL, NARROW, EQUAL), (40,45,90), (1,60,170)),
    "equal-between": ((NARROW, EQUAL, WIDE), (30,60,90), (1,60,170)),
    "equal-edge": ((EQUAL, NARROW), (168,30), (1,168,193)),
    "equal-three": ((NARROW, THREE), (30,130), (1,48,148)),
    "three-first": ((THREE, WIDE), (30,130), (1,48,148)),
    "equal-turn": ((EQUAL, NARROW), (108,90), (1,103,175)),
    "equal-twice": ((EQUAL, NARROW), (120,90), (1,103,175)),
}


def continuous_case(name, grids, lengths, marks):
    # A natural wrap precedes the first explicit turn. The next explicit
    # turn belongs to the second column of page two.
    forced = {"equal-turn": (96,), "equal-twice": (96,108)}.get(name, ())
    boundaries = list(accumulate(lengths))
    cuts = sorted((*forced, *boundaries))
    lengths = tuple(end-start for start, end in zip([0]+cuts[:-1], cuts, strict=True))
    turns = tuple("column" if x in forced else "continuous" for x in cuts[:-1])
    return grids[0], lengths, marks, turns


CASES = {
    **{name:continuous_case(name, *spec) for name,spec in CONTINUOUS.items()},
    **dict.fromkeys(SPANS, ((66,108), (129,), (1,50,88), ())),
    "manual": ((66,108), (8,112), (4,50,111), ("column",)),
    "joined": ((66,108), (8,112), (4,50,111), ("nextColumn",)),
    "spill": ((66,108), (140,50), (34,84,150), ("column",)),
    "boundary": ((66,108), (44,88), (42,80,129), ("column",)),
    "backwards": ((108,66), (12,72), (2,20,68), ("column",)),
    "balance": ((66,108,66), (8,75), (2,10,65), ("column",)),
    "mixed": ((66,108,66), (8,10,62), (5,10,70), ("column","nextColumn")),
    "nested": ((66,108), (129,), (1,50,88), ()),
    "kept-balance": ((66,108), (15,), (1,4,13), ()),
    "kept-half": ((66,108), (65,), (1,34,60), ()),
    "kept-text": ((66,108), (129,), (1,50,88), ()),
    "kept-flow": ((66,108), (150,), (4,50,132), ()),
    "deep-head": ((108,66), (129,), (1,50,88), ()),
    "parallel": ((66,108), (129,), (1,50,88), ()),
    "merged-head": ((66,108), (129,), (1,50,88), ()),
    "head-grid": ((66,108), (129,), (1,50,88), ()),
    "reverse-head": ((108,66), (129,), (1,50,88), ()),
    "long-grid": ((66,108), (129,), (1,50,88), ()),
    "grid": ((66,108), (150,), (4,50,132), ()),
    "narrow-grid": ((66,108), (150,), (40,44,132), ()),
    "wide-grid": ((108,66), (150,), (80,84,132), ()),
}
# A cantSplit row that fits a fresh track must move intact. A row taller
# than an entire track must still yield complete inner rows and footnotes.
KEPT = {"kept-nested": "nested", "kept-head": "deep-head", "kept-parallel": "parallel"}
CASES.update({name: CASES[base] for name, base in KEPT.items()})
CASES["kept-edge"] = CASES["narrow-grid"]
# The paragraph following each inner grid owns one word on its own line.
FRAMES = {"kept-balance":1, "kept-half":1, "kept-edge":1,
          "nested":1, "deep-head":2, "parallel":1, "span-short":1,
          **{prefix+"-left":1 for prefix in RULES}}
HEADERS = {"deep-head": 2, "head-grid": 2, "reverse-head": 2, "merged-head": 2}
TABLES = {**dict.fromkeys((*HEADERS, *FRAMES, *SPANS, "long-grid"), (0,94)),
          "kept-balance": (0,8), "kept-half": (0,58), "kept-text": (0,94), "kept-flow": (0,144),
          "grid": (0,8), "kept-edge": (40,46), "narrow-grid": (40,46), "wide-grid": (80,86)}
# 44 lines without notes. A pair of short notes leaves 42 on the
# whole sheet. The final fragment balances only after the last hard turn.
LAYOUT = {
    # Consecutive column counts are grouped by section on each sheet.
    "single-first": ((40,32,64), (12,22)),
    "single-last": ((10,20,128), (26,)),
    "single-between": ((10,20,60,34,17), (26,13)),
    "single-both": ((40,15,30,68), (22,)),
    "single-edge": ((168,), (10,20)),
    "single-long": ((172,), (28,48,22)),
    "single-equal": ((40,64,64), (14,12)),
    "single-three": ((10,10,10,128), (26,)),
    "single-short": ((16,6,12,24),),
    "equal-turn": ((86,10), (6,6,30,60)),
    "equal-twice": ((86,10), (12,12,30,60)),
    "equal-first": ((20,20,32,64), (12,22)),
    "equal-last": ((10,20,64,64), (14,12)),
    "equal-both": ((20,20,15,30,34,34), (12,10)),
    "equal-between": ((10,20,30,30,34,17), (26,13)),
    "equal-edge": ((84,84), (10,20)),
    "equal-three": ((10,20,32,32,32), (12,12,10)),
    "three-first": ((10,10,10,64,32), (24,10)),
    "small": ((4,8,5,10),),
    "flow": ((10,20,32,64), (12,22)),
    "reverse-flow": ((20,10,64,32), (24,10)),
    "flip": ((10,20,64,32), (24,10)),
    "long": ((43,86), (7,14,36,72), (34,68)),
    "full": ((43,86), (10,20)),
    "first-ref": ((42,84), (10,20)),
    "blocks": ((10,20,15,30,17,34), (13,26)),
    **dict.fromkeys(SPANS, ((42,42), (15,30))),
    "manual": ((8,84), (10,18)),
    "joined": ((8,84), (10,18)),
    "spill": ((42,84), (14,50)),
    "boundary": ((42,2), (30,58)),
    "backwards": ((12,42), (20,10)),
    "balance": ((8,50,25),),
    "mixed": ((8,10,42), (5,10,5)),
    "kept-balance": ((9,6),),
    "kept-half": ((31,34),),
    "kept-text": ((42,42), (15,30)),
    "kept-flow": ((42,84), (8,16)),
    "kept-edge": ((40,77), (11,22)),
    "nested": ((42,42), (15,30)),
    "deep-head": ((42,40), (26,21)),
    "parallel": ((42,42), (15,30)),
    "merged-head": ((42,40), (15,32)),
    "head-grid": ((42,40), (15,32)),
    "reverse-head": ((42,40), (26,21)),
    "long-grid": ((42,42), (15,30)),
    "grid": ((42,84), (8,16)),
    "narrow-grid": ((42,80), (10,18)),
    "wide-grid": ((82,42), (18,8)),
}
# These pairs differ only in the outer row property. Keep their geometry
# and independent layout expectations identical.
for name, base in KEPT.items():
    for spec in (FRAMES, HEADERS, TABLES, SIDE_ROWS, LAYOUT):
        if base in spec:
            spec[name] = spec[base]


def section_grids(case):
    if case not in CONTINUOUS:
        return None
    layouts, lengths, _ = CONTINUOUS[case]
    start = 0
    grids = []
    for widths, end in zip(layouts, accumulate(lengths), strict=True):
        grids.append(dict(first=f"X{start:05}", widths=widths, end=end))
        start = end
    return grids


def section(widths, kind):
    if widths == SINGLE:
        # Default first section vs an explicit return to one column.
        cols = '<w:cols w:num="1" w:space="400" w:sep="0"/>' if kind else ""
    elif len(set(widths)) == 1:
        cols = f'<w:cols w:num="{len(widths)}" w:space="400" w:sep="1"/>'
    else:
        tracks = "".join(f'<w:col w:w="{w*20}"' + (' w:space="400"' if i+1 < len(widths) else '') + '/>'
                         for i,w in enumerate(widths))
        cols = f'<w:cols w:num="{len(widths)}" w:sep="1" w:equalWidth="0">{tracks}</w:cols>'
    width = round(72 + sum(widths) + 20*(len(widths)-1))
    xml = note_section(cols).replace("8640", str(20*width)).replace("7200", "15840")
    return xml.replace("<w:pgSz", f'<w:type w:val="{kind}"/><w:pgSz') if kind else xml


def fixture(case, *, extra_notes=None):
    widths, lengths, marks, turns = CASES[case]
    paragraphs = []
    kind = None
    layouts = iter(CONTINUOUS[case][0][1:] if case in CONTINUOUS else ())
    spacing = '<w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>'

    def run(words):
        return ('<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
                f'<w:sz w:val="20"/></w:rPr><w:t xml:space="preserve">{words}</w:t></w:r>')

    def paragraph(start, end, extra=""):
        runs = []
        position = start
        for stop in [i+1 for i in marks if start <= i < end] + [end]:
            if stop == position:
                continue
            words = (" " if position != start else "") + " ".join(f"X{j:05}" for j in range(position,stop))
            runs.append(run(words))
            if stop-1 in marks:
                runs.append(f'<w:r><w:footnoteReference w:id="{marks.index(stop-1)+1}"/></w:r>')
            position = stop
        return f'<w:p><w:pPr>{spacing}{extra}</w:pPr>{"".join(runs)}</w:p>'

    start = 0
    if case in TABLES:
        begin, start = TABLES[case]
        if begin:
            paragraphs.append(paragraph(0, begin))
        merged = case == "merged-head"
        grid = '<w:gridCol w:w="1120"/><w:gridCol w:w="200"/>' if merged else '<w:gridCol w:w="1320"/>'

        def row(i):
            header = "<w:tblHeader/>" if i < HEADERS.get(case, 0) else ""
            props = tail = ""
            if merged and i < 3:
                # The final header cell extends into the first data row.
                mode = "restart" if not i else "continue"
                tail = (f'<w:tc><w:tcPr><w:vMerge w:val="{mode}"/></w:tcPr>'
                        f'<w:p><w:pPr>{spacing}</w:pPr></w:p></w:tc>')
            elif merged:
                props = '<w:tcPr><w:gridSpan w:val="2"/></w:tcPr>'
            return (f'<w:tr><w:trPr><w:cantSplit/>{header}</w:trPr>'
                    f'<w:tc>{props}{paragraph(i,i+1)}</w:tc>{tail}</w:tr>')

        margins = "".join(f'<w:{side} w:w="0" w:type="dxa"/>' for side in ("top","left","bottom","right"))

        def table(rows, columns='<w:gridCol w:w="1320"/>'):
            return ('<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblLayout w:type="fixed"/>'
                    f'<w:tblCellMar>{margins}</w:tblCellMar></w:tblPr><w:tblGrid>{columns}'
                    f'</w:tblGrid>{rows}</w:tbl>')

        def right(i):
            return f'<w:p><w:pPr>{spacing}</w:pPr>{run(f"Y{i:02}")}</w:p>'

        def neighbour():
            return table("".join(f'<w:tr><w:tc>{right(i)}</w:tc></w:tr>' for i in range(65))) + right(65)

        keep = "<w:trPr><w:cantSplit/></w:trPr>" if case.startswith("kept-") else ""
        if case in ("kept-text", "kept-flow"):
            content = paragraph(begin, start) if case == "kept-flow" else "".join(
                paragraph(i, i+1) for i in range(begin, start))
            body = table(f'<w:tr>{keep}<w:tc>{content}</w:tc></w:tr>')
        elif case not in SPANS or case in FRAMES:
            body = table("".join(row(i) for i in range(begin, start)), grid)
        if case in SIDE_ROWS:
            grid = '<w:gridCol w:w="880"/><w:gridCol w:w="440"/>'
        if case in SPANS:
            left = case in FRAMES
            if left:
                content = body + paragraph(start, start+1)
                start += 1
            else:
                content = neighbour() if case.endswith("-right") else right(0)

            rule = SPANS[case]
            height = f'<w:trPr><w:trHeight w:val="320" w:hRule="{rule}"/></w:trPr>' if rule else ""

            def merged_row(i):
                mode = "continue" if i else "restart"
                blocks = '<w:p/>' if i else content
                merge = f'<w:tc><w:tcPr><w:vMerge w:val="{mode}"/></w:tcPr>{blocks}</w:tc>'
                other = f'<w:tc>{right(i) if left else paragraph(i,i+1)}</w:tc>'
                return '<w:tr>' + height + (merge + other if left else other + merge) + '</w:tr>'

            body = table("".join(merged_row(i) for i in range(SIDE_ROWS[case] if left else start)), grid)
        else:
            for _ in range(FRAMES.get(case, 0)):
                cells = f'<w:tc>{body}{paragraph(start, start+1)}</w:tc>'
                start += 1
                if case.endswith("parallel"):
                    cells += f'<w:tc>{neighbour()}</w:tc>'
                body = table(f'<w:tr>{keep}{cells}</w:tr>',grid)
        paragraphs.append(body)
    for end, turn in zip(accumulate(lengths), (*turns, None), strict=True):
        extra = ""
        if turn not in (None, "column"):
            extra = section(widths, kind)
            kind = turn
            widths = next(layouts, widths)
        paragraphs.append(paragraph(start, end, extra))
        if turn == "column":
            paragraphs.append('<w:p><w:r><w:br w:type="column"/></w:r></w:p>')
        start = end
    return note_document("".join(paragraphs), [(i+1,f"Note{i}") for i in range(len(marks))],
                         section=section(widths,kind), blocks=extra_notes)


def check_package(path):
    check_document(path.stem, path.read_bytes())


def check_tables(case, doc, expected):
    tables = list(doc.iter(W+"tbl"))
    side = set()
    if case not in TABLES:
        assert not tables
        return side
    for i, table in enumerate(tables):
        props = table.find(W+"tblPr")
        width = props.find(W+"tblW")
        assert width.get(W+"type") == "pct" and width.get(W+"w") == "5000"
        assert props.find(W+"tblLayout").get(W+"type") == "fixed"
        margins = props.find(W+"tblCellMar")
        assert margins is not None and [m.tag for m in margins] == [
            W+side for side in ("top", "left", "bottom", "right")]
        assert all(m.get(W+"type") == "dxa" and m.get(W+"w") == "0" for m in margins)
        assert not table.findall(W+"tr/"+W+"tc/"+W+"tcPr/"+W+"tcMar")
        grid = [int(col.get(W+"w")) for col in table.find(W+"tblGrid")]
        widths = [880,440] if case in SIDE_ROWS else [1120,200] if case == "merged-head" else [1320]
        assert grid == (widths if not i else [1320])
    depth = FRAMES.get(case, 0)
    short = case.endswith("parallel") or case.endswith("-right")
    assert len(tables) == 1 + depth + int(short)

    def row_texts(table):
        return ["".join(t.text or "" for t in row.iter(W+"t")) for row in table.findall(W+"tr")]

    begin, end = TABLES[case]
    table = tables[0]
    rows = table.findall(W+"tr")

    def check_keep(row, level):
        keep = row.find(W+"trPr/"+W+"cantSplit")
        enabled = keep is not None and keep.get(W+"val", "1") in ("1", "true", "on")
        assert enabled == case.startswith("kept-"), ("cantSplit", level)

    if case in ("kept-text", "kept-flow"):
        row, = rows
        check_keep(row, 0)
        cell, = row.findall(W+"tc")
        texts = ["".join(t.text or "" for t in p.iter(W+"t")) for p in cell.findall(W+"p")]
        assert texts == ([" ".join(expected[begin:end])] if case == "kept-flow" else expected[begin:end])
        return side
    if short:
        cell = rows[0].findall(W+"tc")[1]
        assert [n.tag for n in cell if n.tag != W+"tcPr"] == [W+"tbl", W+"p"]
        side.update(cell.iter(W+"p"))
        assert len(side) == 66
        assert row_texts(cell.find(W+"tbl")) == [f"Y{i:02}" for i in range(65)]
        assert [t.text for t in cell.find(W+"p").iter(W+"t")] == ["Y65"]
    if case in SPANS:
        # Check the actual merge chain, including explicit empty continuations.
        column = 0 if depth else 1
        assert len(rows) == (SIDE_ROWS[case] if depth else end)
        for i, row in enumerate(rows):
            height = row.find(W+"trPr/"+W+"trHeight")
            if SPANS[case]:
                assert height is not None and height.get(W+"hRule") == SPANS[case]
                assert height.get(W+"val") == "320", ("row height", i)
            else:
                assert height is None
            cells = row.findall(W+"tc")
            assert len(cells) == 2
            for j, cell in enumerate(cells):
                merge = cell.find(W+"tcPr/"+W+"vMerge")
                if j != column:
                    assert merge is None
                else:
                    assert merge is not None and merge.get(W+"val", "continue") == ("continue" if i else "restart")
                    if i:
                        assert not list(cell.iter(W+"t"))
            if depth or (case.endswith("-label") and not i):
                side.update(cells[1].iter(W+"p"))
                assert [t.text for t in cells[1].iter(W+"t")] == [f"Y{i:02}"]
            if not depth:
                assert [t.text for t in cells[0].iter(W+"t")] == [expected[i]]
        assert len(side) == SIDE_ROWS[case]
        if not depth:
            return side
    for level in reversed(range(depth)):
        rows = table.findall(W+"tr")
        if case not in SPANS:
            assert len(rows) == 1
            check_keep(rows[0], level)
        cells = rows[0].findall(W+"tc")
        assert len(cells) == (2 if case in SIDE_ROWS else 1)
        assert [n.tag for n in cells[0] if n.tag != W+"tcPr"] == [W+"tbl", W+"p"]
        assert [t.text for t in cells[0].find(W+"p").iter(W+"t")] == [expected[end+level]]
        table, = cells[0].findall(W+"tbl")
    assert row_texts(table) == expected[begin:end]
    for i, row in enumerate(table.findall(W+"tr")):
        header = row.find(W+"trPr/"+W+"tblHeader")
        repeated = header is not None and header.get(W+"val", "1") in ("1","true","on")
        assert repeated == (i < HEADERS.get(case, 0)), ("header", i)
        if case != "merged-head":
            continue
        geometry = []
        for cell in row.findall(W+"tc"):
            span = cell.find(W+"tcPr/"+W+"gridSpan")
            merge = cell.find(W+"tcPr/"+W+"vMerge")
            geometry.append((1 if span is None else int(span.get(W+"val")),
                             None if merge is None else merge.get(W+"val", "continue")))
        expected_row = [(1,None), (1,"restart" if not i else "continue")] if i < 3 else [(2,None)]
        assert geometry == expected_row, ("merged row", i)
    return side


def check_document(case, data, edited=False, *, continuation=()):
    widths, lengths, marks, turns = CASES[case]
    expected = [f"X{i:05}" for i in range(sum(lengths))]
    if edited:
        expected[143 if case == "kept-flow" else 93] += "!"
    doc, ids, notes = note_parts(data, breaks=tuple(t for t in turns if t == "column"))
    assert [notes[i] for i in ids] == [["Note0", *continuation], ["Note1"], ["Note2"]]
    side = check_tables(case, doc, expected)
    sections = list(doc.iter(W+"sectPr"))
    kinds = [None, *(t for t in turns if t != "column")]
    layouts = CONTINUOUS[case][0] if case in CONTINUOUS else [widths]*len(kinds)
    for sect, kind, widths in zip(sections, kinds, layouts, strict=True):
        start = sect.find(W+"type")
        assert (start.get(W+"val") if start is not None else None) == kind
        cols = sect.find(W+"cols")
        if widths == SINGLE and kind is None:
            assert cols is None, "implicit single column changed"
        else:
            assert cols is not None and cols.get(W+"sep") == ("0" if widths == SINGLE else "1")
            if len(set(widths)) == 1:
                assert cols.get(W+"equalWidth", "1") == "1" and not len(cols)
                assert cols.get(W+"num") == str(len(widths)) and cols.get(W+"space") == "400"
            else:
                assert cols.get(W+"equalWidth") == "0"
                assert [int(c.get(W+"w")) for c in cols] == [20*w for w in widths]
                assert all(c.get(W+"space") == "400" for c in cols[:-1])
        size = sect.find(W+"pgSz")
        assert int(size.get(W+"w")) == 20*(72 + sum(widths) + 20*(len(widths)-1))
        assert size.get(W+"h") == "15840"
    words, refs, breaks = [], [], []
    section_turns = iter(kinds[1:])
    for paragraph in doc.iter(W+"p"):
        if paragraph.find(".//"+W+"t") is not None:
            spacing = paragraph.find(W+"pPr/"+W+"spacing")
            assert spacing.get(W+"lineRule") == "exact" and spacing.get(W+"line") == "320"
        text = ""
        for node in paragraph.iter():
            if node.tag == W+"t":
                text += node.text or ""
            elif node.tag == W+"footnoteReference":
                refs.append(len(words)+len(text.split())-1)
            elif node.tag == W+"br":
                assert not list(paragraph.iter(W+"t")), "column break folded into text"
                assert paragraph.find(W+"pPr/"+W+"sectPr") is None, "column break owns a section"
                breaks.append((len(words), "column"))
        if paragraph not in side:
            words.extend(text.split())
        if paragraph.find(W+"pPr/"+W+"sectPr") is not None:
            breaks.append((len(words), next(section_turns, None)))
    assert words == expected
    assert tuple(refs) == marks
    assert breaks == list(zip(accumulate(lengths[:-1]), turns, strict=True))


def header_copy(widths, page, tokens, native, differences):
    # The table continues once in each direction. Only the original
    # reference increments the note number and owns a footer.
    column = 1 if page == 1 else 0
    start = 36 + (widths[0]+20)*column
    labels = [w for w in tokens if w[4].startswith("X") and abs(w[0]-start)<1 and w[1]<63]
    assert [w[4][:6] for w in labels] == ["X00000", "X00001"], ("repeated rows", page)
    for row, word in enumerate(labels):
        if abs(word[1]-38-16*row)>1:
            assert native, ("repeated row position", page)
            differences.add("line position")
        tokens.remove(word)
    assert labels[0][4] == "X00000"
    if labels[1][4] != "X000015":
        assert native and labels[1][4] == "X00001", ("repeated reference", page)
        differences.add("missing repeated reference")
    prefixes = [0,0]
    prefixes[column] = len(labels)
    # The repeated link on page two must still resolve to page one.
    return tokens, prefixes, [(column, 1, 1)]


def parallel_cells(case, page, tokens, native, differences):
    labels = [w for w in tokens if w[4].startswith("Y")]
    # The left cell occupies two thirds of each real track. In span-short
    # the two tall outer rows each start at the top of a different track.
    count = SIDE_ROWS[case]
    split = 1 if case == "span-short" else 42
    # In span-left, Y and X are paired through the last outer row.
    # Check the pairing even when an external reader chooses a different break.
    if case.endswith("-left"):
        indices = [int(w[4][1:6]) for w in tokens if w[4].startswith("X")]
        start, end = indices[0], min(count, indices[-1]+1)
    else:
        start, end = (0, count) if page == 1 else (0, 0)
    assert [w[4] for w in labels] == [f"Y{i:02}" for i in range(start,end)], ("parallel labels", page)
    for i, word in enumerate(labels):
        x, row = (80,i) if i < split else (194,i-split)
        if abs(word[0]-x) > 1 or abs(word[1]-38-16*row)>1:
            assert native, ("parallel position", page, i)
            differences.add("parallel position")
    return [w for w in tokens if not w[4].startswith("Y")], [0,0], []


def clipped_merge(case, path):
    """Identify two specific LibreOffice losses without accepting arbitrary gaps."""
    import pymupdf

    left = case == "fixed-left"
    with pymupdf.open(path) as pdf:
        pages = [page.get_text("words") for page in pdf]
    assert len(pages) == 2
    if sum(w[4].startswith("X" if left else "Y") for page in pages for w in page) == (129 if left else 66):
        return None  # An intact table still has to pass the regular reader checks.

    refs = {1:1} if left else {1:1, 50:2, 88:1}
    footers = ([["1Note0","2Note1","3Note2"],[]] if left else [["1Note0","2Note1"],["1Note2"]])
    for number, words in enumerate(pages):
        def check(tag, expected):
            items = [w for w in words if w[4].startswith(tag)]
            for w, (label, x, row) in zip(items, expected, strict=True):
                assert w[4] == label and abs(w[0]-x) < 1 and abs(w[1]-40-16*row) < 1, (path,w,label)

        if left:
            indices = [*range(43),94] if not number else range(95,129)
            side = range(85) if not number else range(85,95)
        else:
            indices = range(85) if not number else range(85,129)
            side = [*range(43),65] if not number else []
        offset = 10 if left and number else 0
        check("X", [(f"X{i:05}{refs.get(i,'')}", 36 if j < 43 else 122, j%43+offset)
                    for j,i in enumerate(indices)])
        check("Y", [(f"Y{i:02}", 80 if j < 43 else 194, j%43) for j,i in enumerate(side)])
        rest = [w for w in words if not w[4].startswith(("X","Y"))]
        for j, (word, label) in enumerate(zip(rest, footers[number], strict=True)):
            x = 122 if j else 36
            y = 727.5 if left and j == 1 else 741
            assert word[4] == label and abs(word[0]-x) < 1 and abs(word[1]-y) < 1, (path,word,label)
    loss = "missing X00043-X00093" if left else "missing Y43-Y64"
    differences = ["column footer", "column lengths", "line position", "numbering", "parallel position", loss]
    if left:
        differences.append("missing references 1 and 2")
    return dict(anchors_pt=dict(columns=[[43,1],[34,0]] if left else [[43,42],[43,1]],
                                references=[(j,1+int(i>=85),n) for j,(i,n) in enumerate(refs.items())],
                                notes=[(int(t[-1]),pg,int(t[0])) for pg,row in enumerate(footers,1) for t in row],
                                links=[]), differences=sorted(differences))


FIXED = ("fixed-left", "fixed-right")


def measure(case, path, *, native=False, edited=False):
    if edited:
        assert not native and case in FIXED
    if native and case in FIXED:
        clipped = clipped_merge(case, path)
        if clipped:
            return clipped
    widths, lengths, marks, _ = CASES[case]
    detached = None
    if case == "joined":
        # LibreOffice 26.8 moves the first joined note to the second sheet.
        detached = ([(0,1,0), (1,2,1), (2,2,2)], [(0,2,0), (1,2,1), (2,2,2)])
    sections = None
    reader_pages = None
    if case in CONTINUOUS:
        sections = [(grid["end"], grid["widths"]) for grid in section_grids(case)]
        # On 26.8.3.1 the first reference stays on page one but its
        # definition moves to page two. The following section ends later.
        if case in ("first-ref", "full", "long"):
            reader_pages = len(LAYOUT[case]) + 1
            last = (2,4,1) if case == "long" else (2,3,2)
            detached = ([(0,1,0), (1,3,1), last], [(0,2,0), (1,3,1), last])
        elif case in ("equal-turn", "equal-twice", "single-long"):
            # The last note follows its reference onto an extra sheet.
            reader_pages = 3
    parts = partial(header_copy, widths) if case in HEADERS else None
    if case in SIDE_ROWS:
        parts = partial(parallel_cells, case)
    begin, end = TABLES.get(case, (0,0))
    return lines.measure_pages(widths, sum(lengths), marks, LAYOUT[case], path, native,
                               table_parts=parts, edit_at=93 if edited else None,
                               cells=() if case == "kept-flow" else range(begin, end+FRAMES.get(case,0)),
                               sections=sections, reader_pages=reader_pages,
                               reader_notes=detached)


CONTROLS = {"third-rule":"equal-three", "missing-rule":"flip", "missing-section":"flip", "swapped-footers":"small",
            "wrong-note":"joined", "footer":"mixed", "overprint":"spill",
            "lost-header":"reverse-head", "wrong-repeat":"merged-head", "lost-neighbour":"parallel",
            "lost-left":"fixed-left", "lost-right":"fixed-right",
            "lost-paragraph":"kept-text", "lost-half":"kept-half", "lost-edge":"kept-edge",
            "lost-flow":"kept-flow"}


def check_prints(folder):
    import pymupdf

    print_probes.check_pages(folder, CASES)
    # With no room for an intact outer row, keeping it cannot discard
    # content or change any of the inner rows, repetition or footer.
    for name, base in KEPT.items():
        assert print_probes.pages(folder/(name+"-original.pdf")) == print_probes.pages(
            folder/(base+"-original.pdf")), ("forced split", name)
    # At 16 pt exact, minimum and natural row heights match. Footer text can
    # occur at a different point in the PDF stream after leaving the clip.
    for case, rule in SPANS.items():
        if not rule:
            continue
        variant = folder/(case+"-original.pdf")
        auto = "span-"+case.split("-")[1]
        if rule == "atLeast":
            lo = folder.parent
            assert print_probes.pages(lo/(case+".pdf")) == print_probes.pages(lo/(auto+".pdf")), case
        with pymupdf.open(variant) as a, pymupdf.open(folder/(auto+"-original.pdf")) as b:
            for x, y in zip(a, b, strict=True):
                assert x.rect == y.rect
                assert sorted(w[:5] for w in x.get_text("words")) == sorted(w[:5] for w in y.get_text("words")), case
                assert x.get_pixmap().samples == y.get_pixmap().samples, (case, x.number, "pixels")
    # Compare each reader against itself even when the two disagree.
    for name in CASES:
        file = name + ".pdf"
        before = print_probes.pages(folder.parent/file)
        after = print_probes.pages(folder/file)
        assert before == after, ("LibreOffice layout changed after export", name)


def check_edit(before, after, case):
    import pymupdf

    # An exclamation mark is an edit, never a digit of a footnote label.
    # Only its word's right edge may change. Preserve the other text boxes.
    def links(page):
        return [(a["kind"], a["from"], a.get("page"), a.get("to"), a.get("nameddest"))
                for a in page.get_links()]

    edits = 0
    with pymupdf.open(before) as source, pymupdf.open(after) as result:
        for page, (a, b) in enumerate(zip(source, result, strict=True), 1):
            assert a.rect == b.rect
            assert links(a) == links(b), (after, page, "note targets")
            for word, saved in zip(a.get_text("words"), b.get_text("words"), strict=True):
                if word[4] == ("X00143" if case == "kept-flow" else "X00093"):
                    assert page == 2 and saved[4] == word[4]+"!" and saved[2] > word[2], (after, saved)
                    assert saved[:2] == word[:2] and saved[3] == word[3]
                    edits += 1
                else:
                    assert word[:5] == saved[:5], (after, word, saved)
    assert edits == 1, (after, edits)


def word_edits(folder):
    """Pass the exact edited packages checked by both the SDK and the UNO reader to Word."""
    from browser_inputs import BROWSERS
    from schema.verify import check_sdk

    root = folder/"browser-edits"
    report = json.loads((root/"report.json").read_bytes())
    assert report["baseline"] == print_probes.digest(folder/"report.json")
    checked = report["sdk"][:len(report["renders"])]
    seen = set()
    for case in FIXED:
        for project in BROWSERS:
            stem = report["sources"][project+"/"+case]
            assert stem in (case, project+"-"+case)
            if stem in seen:
                continue
            seen.add(stem)
            path = root/(stem+".docx")
            item, = [entry for entry in checked if entry["name"] == path.name]
            assert not check_sdk(item)
            assert item["sha256"] == print_probes.digest(path) == report["merged_cells"][stem]["docx"]
            check_document(case, path.read_bytes(), edited=True)
            yield dict(phase="browser-edits", name=stem, case=case, sha256=item["sha256"])


def browser_edits(folder, report, soffice, dotnet, verify, uno_python):
    import merge_readback
    import browser_inputs as browser
    from schema.verify import sdk

    if not __debug__:
        raise RuntimeError("Browser comparison requires assertions")
    archive = json.loads((folder/"report.json").read_bytes())
    raw = report.read_bytes()
    report = json.loads(raw)
    assert not report.get("errors")
    inputs = browser.Inputs()
    run = {"sha256": hashlib.sha256(raw).hexdigest()}
    expected = {(project, "Writer columns preserve table rows "+case):case
                for project in browser.BROWSERS for case in browser.COLUMN_TABLES}
    docs, cases, sources = {}, {}, {}
    for spec, test, parents in browser.tests(report):
        project = test["projectName"]
        key = browser.match_workflow(project, spec["title"])
        if key not in expected:
            continue
        case = expected[key]
        inputs.collect(run, report["config"], spec, test, parents)
        [result] = test["results"]
        data = browser.body(result["attachments"], case+"-edited.docx")
        # Only share expensive rendering for byte-identical downloads of
        # the same case. Retain both browser identities in the evidence.
        stem = case if case not in docs or docs[case] == data else project+"-"+case
        docs[stem], cases[stem] = data, case
        sources[project+"/"+case] = stem
    assert inputs.expected == inputs.observed and set(inputs.observed) == set(expected)
    root = folder/"browser-edits"
    output = root/"report.json"
    if verify:
        saved = json.loads(output.read_bytes())
        checks = saved["sdk"]
    else:
        version = subprocess.check_output([soffice, "--version"], timeout=30).decode().strip()
        assert version == archive["reader"]
        root.mkdir()
        paths = [root/(stem+".docx") for stem in docs]
        for path in paths:
            path.write_bytes(docs[path.stem])
        print_probes.print_probes(root, paths)
        with TemporaryDirectory(dir=root) as tmp:
            checks = sdk(dotnet, Path(tmp), paths+[root/"syntra"/p.name for p in paths])
        print_probes.convert(soffice, root, root, paths)

    observed = dict(playwright=run["sha256"], baseline=print_probes.digest(folder/"report.json"),
                    reader=archive["reader"], sources=sources, sdk=checks,
                    syntra=print_probes.evidence(root), renders={})

    def check_download(path):
        check_document(cases[path.stem], path.read_bytes(), edited=True)

    for phase, _, stem, _ in print_probes.checked_inputs(root, checks, docs, docs.__getitem__, check_download):
        case = cases[stem]
        baseline = folder/"syntra"/(case+"-reopened.pdf")
        assert print_probes.digest(baseline) == archive["cases"][case]["reopened"]["sha256"]
        pdf = root/"syntra"/f"{stem}-{phase}.pdf"
        check_edit(baseline, pdf, case)
        observed["renders"].setdefault(stem, {})[phase] = print_probes.digest(pdf)
    print_probes.check_pages(root/"syntra", docs)

    hidden = []
    for stem, case in cases.items():
        baseline = folder/"syntra"/(case+".pdf")
        before = archive["cases"][case]["lo_reopened"]
        assert print_probes.digest(baseline) == before["sha256"]
        pdf = root/(stem+".pdf")
        if case == "fixed-left" and "missing X00043-X00093" in before["differences"]:
            assert clipped_merge(case, pdf) == clipped_merge(case, baseline)
            assert print_probes.pages(pdf) == print_probes.pages(baseline)
            hidden.append(stem)
        else:
            check_edit(baseline, pdf, case)
        observed["renders"][stem]["libreoffice"] = print_probes.digest(pdf)
    observed["hidden_in_libreoffice"] = hidden
    merged = {case+"-"+stage:(case, False, directory/(case+".docx"))
              for stage, directory, case, _ in print_probes.checked_inputs(
                  folder, archive["sdk"], CASES, fixture, check_package) if case in FIXED}
    merged.update({stem:(case, True, root/(stem+".docx")) for stem, case in cases.items() if case in FIXED})
    observed["merged_cells"] = merge_readback.observe(
        root/"merged", merged, archive["reader"], None if verify else uno_python, soffice, measure, check_edit)
    if verify:
        assert observed == saved, "Browser edit evidence changed"
    else:
        output.write_text(json.dumps(observed, indent=2), encoding="utf8")
    print("Verified", len(sources), "browser edits,", len(docs), "distinct packages")
    if hidden:
        print("LibreOffice did not display the edited row:", ", ".join(hidden))


if __name__ == "__main__" and sys.argv[1:2] == ["--browser-edits"]:
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("report", type=Path)
    parser.add_argument("--soffice", default="soffice")
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--verify", action="store_true")
    parser.add_argument("--uno-python")
    args = parser.parse_args(sys.argv[2:])
    if not args.verify and not args.uno_python:
        parser.error("Pass --uno-python to inspect merged cells before printing")
    browser_edits(args.folder.resolve(), args.report, args.soffice, args.dotnet, args.verify, args.uno_python)
elif __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS, lines.damage, lines.check_failure),
                         max_passes={**dict.fromkeys(TABLES, 3), **dict.fromkeys(CONTINUOUS, 5)},
                         check_prints=check_prints, word_edits=word_edits, word_expectations=section_grids)
