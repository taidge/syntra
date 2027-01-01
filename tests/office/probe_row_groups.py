"""Check physical splits of text rows and vertically merged groups with page-restarted footnotes."""
import sys

import pymupdf

import print_probes
from repacked_pages import FIXTURES

sys.path.insert(0, str(FIXTURES.parent))
from writer_pagination import W, note_paragraph, note_document, note_parts

# Paragraph count, side labels (-1 for a merged key), lead-in lines,
# cantSplit and the paragraph indices that own the three notes.
CASES = {
    "chain": (40, 0, 0, False, (1, 14, 28)),
    "chain-fit": (11, 0, 9, False, (1, 4, 8)),
    "chain-critical": (15, 0, 0, False, (1, 4, 14)),
    "chain-pair": (40, 26, 0, True, (1, 14, 28)),
    "paragraph-wrap": (40, 0, 0, False, (1, 14, 28)),
    "paragraph": (40, 0, 0, False, (1, 14, 28)),
    "paragraph-pair": (40, 26, 0, True, (1, 14, 28)),
    "paragraph-critical": (15, 0, 0, False, (1, 4, 14)),
    "chain-mixed": (40, 0, 0, False, (1, 14, 28)),
    "paragraph-both": (40, 26, 0, False, (1, 14, 28)),
    "text": (40, 0, 0, False, (1, 14, 28)),
    "parallel": (40, 26, 0, False, (1, 14, 28)),
    "pair": (40, 26, 0, True, (1, 14, 28)),
    "kept": (40, 0, 0, True, (1, 14, 28)),
    "fit": (11, 0, 9, True, (1, 4, 8)),
    "free": (11, 0, 9, False, (1, 4, 8)),
    "merge": (15, -1, 0, False, (1, 4, 14)),
    "critical": (15, 0, 0, False, (1, 4, 14)),
    "kept-critical": (15, 0, 0, True, (1, 4, 14)),
}


def row_label(case, i):
    return f"Row{i:02}" + ("x"*34 if case == "paragraph-wrap" else "")


def joined(words, wrap=False):
    separator = '<w:t xml:space="preserve"> </w:t>' if wrap else "<w:br/>"
    boundary = "</w:p>" + words[0].partition("</w:pPr>")[0] + "</w:pPr>"
    return ["".join(words).replace(boundary, f"<w:r>{separator}</w:r>")]


def fixture(case):
    count, side, intro, keep, marks = CASES[case]
    margins = "".join(f'<w:{edge} w:w="0" w:type="dxa"/>' for edge in ("top","left","bottom","right"))
    grid = '<w:gridCol w:w="3600"/>'*2 if side else '<w:gridCol w:w="7200"/>'
    table = ('<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblLayout w:type="fixed"/>'
             f'<w:tblCellMar>{margins}</w:tblCellMar></w:tblPr><w:tblGrid>{grid}</w:tblGrid>')
    words = [note_paragraph(row_label(case, i), marks.index(i)+1 if i in marks else None) for i in range(count)]
    if case.startswith("chain"):
        for i in range(count-1):
            if case != "chain-mixed" or i < 19 or 30 <= i < 33:
                words[i] = words[i].replace("<w:spacing", "<w:keepNext/><w:spacing")
    if case.startswith("paragraph"):
        words = joined(words, case == "paragraph-wrap")
    if side < 0:
        for i, word in enumerate(words):
            merge = "restart" if i == 0 else "continue"
            label = note_paragraph("Key") if i == 0 else "<w:p/>"
            table += (f'<w:tr><w:tc><w:tcPr><w:vMerge w:val="{merge}"/></w:tcPr>{label}</w:tc>'
                      f'<w:tc>{word}</w:tc></w:tr>')
    else:
        labels = [note_paragraph(f"Side{i:02}") for i in range(side)]
        if case == "paragraph-both":
            labels = joined(labels)
        # In pair, splitting the first (kept) row changes the index of
        # the second row, whose columns were measured on the first pass.
        start = 0
        for end in ([20, count] if case == "pair" else [count]):
            properties = "<w:trPr><w:cantSplit/></w:trPr>" if keep and not start else ""
            table += f'<w:tr>{properties}<w:tc>' + "".join(words[start:end]) + '</w:tc>'
            if side:
                table += '<w:tc>' + "".join(labels[start:end]) + '</w:tc>'
            table += '</w:tr>'
            start = end
    body = "".join(note_paragraph(f"Intro{i:02}") for i in range(intro))
    tail = "".join(note_paragraph(f"Tail{i:02}") for i in range(34))
    return note_document(body + table + "</w:tbl>" + tail, [(i+1, f"Note{i}") for i in range(len(marks))])


