"""Check continued footnote tables independently from the pagination planner."""
from collections import Counter
from io import BytesIO
import re
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf
from writer_pictures import W

MERGES = (9, 17)
INNER = (4, 28)
FIELDS = (4, 15, 32)


def covered(index, stem):
    if stem.startswith("note-grid-tall"):
        return index > 0
    return index-1 in MERGES or (stem.startswith("note-grid-cross") and index < 2)


def intro(stem):
    return [] if stem.endswith("-edited") else [f"Intro{i:02}" for i in range(6)]


def check_docx(data, stem, document, ids, definitions):
    edited = stem.endswith("-edited")
    assert definitions[ids[0]] == (["Detail"] if stem == "note-grid-last" else ["Detail","Balance"])
    assert definitions[ids[1]] == ["ShortNote"]
    def text(node):
        return "".join(n.text or "" for n in node.iter(W+"t"))
    body = document.findall(W+"body/"+W+"p")
    assert list(map(text,body)) == intro(stem) + ["Anchor"] + [f"After{i:02}" for i in range(9)]
    assert [text(p) for p in body if p.find(".//"+W+"footnoteReference") is not None] == ["Anchor","After03"]
    with ZipFile(BytesIO(data)) as package:
        part = "word/footnotes.xml" if edited else "word/notes/footnote-entries.xml"
        notes = ET.fromstring(package.read(part))
    note, = [n for n in notes if n.get(W+"id") == ids[0]]
    table, = note.findall(W+"tbl")
    assert len(list(notes.iter(W+"tbl"))) == 3
    crossing = stem.startswith("note-grid-cross")
    def merge(cell):
        return [m.get(W+"val","continue") for m in cell.iter(W+"vMerge")]
    rows = table.findall(W+"tr")
    headers, rows = rows[:-34], rows[-34:]
    assert len(rows) == 34
    assert all(row.find(".//"+W+"cantSplit") is not None for row in headers+rows)
    assert all(row.find(".//"+W+"tblHeader") is not None for row in headers)
    labels = [[text(c) for c in row.findall(W+"tc")] for row in headers]
    if crossing:
        assert labels == [["Summary","Ledger"],["","Amount"]]
        assert [merge(row) for row in headers] == [["restart"],["continue"]]
        assert headers[0].find(W+"tc/"+W+"tcPr/"+W+"shd").get(W+"fill").upper() == "93C5FD"
    else:
        assert labels == [["Summary"]]
        assert headers[0].find(".//"+W+"gridSpan").get(W+"val") == "2"
    for i, row in enumerate(rows):
        assert row.find(".//"+W+"tblHeader") is None
        left, right = row.findall(W+"tc")
        continuation = covered(i, stem)
        assert text(left) == ("" if continuation else f"Key{i:02}")
        restart = i == 0 if stem.startswith("note-grid-tall") else i in MERGES
        assert merge(left) == (["restart"] if restart else ["continue"] if continuation else [])
        if restart and i == 0:
            assert left.find(".//"+W+"shd").get(W+"fill").upper() == "93C5FD"
        simple = list(right.iter(W+"fldSimple"))
        assert [f.get(W+"instr").strip() for f in simple] == (["PAGE"] if i in FIELDS else [])
        if edited:
            assert all(f.get(W+"dirty") == "true" and not text(f) for f in simple)
        expected = f"Data{i:02}"
        if i in FIELDS:
            expected += " P " + ("" if edited else "STALE")
        if i in INNER:
            inner, = right.findall(W+"tbl")
            assert text(inner) == f"Inner{i:02}"
            expected += f"Inner{i:02}Tail{i:02}"
        assert text(right) == expected


