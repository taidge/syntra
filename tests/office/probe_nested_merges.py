"""Nested vertical merges beside text, with footnotes restarting on each sheet."""
import sys

import pymupdf

import print_probes
from repacked_pages import FIXTURES

sys.path.insert(0, str(FIXTURES.parent))
from writer_pagination import W, note_document, note_paragraph, note_parts
from probe_row_groups import joined

# Left-to-right stories in a single inner row. Peer and More can end
# on either side of the last Row page. In owners, Peer also owns a note.
STORIES = {
    "text": {"Row":40},
    "paragraph": {"Row":40},
    "two": {"Row":40, "Peer":1},
    "reverse": {"Peer":1, "Row":40},
    "owners": {"Row":40, "Peer":40},
    "pair": {"Row":40, "Peer":27},
    "pair-paragraph": {"Row":40, "Peer":27},
    "right": {"Peer":27, "Row":40},
    "triple": {"Row":40, "Peer":27, "More":20},
    "wide": {"Row":40, "Peer":52},
    "header": {"Row":40, "Peer":27},
}
# Rows, preceding lines, note owners, repeated heading.
CASES = {
    **{name:(40, 0, (1, 14, 28), name == "header") for name in STORIES},
    "tall": (40, 0, (1, 14, 28), False),
    "tight": (15, 0, (1, 4, 14), False),
    "fit": (11, 9, (1, 4, 8), False),
    "repeat": (40, 0, (1, 14, 28), True),
}


def targets_for(case):
    if case == "owners":
        return ["Row01", "Row28", "Peer14"]
    return [f"Row{i:02}" for i in CASES[case][2]]


def word_range(case):
    # Word exposes table text in XML order. A note reference and a manual
    # line break have distinct control characters in Range.Text.
    count, _, _, header = CASES[case]
    stories = STORIES.get(case)
    targets = targets_for(case)
    words = []
    if header:
        words.extend(["Head0", "Head1"] if stories else ["Head", "Value"])
    if not stories:
        words.append("Key")
    for label, length in (stories or {"Row":count}).items():
        lines = [f"{label}{i:02}" for i in range(length)]
        lines = [s+"\x02" if s in targets else s for s in lines]
        if label == "Row" and case.endswith("paragraph"):
            words.append("\x0b".join(lines))
        else:
            words.extend(lines)
    words.append("End")
    words.extend(f"Side{i:02}" for i in range(min(count, 26)))
    return words


