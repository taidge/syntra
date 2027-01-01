"""Check page-restarted footnotes on both sides of the old 10,000-unit limit."""
import sys
import pymupdf

import print_probes
from repacked_pages import FIXTURES

sys.path.insert(0, str(FIXTURES.parent))
from writer_pagination import W, note_paragraph, note_document, note_parts, note_section

CASES = {"boundary": 10000, "beyond": 10001, "grid": 6800, "continued": 6940}


def references(case):
    count = CASES[case]
    return (2, 97, 6800) if case == "continued" else (2, 97, count-155, count-75)


def fixture(case):
    count = CASES[case]
    marks = references(case)
    lines = [note_paragraph(f"Line{i:05}", marks.index(i)+1 if i in marks else None).replace('line="320"', 'line="300"')
             for i in range(count)]
    if case in ("grid", "continued"):
        margins = "".join(f'<w:{edge} w:w="0" w:type="dxa"/>' for edge in ("top","left","bottom","right"))
        rows = "".join(f"<w:tr><w:tc>{a}{b}</w:tc></w:tr>" for a, b in zip(lines[:6800:2], lines[1:6800:2], strict=True))
        body = ('<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblLayout w:type="fixed"/>'
                f'<w:tblCellMar>{margins}</w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="7200"/>'
                f'</w:tblGrid>{rows}</w:tbl>' + "".join(lines[6800:]))
    else:
        body = "".join(lines)
    section = note_section().replace('w:h="7200"', 'w:h="31680"').replace('bottom="800"', 'bottom="720"')
    notes = [(i+1, f"Note{i}") for i in range(len(marks))]
    if case == "continued":
        notes[-1] = (3, [f"Part{i:03}" for i in range(180)])
    return note_document(body, notes, section=section)


def check_package(path):
    case = path.stem
    marks = references(case)
    document, ids, definitions = note_parts(path.read_bytes(), count=len(marks))
    for i, key in enumerate(ids):
        expected = [f"Part{j:03}" for j in range(180)] if case == "continued" and i == 2 else [f"Note{i}"]
        assert definitions[key] == expected
    section = document.find(W+"body/"+W+"sectPr")
    size = section.find(W+"pgSz")
    margins = section.find(W+"pgMar")
    assert (size.get(W+"w"),size.get(W+"h")) == ("8640","31680")
    assert all(margins.get(W+side) == "720" for side in ("top","bottom","left","right"))
    body = document.find(W+"body")
    tables = body.findall(W+"tbl")
    if case in ("grid", "continued"):
        table, = tables
        assert body[0] is table
        rows = table.findall(W+"tr")
        assert len(rows) == 3400
        for row in rows:
            cell, = row.findall(W+"tc")
            assert len(cell.findall(W+"p")) == 2
    else:
        assert not tables
    paragraphs = list(body.iter(W+"p"))
    assert len(paragraphs) == CASES[case]
    for i, para in enumerate(paragraphs):
        assert "".join(t.text or "" for t in para.iter(W+"t")) == f"Line{i:05}"
        refs = [ref.get(W+"id") for ref in para.iter(W+"footnoteReference")]
        assert refs == ([ids[marks.index(i)]] if i in marks else [])
        props = para.find(W+"pPr")
        assert props.find(W+"pageBreakBefore") is None and props.find(W+"keepNext") is None
        spacing = props.find(W+"spacing")
        assert spacing.get(W+"line") == "300" and spacing.get(W+"lineRule") == "exact"
        assert spacing.get(W+"before") == spacing.get(W+"after") == "0"