def check_readback(notes, stem):
    # Writer can expose the outer table after its children. Do not use
    # the component enumeration order to infer parentage.
    last = stem == "note-grid-last"
    assert notes["footnotes"] == [
        dict(before="r",after="\r\n",paragraphs=[] if last else ["Detail","Balance"]),
        dict(before="3",after="\r\n",paragraphs=["ShortNote"])]
    assert not notes["endnotes"]
    outer, = [table for table in notes["tables"] if "B2" in table]
    nested = [t for t in notes["tables"] if "B2" not in t]
    assert nested == [{"A1":[f"Inner{i:02}"]} for i in INNER]
    crossing = stem.startswith("note-grid-cross")
    expected = {"A1":["Summary"]}
    if crossing:
        expected.update(B1=["Ledger"], B2=["Amount"])
    for i in range(34):
        row = i + (3 if crossing else 2)
        if not covered(i, stem):
            expected[f"A{row}"] = [f"Key{i:02}"]
        value = f"Data{i:02}"
        if i in FIELDS:
            value += " P 1" if last else " P 2"
        cell = [value]
        if i in INNER:
            cell.extend(({"A1":[f"Inner{i:02}"]}, f"Tail{i:02}"))
        expected[f"B{row}"] = cell
    assert outer == expected, (stem,outer)


def painted_lines(page, label):
    """Count inked scan lines at 216 dpi, including text hidden from extraction."""
    boxes = [run["bbox"] for run in page.get_texttrace()
             if "".join(chr(c[0]) for c in run["chars"]).startswith(label)]
    assert len(boxes) == 1, (page.number+1, label, boxes)
    pix = page.get_pixmap(clip=pymupdf.Rect(boxes[0]), matrix=pymupdf.Matrix(3, 3),
                          colorspace=pymupdf.csGRAY)
    ink = pix.samples_mv
    return sum(min(ink[i:i+pix.width]) < 128 for i in range(0, len(ink), pix.width))


def external_pages(pdf, stem):
    # A complete UNO cell tree can still yield a clipped print. Record the
    # exact visible prefix separately, including the partially painted row.
    text = ["".join(p.get_text().split()) for p in pdf]
    last = stem == "note-grid-last"
    edited = stem.endswith("-edited")
    crossing = stem.startswith("note-grid-cross")
    tall = stem.startswith("note-grid-tall")
    assert len(text) == (2 if last else 4), (stem, len(text))
    index = 0 if last else 2
    count = text[index].count("Data")
    # The alternate reader can paint one more complete row. Some earlier
    # exports also paint the very top of a subsequent line in the edited file.
    extent = count + int(crossing)
    assert extent in ((7,) if last else (13, 14, 15) if edited else (13, 14)), (stem, extent)
    clipped = extent == 15
    page = pdf[index]
    assert painted_lines(page, f"Data{count-1:02}") >= 16, (stem, count-1, "incomplete row")
    hidden = not last and extent == 13
    if hidden or clipped:
        lines = painted_lines(page, f"Data{count:02}")
        assert (0 < lines < 9 if clipped else lines == 0), (stem, count, lines)
    grid = "SummaryLedgerAmount" if crossing else "Summary"
    for i in range(count):
        if not covered(i, stem):
            grid += f"Key{i:02}"
        grid += f"Data{i:02}"
        if i == 4:
            grid += "P1Tail04" if last else "P3Inner04Tail04"
    pre = "".join(intro(stem))+"Anchor1"
    after = "".join(f"After{i:02}" + (("1" if last else "2") if i == 3 else "") for i in range(9))
    if last:
        expected = [pre+"1"+grid, after+"1ShortNote"]
    else:
        partial = "Dt15P3" if tall else "K14Dt14" if crossing else "K15Dt15P3"
        expected = [pre+after+"1Detail", "", grid+(partial if clipped else ""), "Balance2ShortNote"]
    assert text == expected, (stem,text)
    return dict(result="diverged", pages=len(pdf), complete_rows=count, missing=list(range(count,34)),
                blank_pages=[p for p,t in enumerate(text,1) if not t],
                clipped=[count] if clipped else [], hidden=[count] if hidden else [],
                missing_inner=[4,28] if last else [28],
                missing_intro=last)


