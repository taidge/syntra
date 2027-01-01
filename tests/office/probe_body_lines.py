"""Check line breaking above a long footnote before and after a Writer round trip."""
from pathlib import Path
import re
import sys

import pymupdf

import print_probes

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
from writer_pagination import W, note_document, note_paragraph, note_parts, note_section

CASES = ("compact","pressure","mixed","tabs","justify","dense","huge")
WORDS = 10_005
MARKS = (34, 5036, 10001)
ENDS = (52,61,149,197,242)


def huge_segments(words=WORDS, marks=MARKS):
    start = 0
    for end in (*marks, words-1):
        yield (" " if start else "") + " ".join(f"X{i:05}" for i in range(start, end+1))
        start = end+1


def huge_fixture(words=WORDS, marks=MARKS, section=None):
    runs = []
    for i, segment in enumerate(huge_segments(words, marks), 1):
        runs.append('<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
                    f'<w:sz w:val="20"/></w:rPr><w:t xml:space="preserve">{segment}</w:t></w:r>')
        if i <= len(marks):
            runs.append(f'<w:r><w:footnoteReference w:id="{i}"/></w:r>')
    props = '<w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>'
    body = f'<w:p><w:pPr>{props}</w:pPr>{"".join(runs)}</w:p>'
    # 66 pt text width. One 36 pt label fits even with its note, two cannot.
    if section is None:
        section = note_section().replace('8640','2760').replace('7200','15840')
    return note_document(body, [(i+1, f"Note{i}") for i in range(len(marks))], section=section)


def segments(case):
    if case == "huge":
        yield from huge_segments()
        return
    for start,end in zip((0,*ENDS[:-1]),ENDS,strict=True):
        text = "".join(f"X{i:04}" for i in range(start,end))
        if case=="dense":
            yield " ".join(text*11)
        elif case=="pressure":
            yield text*12
        elif case in ("mixed","tabs","justify"):
            yield ("\t" if case=="tabs" else " ").join(text[i:i+5] for i in range(0,len(text),5))
        else:
            yield text


def fixture(case):
    if case == "huge":
        return huge_fixture()
    runs = []
    for group,text in enumerate(segments(case),1):
        if case=="mixed":
            for i,word in enumerate(text.split()):
                space = " " if i else ""
                runs.append(f'<w:r><w:rPr><w:sz w:val="{18 if i%2 else 30}"/></w:rPr>'
                            f'<w:t xml:space="preserve">{space}{word}</w:t></w:r>')
        else:
            runs.append('<w:r><w:t>'+text.replace("\t","</w:t><w:tab/><w:t>")+"</w:t></w:r>")
        if group<=4:
            runs.append(f'<w:r><w:footnoteReference w:id="{group}"/></w:r>')
    props = '<w:spacing w:before="0" w:after="0" w:line="340" w:lineRule="exact"/><w:ind w:firstLine="240"/>'
    if case=="justify":
        props += '<w:jc w:val="both"/>'
    body = note_paragraph("Lead") + f'<w:p><w:pPr>{props}</w:pPr>{"".join(runs)}</w:p>' + note_paragraph("Closing")
    return note_document(body,[(1,"First"),(2,"Second"),(3,[f"Para{i:03}" for i in range(41)]),(4,"Fourth")])


def mixed_sizes():
    return [15 if i % 2 == 0 else 9 for part in segments("mixed")
            for i in range(len(part.split()))]