# The body is 284 pt high. With 16 pt lines, the empty, single, double
# and triple footers leave room for 17, 16, 15 and 14 lines respectively.
LONG = (15, 16, 17, 17, 9)
TIGHT = (14, 16, 17, 2)
LAYOUT = {"chain": LONG, "chain-fit": (9, 14, 17, 14), "chain-critical": TIGHT, "chain-pair": LONG,
          "paragraph": LONG, "paragraph-wrap": LONG, "paragraph-pair": LONG, "paragraph-critical": (13, 16, 17, 3),
          "chain-mixed": (15, 15, 17, 17, 10), "paragraph-both": LONG,
          "text": LONG, "parallel": LONG, "pair": LONG, "kept": LONG,
          "fit": (9, 14, 17, 14), "free": (15, 16, 17, 6),
          "critical": TIGHT, "kept-critical": TIGHT, "merge": TIGHT}


def check_package(path):
    count, side, intro, keep, marks = CASES[path.stem]
    hard = path.stem.startswith("paragraph") and path.stem != "paragraph-wrap"
    breaks = (count - 1 if hard else 0) + (side - 1 if path.stem == "paragraph-both" else 0)
    doc, ids, definitions = note_parts(path.read_bytes(), breaks=(None,)*breaks)
    assert [definitions[key] for key in ids] == [[f"Note{i}"] for i in range(3)]
    body = doc.find(W+"body")
    table, = body.findall(W+"tbl")
    rows = table.findall(W+"tr")
    assert not list(table.iter(W+"gridSpan"))
    assert not list(table.iter(W+"trHeight"))

    def labels(node):
        return ["".join(t.text or "" for t in para.iter(W+"t")) for para in node.findall(W+"p")]

    case = path.stem
    main = [row_label(case, i) for i in range(count)]
    if case.startswith("paragraph"):
        main = [(" " if case == "paragraph-wrap" else "").join(main)]
    right = [f"Side{i:02}" for i in range(side)]
    if case == "paragraph-both":
        right = ["".join(right)]
    expected = [[main, right]] if side else [[main]]
    if side < 0:
        expected = [[["Key" if not i else ""], [word]] for i, word in enumerate(main)]
    elif path.stem == "pair":
        expected = [[main[:20], right[:20]], [main[20:], right[20:]]]
    assert [[labels(cell) for cell in row.findall(W+"tc")] for row in rows] == expected
    assert [col.get(W+"w") for col in table.find(W+"tblGrid")] == (["3600"]*2 if side else ["7200"])
    for i, row in enumerate(rows):
        prop = row.find(W+"trPr/"+W+"cantSplit")
        assert (prop is not None and prop.get(W+"val", "1") in ("1","true","on")) == (keep and i == 0)
        for j, cell in enumerate(row.findall(W+"tc")):
            merges = [node.get(W+"val", "continue") for node in cell.iter(W+"vMerge")]
            assert merges == (["continue" if i else "restart"] if side < 0 and not j else [])
    assert labels(body) == [f"Intro{i:02}" for i in range(intro)] + [f"Tail{i:02}" for i in range(34)]
    followed = []
    for para in body.iter(W+"p"):
        lines = [""]
        refs = []
        for node in para.iter():
            if node.tag == W+"br":
                assert node.get(W+"type", "textWrapping") == "textWrapping"
                lines.append("")
            elif node.tag == W+"t":
                lines[-1] += node.text or ""
            elif node.tag == W+"footnoteReference":
                refs.append((lines[-1].split(" ")[-1], node.get(W+"id")))
        keep_next = para.find(W+"pPr/"+W+"keepNext")
        if keep_next is not None and keep_next.get(W+"val", "1") in ("1","true","on"):
            followed.append(lines[0])
        if case == "paragraph-wrap" and lines[0].startswith("Row"):
            assert len(lines) == 1
            lines = lines[0].split(" ")
        if case.startswith("paragraph") and lines[0].startswith("Row"):
            assert lines == [row_label(case, i) for i in range(count)]
        elif case == "paragraph-both" and lines[0].startswith("Side"):
            assert lines == [f"Side{i:02}" for i in range(side)]
        else:
            assert len(lines) == 1
        assert refs == [(line, ids[i]) for line in lines for i, mark in enumerate(marks)
                        if line == row_label(case, mark)]
    if case == "chain-mixed":
        assert followed == main[:19]+main[30:33]
    else:
        assert followed == (main[:-1] if case.startswith("chain") else [])