def check_pages(pdf, stem, *, libreoffice=False, links=False):
    if libreoffice:
        return external_pages(pdf, stem)
    last = stem == "note-grid-last"
    crossing = stem.startswith("note-grid-cross")
    tall = stem.startswith("note-grid-tall")
    all_rows, starts, headers, following, fields = [], [], [], [], {}
    seen = Counter()
    for page in pdf:
        p = page.number+1
        words = page.get_text("words")
        assert words and abs(page.rect.height-360)<1 and abs(page.rect.width-432)<1
        # Body and positioned footers are painted in different orders. Use
        # physical coordinates, not the content-stream order.
        rows = sorted((int(t[4:]), y) for x,y,_,_,t,*_ in words if re.fullmatch(r"Data\d\d",t))
        lines = sorted(rows, key=lambda r:r[1])
        assert lines == rows
        all_rows.extend(i for i,_ in rows)
        def one(label):
            hits = [w for w in words if w[4] == label]
            assert len(hits) == 1, (stem,p,label,hits)
            return hits[0]
        def visible(word):
            pix = page.get_pixmap(matrix=pymupdf.Matrix(2,2), clip=pymupdf.Rect(word[:4]) + (1,1,-1,-1), colorspace=pymupdf.csGRAY)
            assert pix.samples and min(pix.samples) < 145, (p,word)
        def same_line(label, y):
            word = one(label)
            assert abs(word[1]-y) < 2
            visible(word)
            return word
        for x,y,right,bottom,t,*_ in words:
            assert 33 <= x < right <= 399 and 32 <= y < bottom <= 324, (p,t,x,y,right,bottom)
            seen[t] += 1
        following.extend([p for word in words if word[4].startswith("After")])
        if rows:
            starts.append(rows[0][0])
            headers.append(p)
            head = one("Summary")
            visible(head)
            previous = head[1]
            if crossing or tall:
                image = page.get_pixmap()
                def shaded(word, expected):
                    rgb = image.pixel(130, int((word[1]+word[3])/2))
                    color = (147,197,253) if expected else (255,255,255)
                    assert max(abs(x-y) for x,y in zip(rgb,color)) <= 3, (p,word,rgb)
            if crossing:
                ledger = one("Ledger")
                amount = one("Amount")
                assert ledger[2] > head[2] and abs(ledger[0]-amount[0]) < 2
                assert ledger[1]+8 < amount[1] and ledger[1]-2 <= previous <= amount[1]+2
                visible(ledger)
                visible(amount)
                previous = amount[1]
                shaded(ledger, True)
                shaded(amount, True)
            for index, y in rows:
                assert y-previous >= 8, (index,previous,y)
                data = same_line(f"Data{index:02}",y)
                if crossing:
                    assert abs(data[0]-ledger[0]) < 2
                elif tall:
                    assert data[0] > head[2]+40
                if crossing or tall:
                    shaded(data, tall or index < 2)
                if not covered(index, stem):
                    key = same_line(f"Key{index:02}",y)
                    assert data[0] - key[2] > 40
                else:
                    assert tall or index == 0 or rows[0][0] != index, "split vertical merge"
                if index in FIELDS:
                    labels = sorted([w for w in words if w[0] >= data[2] and abs(w[1]-y)<2])
                    assert "".join(w[4] for w in labels) == f"P{p}", (p,index,labels)
                    for w in labels:
                        visible(w)
                    fields[str(index)] = p
                previous = y
                if index in INNER:
                    for prefix in ("Inner","Tail"):
                        part = one(f"{prefix}{index:02}")
                        assert part[1] > previous+8 and abs(part[0]-data[0]) < 15
                        visible(part)
                        previous = part[1]
            if p == 1:
                assert one("Anchor5")[1] < one("Detail")[1] < head[1]
            body = [w[3] for w in words if w[4].startswith("After")]
            if body:
                assert max(body) < head[1], (p, body, head)
            if rows[-1][0] == 33:
                if not last:
                    balance = one("Balance")
                    assert previous+8 < balance[1]
                    previous = balance[1]
                if links:
                    assert previous > 275
                if any(w[4] == "ShortNote" for w in words):
                    assert one("ShortNote")[1] > previous+8
        if links:
            targets = [(a.get("nameddest"),a.get("page")) for a in page.get_links()]
            expected = {1:[("writer-footnote-1",0)], 3:[("writer-footnote-2",2)]}
            assert targets == expected.get(p,[]), targets
    assert all_rows == list(range(34))
    assert headers == list(range(1,len(headers)+1))
    assert len(headers) >= 2
    expected = [*intro(stem),"Anchor5","Detail","ShortNote","5","5",*(["Summary"]*len(headers))]
    if crossing:
        expected += ["Ledger","Amount"]*len(headers)
    expected += [f"After{i:02}" + ("5" if i==3 else "") for i in range(9)]
    expected += [f"Key{i:02}" for i in range(34) if not covered(i, stem)]
    expected += [f"Data{i:02}" for i in range(34)]
    expected += [prefix+f"{i:02}" for i in INNER for prefix in ("Inner","Tail")]
    expected += [v for p in fields.values() for v in ("P",str(p))]
    if not last:
        expected.append("Balance")
    assert seen == Counter(expected), (seen-Counter(expected), Counter(expected)-seen)
    if links:
        assert len(pdf) == 3
        expected_starts = {
            "note-grid": [0,9,31],
            "note-grid-last": [0,9,31],
            "note-grid-edited": [0,19],
            "note-grid-cross": [0,9,30],
            "note-grid-cross-edited": [0,17],
            "note-grid-tall": [0,10,32],
            "note-grid-tall-edited": [0,19],
        }
        assert starts == expected_starts[stem], (stem,starts)
        second = {"note-grid-edited":3, "note-grid-cross-edited":1, "note-grid-tall-edited":3}.get(stem,0)
        assert following == [2]*second+[3]*(9-second)
    return dict(result="matched", pages=len(pdf), headers=headers, starts=starts, fields=fields, following=following)