def check_package(path):
    huge = path.stem == "huge"
    doc,ids,notes = note_parts(path.read_bytes(),len(MARKS) if huge else 4)
    if huge:
        assert [notes[i] for i in ids] == [[f"Note{j}"] for j in range(len(MARKS))]
        p, = doc.findall(W+"body/"+W+"p")
        size = doc.find(".//"+W+"pgSz")
        assert (size.get(W+"w"), size.get(W+"h")) == ("2760", "15840")
        text = [r for r in p.iter(W+"r") if r.find(W+"t") is not None]
        assert text and all(r.find(".//"+W+"rFonts").get(W+"ascii") == "Courier New"
                            and r.find(".//"+W+"sz").get(W+"val") == "20" for r in text)
    else:
        assert [notes[i] for i in ids] == [["First"],["Second"],[f"Para{i:03}" for i in range(41)],["Fourth"]]
        _,p,_ = doc.findall(W+"body/"+W+"p")
        assert p.find(W+"pPr/"+W+"ind").get(W+"firstLine")=="240"
    spacing = p.find(W+"pPr/"+W+"spacing")
    assert (spacing.get(W+"line"), spacing.get(W+"lineRule")) == ("320" if huge else "340", "exact")
    if path.stem == "mixed":
        assert [int(sz.get(W+"val")) for sz in p.iter(W+"sz")] == [2*s for s in mixed_sizes()]
    if path.stem == "justify":
        assert p.find(W+"pPr/"+W+"jc").get(W+"val")=="both"
    parts = [""]
    for t in p.iter():
        if t.tag==W+"t":
            parts[-1] += t.text or ""
        elif t.tag==W+"tab":
            parts[-1] += "\t"
        elif t.tag==W+"footnoteReference":
            parts.append("")
    assert parts == list(segments(path.stem))


def lines(page):
    # A raised marker can be emitted before or after its neighbours, and
    # sorting by glyph tops misorders 9 pt and 15 pt words on the same line.
    spans = [s for b in page.get_text("dict")["blocks"] for line in b.get("lines",[])
             for s in line["spans"] if s["text"].strip()]
    row = []
    for span in sorted(spans,key=lambda s:s["origin"][1]):
        if row and span["origin"][1]-row[0]["origin"][1]>5:
            yield sorted(row,key=lambda s:s["origin"][0])
            row = []
        row.append(span)
    if row:
        yield sorted(row,key=lambda s:s["origin"][0])


def flat(text):
    return "".join(text.replace("\u200e","").split())


