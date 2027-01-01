"""Stress per-line page fields in a single paragraph with page-wide notes."""
import re
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

import print_probes
from probe_body_lines import W, flat, lines, note_document, note_parts, note_section

CASES = {
    "folios": (5005, ()),
    "footers": (2005, (34, 1010, 2001)),
    "split": (1005, ()),
    "long": (10005, ()),
    "long-notes": (10005, (34, 5036, 10001)),
}


def fixture(case):
    return field_document(*CASES[case], **paper(case))


def paper(case):
    return dict(width=110, height=768) if case == "split" else dict(width=70, height=792)


def field_document(count, marks, width=70, height=792):
    runs = []
    for i in range(count):
        label = (" " if i else "") + f"X{i:05}/"
        runs.append('<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
                    f'<w:sz w:val="20"/></w:rPr><w:t xml:space="preserve">{label}</w:t></w:r>'
                    '<w:fldSimple w:instr=" PAGE "><w:r><w:t>999</w:t></w:r></w:fldSimple>')
        if i in marks:
            runs.append(f'<w:r><w:footnoteReference w:id="{marks.index(i)+1}"/></w:r>')
    props = '<w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>'
    body = f'<w:p><w:pPr>{props}</w:pPr>{"".join(runs)}</w:p>'
    section = note_section().replace("8640",str(20*(width+72))).replace("7200",str(20*height))
    return note_document(body, [(i+1,f"Note{i}") for i in range(len(marks))], section=section)


def check_package(path):
    count, marks = CASES[path.stem]
    if marks:
        doc, ids, notes = note_parts(path.read_bytes(),len(marks))
        assert [notes[i] for i in ids] == [[f"Note{i}"] for i in range(len(marks))]
    else:
        with ZipFile(path) as package:
            doc = ET.fromstring(package.read("word/document.xml"))
    paragraph, = doc.findall(W+"body/"+W+"p")
    spacing = paragraph.find(W+"pPr/"+W+"spacing")
    assert spacing.get(W+"lineRule") == "exact" and spacing.get(W+"line") == "320"
    size = doc.find(".//"+W+"pgSz")
    sheet = paper(path.stem)
    assert int(size.get(W+"w")) == 20*(sheet["width"]+72)
    assert int(size.get(W+"h")) == 20*sheet["height"]
    assert not list(paragraph.iter(W+"br"))
    fields = list(paragraph.iter(W+"fldSimple"))
    assert len(fields) == count and all(f.get(W+"instr").strip() == "PAGE" for f in fields)
    saved = path.parent.name == "syntra"
    assert all("".join(f.itertext()) == ("" if saved else "999") for f in fields)
    if saved:
        assert all(f.get(W+"dirty") == "true" for f in fields)
    tokens = [n.text.strip() if n.tag == W+"t" else "/" if n.tag == W+"fldSimple" else "#"
              for child in paragraph for n in (list(child) if child.tag == W+"r" else [child])
              if n.tag in (W+"t", W+"fldSimple", W+"footnoteReference")]
    expected = []
    for i in range(count):
        expected.extend([f"X{i:05}/", "/"])
        if i in marks:
            expected.append("#")
    assert tokens == expected


def split_fields(path, native):
    # One digit allows two complete labels per line. With two digits,
    # two lines hold three fields. An odd line count separates the last
    # label from its field on sheets 10 and 12.
    differences, counts, turns = set(), [], []
    index, pending = 0, False
    with pymupdf.open(path) as pdf:
        for n, page in enumerate(pdf, 1):
            rows = list(lines(page))
            counts.append(len(rows))
            if pending:
                turns.append((n, index))
            for row, spans in enumerate(rows):
                value = flat("".join(s["text"] for s in spans))
                x, y = spans[0]["bbox"][:2]
                if abs(x-36)>1 or abs(y-38-16*row)>1:
                    assert native, ("line position", n, row)
                    differences.add("line position")
                tokens = re.findall(r"X[0-9]{5}/|[0-9]+", value)
                assert tokens and "".join(tokens) == value, ("field text", n, row)
                if len(tokens) != (4 if n < 10 else 3):
                    assert native, ("field wrap", n, row)
                    differences.add("field wrap")
                for token in tokens:
                    if pending:
                        assert token == str(n), ("page field", n, index, token)
                        index += 1
                    else:
                        assert token == f"X{index:05}/", ("field label", n, index, token)
                    pending = not pending
    assert not pending and index == CASES["split"][0], "field count"
    if counts != [43]*12 + [25] or turns != [(11,838), (13,967)]:
        assert native, "field turns"
        differences.add("field turns")
    return dict(anchors_pt=dict(lines=counts, turns=turns, references=[], links=[]),
                differences=sorted(differences))