def controls(data, stem):
    faults = {
        "note-grid": ("covered-header","missing-inner","wrong-page","misaligned-cell","detached-note","extra-page"),
        "note-grid-cross": ("covered-subheader","lost-fill","extended-fill"),
        "note-grid-tall": ("lost-continuation","replayed-owner"),
    }[stem]
    for fault in faults:
        with pymupdf.open(stream=data,filetype="pdf") as pdf:
            page = pdf[2]
            if fault == "replayed-owner":
                row, = page.search_for("Data33")
                page.insert_text((44,row.y1-2),"Key00")
            elif fault == "lost-continuation":
                row, = page.search_for("Data33")
                page.draw_rect((120,row.y0,140,row.y1),color=None,fill=(1,1,1))
            elif fault in ("lost-fill","extended-fill"):
                erase = fault == "lost-fill"
                page = pdf[0 if erase else 1]
                row, = page.search_for("Data01" if erase else "Data09")
                page.draw_rect((120,row.y0,140,row.y1),color=None,fill=(1,1,1) if erase else (.58,.77,.99))
            elif fault == "extra-page":
                pdf.new_page()
            elif fault == "detached-note":
                link, = page.get_links()
                page.delete_link(link)
            elif fault.startswith("covered-"):
                header, = page.search_for("Summary" if fault == "covered-header" else "Amount")
                page.draw_rect(header,color=None,fill=(1,1,1))
            else:
                if fault == "missing-inner":
                    page = pdf[1]
                    rect, = page.search_for("Inner28")
                elif fault == "wrong-page":
                    rect, = [pymupdf.Rect(w[:4]) for w in page.get_text("words") if w[4]=="3"]
                else:
                    rect, = page.search_for("Key31")
                page.add_redact_annot(rect)
                page.apply_redactions()
                if fault == "wrong-page":
                    page.insert_text((rect.x0,rect.y1-2),"2")
                if fault == "misaligned-cell":
                    page.insert_text((rect.x0,rect.y1-8),"Key31")
            damaged = pdf.tobytes()
        try:
            with pymupdf.open(stream=damaged,filetype="pdf") as pdf:
                check_pages(pdf,stem,links=True)
        except AssertionError:
            yield stem+"-"+fault
        else:
            raise AssertionError("Missed note grid fault "+fault)