def measure(case, path, *, native=False):
    count, side, intro, _, marks = CASES[case]
    plan = LAYOUT[case]
    differences = []
    refs, notes = [], []
    offset = 0
    with pymupdf.open(path) as pdf:
        assert len(pdf) == len(plan), "pages"
        # LibreOffice 26.8 can keep Row14 in the table on the first
        # page but move only the third note to page two.
        detached = (native and (plan == TIGHT or case == "paragraph-critical") and
                    any(w[4].startswith("Row14") for w in pdf[0].get_text("words")))
        if detached:
            plan = (15, 16, 17, 1)
            differences.append("detached Note2")
        if native and case == "chain-mixed" and any(w[4] == "Row30" for w in pdf[1].get_text("words")):
            plan = LONG
            differences.append("split short chain")
        first = 5
        if native and any(w[4] == row_label(case, 1)+"1" for page in pdf for w in page.get_text("words")):
            first = 1
            differences.append("numbering")
        continuous = (native and case in ("chain", "chain-mixed", "paragraph", "paragraph-both", "paragraph-wrap") and
                      any(w[4] == row_label(case, 28)+"3" for w in pdf[1].get_text("words")))
        if continuous:
            differences.append("no page restart")
        for page, length in zip(pdf, plan, strict=True):
            assert abs(page.rect.width-432) < 1 and abs(page.rect.height-360) < 1
            words = page.get_text("words")
            # Some PDF extractors split superscripts from long words.
            # Rejoin only touching ink on the same line.
            if case == "paragraph-wrap":
                merged = []
                for word in words:
                    if (word[4].isdigit() and merged and merged[-1][4].startswith("Row")
                            and abs(merged[-1][2]-word[0]) < 1 and abs(merged[-1][1]-word[1]) < 1):
                        prev = merged.pop()
                        word = (*prev[:2], word[2], prev[3], prev[4]+word[4])
                    merged.append(word)
                words = merged
            lines = [w for w in words if w[4].startswith(("Row","Intro","Tail"))]
            assert len(lines) == length, ("line count", page.number, len(lines))
            links = []
            footer = []
            number = first + (len(refs) if continuous else 0)

            def position(word, x, row):
                top = 37.25
                if native:
                    top = 39.45 if word[4].startswith("Row") and len(word[4]) > len(row_label(case, 0)) else 40.55
                assert abs(word[0]-x) < 1 and abs(word[1]-top-16*row) < 1, ("position", word)

            for j, word in enumerate(lines):
                i = offset+j-intro
                label = f"Intro{i+intro:02}" if i < 0 else row_label(case, i) if i < count else f"Tail{i-count:02}"
                position(word, 216 if side < 0 and 0 <= i < count else 36, j)
                if i in marks:
                    index = marks.index(i)
                    refs.append((index, page.number, number))
                    label += str(number)
                    links.append((page.number, f"writer-footnote-{index+1}"))
                    if not detached or index != 2:
                        footer.append((index, number))
                    number += 1
                assert word[4] == label, ("line", word, label)
            if detached and page.number == 1:
                footer.append((2, first+2))
            extras = [w for w in words if w[4].startswith(("Side","Key"))]
            expected = ["Key"] if side < 0 and not offset else [
                f"Side{i:02}" for i in range(offset, min(side, offset+length))]
            assert [w[4] for w in extras] == expected, "side"
            for j, word in enumerate(extras):
                position(word, 36 if side < 0 else 216, j)
            printed = [w for w in words if w[4].isdigit() or "Note" in w[4]]
            assert len(lines)+len(extras)+len(printed) == len(words), "extra word"
            expected = [label for index, value in footer
                        for label in ([f"{value}Note{index}"] if native else [str(value), f"Note{index}"])]
            assert [w[4] for w in printed] == expected, "footer"
            for j, (index, value) in enumerate(footer):
                notes.append((index, page.number, value))
                y = (309 if native else 305.5) - (len(footer)-1-j)*(13.45 if native else 16)
                for token in printed[j:j+1] if native else printed[2*j:2*j+2]:
                    assert abs(token[1]-y) < 1, ("note position", token)
            if not native and sys.argv[1:2] != ["--word"]:
                actual = page.get_links()
                assert [(a.get("page"),a.get("nameddest")) for a in actual] == links, "links"
                markers = [w for w in lines if w[4].startswith("Row") and len(w[4]) > len(row_label(case, 0))]
                for link, marker in zip(actual, markers, strict=True):
                    box = link["from"]
                    assert abs(box.y0-marker[1]) < 1 and marker[0] < box.x0 < marker[2], "link position"
            offset += length
    assert len(refs) == 3 and (detached or refs == notes)
    return dict(anchors_pt=dict(lines=plan, references=refs, notes=notes), differences=differences)