def measure(case, path, *, native=False):
    if case == "split":
        return split_fields(path, native)
    count, marks = CASES[case]
    differences = set()
    counts, refs, notes, links = [], [], [], []
    index = 0
    with pymupdf.open(path) as pdf:
        for n, page in enumerate(pdf, 1):
            start = index
            for spans in lines(page):
                value = flat("".join(s["text"] for s in spans))
                if "Note" in value:
                    assert value[0].isdigit() and value[1:] == f"Note{len(notes)}", ("footnote", n, value)
                    assert spans[0]["bbox"][1] > 727, "footer position"
                    notes.append((n, int(value[0])))
                    continue
                if index in marks:
                    assert value[-1].isdigit(), "reference number"
                    refs.append((n,int(value[-1])))
                    value = value[:-1]
                assert value == f"X{index:05}/{n}", ("page field", n, index, value)
                x,y = spans[0]["bbox"][:2]
                if abs(x-36) > 1 or abs(y-38-16*(index-start)) > 1:
                    assert native, ("line position", n, index, x, y)
                    differences.add("line position")
                index += 1
            if not native and sys.argv[1:2] != ["--word"]:
                links.extend((n,link.get("page",-1)+1,link.get("nameddest")) for link in page.get_links())
            counts.append(index-start)
    assert index == count, "content count"
    # The middle reference would be the last line of page 23. Its
    # footnote pushes it to page 24, leaving both sheets at 43 lines.
    plan = {
        "folios": [44]*113 + [33],
        "footers": [43 if n in (1, 23, 24) else 44 for n in range(1, 46)] + [28],
        "long": [44]*227 + [17],
        "long-notes": [43 if n in (1, 115) else 44 for n in range(1, 228)] + [19],
    }[case]
    if counts != plan:
        assert native, "page capacities"
        differences.add("page capacities")
    assert refs == notes and len(notes) == len(marks), "note ownership"
    if any(number != 5 for _,number in refs):
        assert native
        differences.add("numbering")
    if not native and sys.argv[1:2] != ["--word"]:
        assert links == [(n,n,f"writer-footnote-{i}") for i,(n,_) in enumerate(refs,1)], "destinations"
    return dict(anchors_pt=dict(lines=counts, references=refs, links=links), differences=sorted(differences))


CONTROLS = {"stale":"folios", "moved":"folios", "redirected":"footers",
            "old-page":"split", "late-swap":"long-notes"}


def damage(name, pdf):
    if name == "old-page":
        page = pdf[10]
        page.add_redact_annot((36, 39, 47, 46))
        page.apply_redactions()
        page.insert_text((36,47.5), "10", fontname="cour", fontsize=10)
    elif name == "late-swap":
        pdf.move_page(200, 199)
    elif name == "redirected":
        pdf.xref_set_key(pdf[0].get_links()[0]["xref"], "Dest", "/writer-footnote-2")
    elif name == "moved":
        pdf.move_page(100, 99)
    else:
        page = pdf[0]
        label, = page.search_for("X00000/1")
        page.add_redact_annot(label)
        page.apply_redactions()
        page.insert_text((36,46), "X00000/999", fontname="cour", fontsize=10)


def check_failure(name, path, error):
    expected = {"stale": ("page field",1,0,"X00000/999"),
                "moved": ("page field",100,4356,"X04400/101"),
                "old-page": ("page field",11,838,"10"),
                "late-swap": ("page field",200,8754,"X08798/201"),
                "redirected": "destinations"}[name]
    assert error.args == (expected,), (path,error)


# One wrap measurement and one page check per layout, then final output.
# Only split needs a third layout when two-digit numbers change the wraps.
if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         isolated={"folios": 900, "long": 7200, "long-notes": 7200},
                         max_passes={case: 7 if case == "split" else 5 for case in CASES},
                         controls=(CONTROLS, damage, check_failure),
                         check_prints=lambda folder: print_probes.check_pages(folder, CASES))