def measure(case, path, *, native=False):
    huge = case == "huge"
    pages,notes,starts,links = [],[],[],[]
    right,tabs,sizes = [],[],[]
    differences = []
    # Word exports can omit the named destinations created by Syntra.
    syntra = not native and sys.argv[1:2] != ["--word"]
    with pymupdf.open(path) as pdf:
        if huge:
            assert len(pdf) == 228, "page count"
        offset = 0
        for n,page in enumerate(pdf,1):
            if huge:
                # 716 pt available. A short note and its separator take
                # one of the 44 lines on pages 1 and 115.
                count = 43 if n in (1,115) else 19 if n == 228 else 44
                labels = [w for w in page.get_text("words") if w[4].startswith("X")]
                assert len(labels) == count, ("line count", n)
                for i, label in enumerate(labels):
                    assert label[4][:6] == f"X{offset+i:05}", ("word order", n, i)
                    assert abs(label[0]-36)<1 and abs(label[1]-labels[0][1]-16*i)<(1.1 if native else 1), ("line position", n, i)
                offset += count
            assert page.get_text().strip(), ("empty page", n)
            body = []
            for row in lines(page):
                text = flat("".join(s["text"] for s in row))
                if not text:
                    continue
                note = re.fullmatch(r"(\d?)(First|Second|Para\d{3}|Fourth|Note\d)",text)
                if note:
                    notes.append(note[2])
                    if note[1]:
                        starts.append([n,int(note[1])])
                    continue
                body.append(text)
                if case=="justify" and "X" in text:
                    right.append(round(row[-1]["bbox"][2],2))
                if case=="mixed":
                    sizes.extend(round(s["size"],1) for s in row for _ in range(s["text"].count("X")))
            pages.append("".join(body))
            if case=="tabs":
                tabs.extend(round(c["origin"][0],2) for b in page.get_text("rawdict")["blocks"]
                            for line in b.get("lines",[]) for s in line["spans"]
                            for c in s["chars"] if c["c"]=="X")
            if syntra:
                for link in page.get_links():
                    links.append([n,link.get("page",-1)+1,link.get("nameddest"),
                                  *[round(v,2) for v in link["from"]]])

    if huge:
        assert offset == WORDS and notes == ["Note0","Note1","Note2"], "note text"
    else:
        assert notes == ["First","Second",*(f"Para{i:03}" for i in range(41)),"Fourth"], "note text"
    # Locate references independently of the PDF links and the note bodies.
    pattern = r"(\d)".join(flat(s) for s in segments(case))
    if not huge:
        pattern = "Lead"+pattern+"Closing"
    match = re.fullmatch(pattern,"".join(pages))
    assert match, "body text"
    refs = []
    reference_offsets = [(match.start(i), int(num)) for i, num in enumerate(match.groups(), 1)]
    offset = 0
    for n,body in enumerate(pages,1):
        for position, number in reference_offsets:
            if offset <= position < offset+len(body):
                refs.append([n,number])
        offset += len(body)
    if huge:
        assert [p for p,_ in refs] == [1,115,228], "reference pages"
    if syntra:
        assert [link[:3] for link in links] == [
            [page,page,f"writer-footnote-{i}"] for i,(page,_) in enumerate(refs,1)
        ], "destinations"
    if starts != refs:
        assert native, ("note pages",refs,starts)
        differences.append("note pages")
    expected = [5+sum(p==page for p,_ in refs[:i]) for i,(page,_) in enumerate(refs)]
    if [num for _,num in refs] != expected:
        assert native, ("numbering",refs)
        differences.append("numbering")
    if case=="mixed":
        assert sizes == mixed_sizes(), "font sizes"
    if case=="justify":
        assert len(right)>1 and right[-1]<395, "last line"
        if any(abs(x-396)>1.5 for x in right[:-1]):
            assert native, "justification"
            differences.append("justification")
    if case=="tabs":
        assert len(tabs)==ENDS[-1] and abs(tabs[0]-48)<1, "first line"
        if any(abs(x-36*round(x/36))>1 for x in tabs[1:]):
            assert native, "tab stops"
            differences.append("tab stops")
    return dict(anchors_pt=dict(refs=refs,starts=starts,links=links,right=right,tabs=tabs,
                                page_lengths=list(map(len,pages))),differences=differences)


CONTROLS = {"missing-glyph":"pressure","wrong-note":"mixed","lost-tab":"tabs","ragged-line":"justify","page-order":"huge"}


def damage(name, pdf):
    if name=="page-order":
        pdf.move_page(199,198)
        return
    page = pdf[0]
    if name=="wrong-note":
        pdf.xref_set_key(page.get_links()[0]["xref"],"Dest","/writer-footnote-2")
        return
    word = {"missing-glyph":"X","lost-tab":"X0001","ragged-line":"X0009"}[name]
    box = page.search_for(word)[0]
    center = (box.y0+box.y1)/2
    baseline = next(s["origin"][1] for row in lines(page) for s in row if word in s["text"])
    page.add_redact_annot((box.x0+1,center-1,box.x1-1,center+1))
    page.apply_redactions(images=0,graphics=0)
    if name!="missing-glyph":
        shift = 3 if name=="lost-tab" else -3
        page.insert_text((box.x0+shift,baseline),word,fontsize=10)


def check_failure(name, path, error):
    if name=="page-order":
        assert error.args == (("word order",199,0),), (path,error)
        return
    reason = {"missing-glyph":"body text","wrong-note":"destinations",
              "lost-tab":"tab stops","ragged-line":"justification"}
    assert str(error)==reason[name], (path,error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS, damage, check_failure),
                         check_prints=lambda folder: print_probes.check_pages(folder, CASES))