CONTROLS = {"lost-side":"parallel", "stale-link":"merge", "lost-note":"critical",
            "blank-space":"text", "page-order":"kept"}


def damage(name, pdf):
    page = pdf[0]
    if name == "stale-link":
        pdf.xref_set_key(page.get_links()[0]["xref"], "Dest", "/writer-footnote-2")
    elif name == "page-order":
        pdf.move_page(3, 2)
    elif name == "blank-space":
        page = pdf[2]
        page.wrap_contents()
        ref = page.get_contents()[0]
        pdf.update_stream(ref, b"1 0 0 1 0 -8 cm\n"+pdf.xref_stream(ref))
    else:
        rect, = page.search_for("Side09" if name == "lost-side" else "Note0")
        page.add_redact_annot(rect)
        page.apply_redactions()


def check_failure(name, path, error):
    reason, = error.args
    if isinstance(reason, tuple):
        reason = reason[0]
    expected = {"lost-side":"side", "stale-link":"links", "lost-note":"footer",
                "blank-space":"position", "page-order":"line"}
    assert expected[name] == reason, (path, error)


def check_prints(folder):
    print_probes.check_pages(folder, CASES)
    for case in CASES:
        file = case+".pdf"
        assert print_probes.pages(folder/file) == print_probes.pages(folder.parent/file), case


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS, damage, check_failure), check_prints=check_prints,
                         max_passes={**dict.fromkeys(CASES, 3), "kept":4, "pair":4,
                                     "critical":4, "kept-critical":5, "merge":5,
                                     "chain":4, "chain-pair":5, "chain-critical":5,
                                     "chain-mixed":4, "paragraph-both":7,
                                     "paragraph":6, "paragraph-wrap":6, "paragraph-pair":7,
                                     "paragraph-critical":7})