def measure(case, path, *, native=False):
    # 1512pt of usable height. With zero, one or two short notes,
    # the sheet fits 100, 99 or 98 complete 15pt lines.
    count = CASES[case]
    marks = references(case)
    word = sys.argv[1:2] == ["--word"]
    differences = []
    with pymupdf.open(path) as pdf:
        if not native and not word:
            assert pdf.xref_get_key(pdf.pdf_catalog(), "StructTreeRoot")[0] == "xref", "tags"
        first = 5
        if native and any(w[4] == "Line000021" for w in pdf[0].get_text("words")):
            first = 1
            differences.append("numbering")
        plan = [98] + [100]*(count//100-3) + [99,99,count % 100 + 4]
        parts = {}
        if case == "continued":
            plan = [98] + [100]*67 + [3,64,75]
            parts = {68:(0,132), 69:(132,180)}
            if native and len(pdf) == 831:
                plan = [98,100] + [8]*825 + [5,32,100,5]
                parts = {827:(0,105), 828:(105,180)}
                differences.append("825 short pages before continued note")
        assert len(pdf) == len(plan), ("pages", len(pdf))
        refs = []
        offset = 0
        for page, length in zip(pdf, plan, strict=True):
            assert abs(page.rect.width-432) < 1 and abs(page.rect.height-1584) < 1
            words = page.get_text("words")
            lines = [w for w in words if w[4].startswith("Line")]
            assert len(lines) == length, ("count", page.number, len(lines))
            number = first
            notes, links = [], []
            for j, item in enumerate(lines):
                index = offset+j
                label = f"Line{index:05}"
                top = 37. + (page.number == 69 and case == "continued")
                if native:
                    top = 38.65 if index in marks else 39.75
                assert abs(item[0]-36) < 1 and abs(item[1]-top-15*j) < 1, ("position", page.number, item)
                if index in marks:
                    i = marks.index(index)
                    label += str(number)
                    refs.append((index, page.number, number))
                    links.append((page.number, f"writer-footnote-{i+1}"))
                    if case == "continued" and i == 2:
                        assert parts[page.number][0] == 0
                        if not native:
                            notes.append(str(number))
                    else:
                        notes.extend([f"{number}Note{i}"] if native else [str(number), f"Note{i}"])
                    number += 1
                assert item[4] == label, ("line", item, label)
            footer = [w for w in words if not w[4].startswith("Line")]
            if page.number in parts:
                start,end = parts[page.number]
                notes.extend((str(first) if native and not i else "")+f"Part{i:03}" for i in range(start,end))
                fragments = footer[-(end-start):]
                assert len(fragments) == end-start, "missing fragment"
                assert fragments[0][1] > lines[-1][3], "overlap"
                bottom = 1537 if native else 1532.8 if start else 1529.05
                for i, fragment in enumerate(reversed(fragments)):
                    assert abs(fragment[1] - bottom + i*(13.45 if native else 11)) < 1, ("tail", page.number, i)
            else:
                for i, token in enumerate(reversed(footer)):
                    expected = 1537-13.45*i if native else 1533-16*(i//2)
                    assert abs(token[1]-expected) < 1.25, ("footer", token)
            assert [w[4] for w in footer] == notes, ("notes",page.number)
            if not native and not word:
                actual = page.get_links()
                assert [(a.get("page"),a.get("nameddest")) for a in actual] == links, "links"
                for link, item in zip(actual, (w for w in lines if len(w[4]) > 9), strict=True):
                    box = link["from"]
                    assert item[0] < box.x0 < item[2] and abs(box.y0-item[1]) < 1, "marker"
            offset += length
        assert offset == count and len(refs) == len(marks)
    return dict(anchors_pt=dict(lines=plan, references=refs, continuation=list(parts.values())), differences=differences)


CONTROLS = {"blank-page":"beyond", "order":"grid", "tags":"boundary", "tail":"continued"}


def damage(name, pdf):
    if name == "blank-page":
        pdf.new_page()
    elif name == "order":
        pdf.move_page(42, 32)
    elif name == "tags":
        pdf.xref_set_key(pdf.pdf_catalog(), "StructTreeRoot", "null")
    else:
        page = pdf[69]
        rect, = page.search_for("Part153")
        page.add_redact_annot(rect)
        page.apply_redactions()


def check_failure(name, path, error):
    reason, = error.args
    if isinstance(reason, tuple):
        reason = reason[0]
    expected = {"blank-page":"pages", "order":"line", "tags":"tags", "tail":"missing fragment"}
    assert expected[name] == reason, (path, error)


def check_prints(folder):
    print_probes.check_pages(folder, CASES)
    for case in CASES:
        original = folder.parent/(case+".pdf")
        if original.exists():
            assert print_probes.pages(original) == print_probes.pages(folder/original.name), case


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure, isolated={"continued":300},
                         controls=(CONTROLS, damage, check_failure),
                         check_prints=check_prints,
                         max_passes={**dict.fromkeys(CASES, 3), "continued":5})