def fixture(case):
    count, intro, _, header = CASES[case]

    def table(rows, columns):
        margins = "".join(f'<w:{edge} w:w="0" w:type="dxa"/>' for edge in ("top","left","bottom","right"))
        grid = "".join(f'<w:gridCol w:w="{width}"/>' for width in columns)
        return ('<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblLayout w:type="fixed"/>'
                f'<w:tblCellMar>{margins}</w:tblCellMar></w:tblPr><w:tblGrid>'
                f'{grid}</w:tblGrid>{rows}</w:tbl>')

    # The third XML reference in owners is read before the second on the page.
    targets = targets_for(case)

    def line(label):
        return note_paragraph(label, targets.index(label)+1 if label in targets else None)

    lines = [line(f"Row{i:02}") for i in range(count)]
    if case in STORIES:
        if case.endswith("paragraph"):
            lines = joined(lines)
        cells = []
        for label, length in STORIES[case].items():
            body = lines if label == "Row" else [line(f"{label}{i:02}") for i in range(length)]
            cells.append("<w:tc>"+"".join(body)+"</w:tc>")
        rows = ""
        if header:
            heads = "".join(f'<w:tc>{note_paragraph(f"Head{i}")}</w:tc>' for i in range(len(cells)))
            rows = f'<w:tr><w:trPr><w:tblHeader/></w:trPr>{heads}</w:tr>'
        inner = table(rows+"<w:tr>"+"".join(cells)+"</w:tr>", [3600//len(cells)]*len(cells))
    else:
        rows = ""
        if header:
            rows += ('<w:tr><w:trPr><w:tblHeader/></w:trPr>'
                     f'<w:tc>{note_paragraph("Head")}</w:tc><w:tc>{note_paragraph("Value")}</w:tc></w:tr>')
        for i, content in enumerate(lines):
            merge = "continue" if i else "restart"
            key = "<w:p/>" if i else note_paragraph("Key")
            rows += (f'<w:tr><w:tc><w:tcPr><w:vMerge w:val="{merge}"/><w:shd w:val="clear" w:fill="99CCFF"/>'
                     f'</w:tcPr>{key}</w:tc><w:tc>{content}</w:tc></w:tr>')
        inner = table(rows, [1800,1800])
    left = inner + note_paragraph("End")
    right = "".join(note_paragraph(f"Side{i:02}") for i in range(min(count, 26)))
    outer = table(f"<w:tr><w:tc>{left}</w:tc><w:tc>{right}</w:tc></w:tr>", [3600,3600])
    before = "".join(note_paragraph(f"Intro{i:02}") for i in range(intro))
    after = "".join(note_paragraph(f"Tail{i:02}") for i in range(34))
    return note_document(before+outer+after, [(i+1, f"Note{i}") for i in range(3)])


def check_package(path):
    count, intro, marks, header = CASES[path.stem]
    stories = STORIES.get(path.stem)
    breaks = count-1 if path.stem.endswith("paragraph") else 0
    doc, ids, definitions = note_parts(path.read_bytes(), breaks=(None,)*breaks)
    assert [definitions[key] for key in ids] == [[f"Note{i}"] for i in range(3)]
    body = doc.find(W+"body")
    outer, inner = doc.iter(W+"tbl")
    assert outer is body[intro]
    outer_row, = outer.findall(W+"tr")
    left, right = outer_row.findall(W+"tc")
    assert left.find(W+"tbl") is inner
    columns = len(stories) if stories else 2
    for table, widths in ((outer, [3600,3600]), (inner, [3600//columns]*columns)):
        assert [int(col.get(W+"w")) for col in table.find(W+"tblGrid")] == widths
    rows = inner.findall(W+"tr")
    assert len(rows) == (1 if stories else count) + header
    assert [row.find(W+"trPr/"+W+"tblHeader") is not None for row in rows] == [True]*header + [False]*(len(rows)-header)

    def labels(node):
        return ["".join(t.text or "" for t in p.iter(W+"t")) for p in node.findall(W+"p")]

    assert labels(body) == [f"Intro{i:02}" for i in range(intro)] + [f"Tail{i:02}" for i in range(34)]
    assert labels(right) == [f"Side{i:02}" for i in range(min(count,26))]
    assert labels(left) == ["End"]
    if stories:
        if header:
            assert [labels(c) for c in rows[0].findall(W+"tc")] == [[f"Head{i}"] for i in range(columns)]
        cells = rows[-1].findall(W+"tc")
        assert len(cells) == columns and not list(inner.iter(W+"vMerge"))
        targets = targets_for(path.stem)
        for cell, (label, length) in zip(cells, stories.items(), strict=True):
            expected = [f"{label}{i:02}" for i in range(length)]
            assert labels(cell) == (["".join(expected)] if label == "Row" and breaks else expected)
            lines = []
            for para in cell.findall(W+"p"):
                lines.append("")
                for node in para.iter():
                    if node.tag == W+"br":
                        lines.append("")
                    elif node.tag == W+"t":
                        lines[-1] += node.text or ""
                    elif node.tag == W+"footnoteReference":
                        lines[-1] += "#"+node.get(W+"id")
            assert lines == [s+("#"+ids[targets.index(s)] if s in targets else "") for s in expected]
        return
    if header:
        assert [labels(cell) for cell in rows[0].findall(W+"tc")] == [["Head"], ["Value"]]
    for i, row in enumerate(rows[int(header):]):
        key, value = row.findall(W+"tc")
        assert labels(key) == ["" if i else "Key"]
        assert labels(value) == [f"Row{i:02}"]
        props = key.find(W+"tcPr")
        merge, = props.findall(W+"vMerge")
        assert merge.get(W+"val", "continue") == ("continue" if i else "restart")
        fill = props.find(W+"shd")
        assert fill is not None and fill.get(W+"fill").upper() == "99CCFF", ("fill", i)
        assert [ref.get(W+"id") for ref in value.iter(W+"footnoteReference")] == (
            [ids[marks.index(i)]] if i in marks else [])


# Each page records data rows, adjacent paragraphs and following body lines.
# A header costs one 16pt line, as does the last paragraph below the grid.
PLAN = {
    "wide": [(15,15,0), (16,11,0), (9,0,0), (0,0,12), (0,0,17), (0,0,5)],
    "tall": [(15,15,0), (16,11,0), (9,0,7), (0,0,17), (0,0,10)],
    "repeat": [(14,14,0), (14,12,0), (12,0,2), (0,0,17), (0,0,15)],
    "tight": [(14,14,0), (1,1,14), (0,0,17), (0,0,3)],
    "fit": [(0,0,0), (11,11,2), (0,0,17), (0,0,15)],
}
# LO 26.8.3 can split a fitting merge or separate a note from its owner.
LO_PLAN = {
    "owners": [(16,16,0), (15,10,0), (9,0,7), (0,0,17), (0,0,10)],
    "repeat": [(15,16,0), (14,10,0), (11,0,4), (0,0,17), (0,0,13)],
    "tight": [(15,15,0), (0,0,15), (0,0,17), (0,0,2)],
    "fit": [(6,6,0), (5,5,10), (0,0,17), (0,0,7)],
}


def measure(case, path, *, native=False):
    count, intro, marks, header = CASES[case]
    stories = STORIES.get(case)
    shape = "repeat" if case == "header" else case
    plan = PLAN.get(shape, PLAN["tall"])
    targets = targets_for(case)
    differences = []
    refs, notes = [], []
    row = side = tail = inner = 0
    with pymupdf.open(path) as pdf:
        assert len(pdf) == len(plan), "pages"
        words = [page.get_text("words") for page in pdf]
        first = 5
        if native and any(w[4] == "Row011" for page in words for w in page):
            first = 1
            differences.append("numbering")
        if native and shape in LO_PLAN and sum(w[4].startswith("Row") for w in words[0]) == LO_PLAN[shape][0][0]:
            plan = LO_PLAN[shape]
            differences.append("split fitting merge" if case == "fit" else "detached note")
        detached = {"repeat":1, "tight":2, "owners":2}.get(shape) if "detached note" in differences else None
        continuous = native and any(w[4] == f"Row{marks[-1]:02}{first+2}" for w in words[1])
        if continuous:
            differences.append("no page restart")
        for page, raw, (rows, sides, tails) in zip(pdf, words, plan, strict=True):
            assert abs(page.rect.width-432) < 1 and abs(page.rect.height-360) < 1
            sheet = page.number
            tokens = {w[4]: w[:4] for w in raw}
            assert len(tokens) == len(raw), "duplicate"
            pix = page.get_pixmap()

            def locate(label, x, j, marked=False):
                assert label in tokens, ("missing", sheet, label)
                box = tokens.pop(label)
                top = (39.45 if marked else 40.55) if native else 37.25
                assert abs(box[0]-x) < 1 and abs(box[1]-top-j*16) < 1, ("position", sheet, label, box)
                return box

            lead = intro if sheet == 0 else 0
            for i in range(lead):
                locate(f"Intro{i:02}", 36, i)
            for i in range(sides):
                locate(f"Side{side+i:02}", 216, lead+i)
            side += sides
            marked = []
            advance = (15,16,17,4,0,0)[sheet] if case == "wide" else rows
            y = lead
            if header and rows:
                locate("Head0" if stories else "Head", 36, y)
                locate("Head1" if stories else "Value", 126, y)
                y += 1
            if not stories and rows and not row:
                locate("Key", 36, y)
            row_x = 126
            if stories:
                for col, (label, length) in enumerate(stories.items()):
                    x = 36 + col * (180 / len(stories))
                    if label == "Row":
                        row_x = x
                    else:
                        for i in range(inner, min(inner+advance, length)):
                            name = f"{label}{i:02}"
                            if name in targets:
                                marked.append((y+i-inner, name, x))
                            else:
                                locate(name, x, y+i-inner)
            number = first + (len(refs) if continuous else 0)
            links = []
            for i in range(row, row+rows):
                label = f"Row{i:02}"
                if label in targets:
                    marked.append((y,label,row_x))
                else:
                    locate(label, row_x, y)
                if not stories:
                    color = pix.pixel(100, 43+16*y)
                    assert color == (153,204,255), ("fill", sheet, i, color)
                y += 1
            for line, label, x in sorted(marked):
                index = targets.index(label)
                box = locate(label+str(number), x, line, True)
                refs.append((index, sheet, number))
                links.append((f"writer-footnote-{index+1}", box))
                number += 1
            row += rows
            inner += advance
            y += advance-rows
            total = max(stories.values()) if stories else count
            if inner == total and not tail and not (sheet == 0 and detached == 2):
                locate("End", 36, y)
                y += 1
            for i in range(tails):
                locate(f"Tail{tail+i:02}", 36, y+i)
            tail += tails
            foot = [(i, n) for i, p, n in refs if p+int(i == detached) == sheet]
            if detached == 2 and case == "owners" and sheet == 1 and f"{first+2}Note1" in tokens:
                # Writer 26.8 placed the later numbered note above the
                # detached one, matching XML order instead of marker order.
                if tokens[f"{first+2}Note1"][1] < tokens.get(f"{first+1}Note2", (0,0))[1]:
                    foot.reverse()
                    differences.append("note order")
            for j, (i, n) in enumerate(foot):
                notes.append((i, sheet, n))
                top = (309 if native else 305.5) - (len(foot)-j-1)*(13.45 if native else 16)
                for label in ([f"{n}Note{i}"] if native else [str(n), f"Note{i}"]):
                    assert label in tokens and abs(tokens.pop(label)[1]-top) < 1, ("note", sheet, label)
            assert not tokens, ("unexpected", sheet, tokens)
            if not native and sys.argv[1:2] != ["--word"]:
                actual = page.get_links()
                assert len(actual) == len(links), "links"
                for link, (dest, box) in zip(actual, links, strict=True):
                    assert (link.get("page"), link.get("nameddest")) == (sheet, dest), "links"
                    assert box[0] < link["from"].x0 < box[2] and abs(link["from"].y0-box[1]) < 1, "marker"
    assert (row,side,tail) == (count,min(count,26),34)
    assert len(refs) == len(notes) == 3 and (detached is not None or refs == notes)
    return dict(anchors_pt=dict(lines=plan, references=refs, notes=notes), differences=differences)


CONTROLS = {"peer":"pair", "end":"wide", "owner":"owners", "third":"triple", "fill":"tall", "side":"fit", "header":"repeat", "link":"tight", "note":"repeat"}


def damage(name, pdf):
    page = pdf[1]
    if name == "owner":
        page = pdf[0]
        pdf.xref_set_key(page.get_links()[1]["xref"], "Dest", "/writer-footnote-2")
    elif name == "fill":
        page.draw_rect((92, 36, 112, 50), color=None, fill=(1,1,1))
    elif name == "link":
        pdf.xref_set_key(page.get_links()[0]["xref"], "Dest", "/writer-footnote-1")
    else:
        if name == "end":
            page = pdf[3]
        label = {"side":"Side09", "header":"Head", "note":"Note1",
                 "peer":"Peer20", "end":"End", "third":"More17"}[name]
        rect, = page.search_for(label)
        page.add_redact_annot(rect)
        page.apply_redactions()


def check_failure(name, path, error):
    reason, = error.args
    expected = {"fill":"fill", "link":"links", "owner":"links", "note":"note"}.get(name, "missing")
    assert (reason[0] if isinstance(reason, tuple) else reason) == expected, (path, error)


def check_prints(folder):
    print_probes.check_pages(folder, CASES)
    for left, right in (("text","paragraph"), ("pair","pair-paragraph")):
        assert print_probes.pages(folder/f"{left}-original.pdf") == print_probes.pages(folder/f"{right}-original.pdf")
    for case in CASES:
        path = folder/(case+".pdf")
        assert print_probes.pages(path) == print_probes.pages(folder.parent/path.name), case


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure, check_prints=check_prints,
                         controls=(CONTROLS, damage, check_failure), word_expectations=word_range,
                         max_passes={**dict.fromkeys(CASES, 5), "fit":4, "paragraph":6, "pair-paragraph":6})
