"""Single-paragraph body spanning several pages, with references inside the text."""

import re

import pymupdf

from writer_pictures import W

CASES = ("long-body-lines", "long-body-wrap", "long-body-flow")


def source(case, paragraph, package):
    manual = case == "long-body-lines"
    numbers = [15,16,40,61] if manual else [82,91,227,352]
    labels = [f"Line{i:03}" if manual else f"Word{i:03}" for i in range(70 if manual else 405)]
    before = "".join(paragraph(f"Lead{i:02}") for i in range(6))
    runs = ""
    start = 0
    for note, end in enumerate([*numbers,len(labels)-1],1):
        words = labels[start:end+1]
        separator = "</w:t><w:br/><w:t>" if manual else " "
        style = "<w:rPr><w:b/></w:rPr>" if note==3 else ""
        mark = f'<w:footnoteReference w:id="{note}"/>' if note<=4 else ""
        runs += f'<w:r>{style}<w:t xml:space="preserve">'+separator.join(words)+f'</w:t>{mark}</w:r>'
        if mark:
            runs += '<w:r><w:br/></w:r>' if manual else '<w:r><w:t xml:space="preserve"> </w:t></w:r>'
        start = end+1
    props = '<w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/><w:ind w:firstLine="240"/>'
    body = before + f"<w:p><w:pPr>{props}</w:pPr>{runs}</w:p>"
    notes = [(i, f"Body{i:02}") for i in range(1,5)]
    if case == "long-body-flow":
        notes[2] = (3,[f"Para{i:03}" for i in range(41)])
    return package(body+paragraph("Closing"),notes)


def expected(case, first):
    if case == "long-body-lines":
        prefix, count, anchors = "Line",70,[15,16,40,61]
    else:
        prefix, count, anchors = "Word",405,[82,91,227,352]
    story = [f"{prefix}{i:03}" for i in range(count)]
    notes = [[f"Body{i:02}"] for i in range(1,5)]
    if case == "long-body-flow":
        notes[2] = [f"Para{i:03}" for i in range(41)]
    labels = [story[i] for i in anchors]
    return [*(f"Lead{i:02}" for i in range(first,6)),*story,"Closing"], labels, notes


def check_source(parts, case, first):
    document,ids,definitions = parts
    story, labels, notes = expected(case,first)
    paras = document.findall(W+"body/"+W+"p")
    assert len(paras) == 8-first
    assert paras[-2].find(W+"pPr/"+W+"ind").get(W+"firstLine")=="240"
    assert [definitions[key] for key in ids] == notes
    bold = [word for run in paras[-2].iter(W+"r") if run.find(W+"rPr/"+W+"b") is not None
            for node in run.iter(W+"t") for word in node.text.split()]
    assert bold == story[story.index(labels[1])+1:story.index(labels[2])+1]
    text = []
    refs, breaks = [], []
    for p in paras:
        for node in p.iter():
            if node.tag==W+"t":
                text.extend(node.text.split())
            elif node.tag==W+"footnoteReference":
                refs.append(text[-1])
            elif node.tag==W+"br":
                breaks.append(text[-1])
    assert text == story and refs == labels
    assert breaks == ([f"Line{i:03}" for i in range(69)] if case.endswith("-lines") else [])
    return ids


def contents(pdf, case, first, ids=None):
    expected_body, anchors, notes = expected(case,first)
    body, footer, rows, refs, starts, differences = [],[],[],[],[],[]
    first_words = [note[0] for note in notes]
    bold = []
    for number,page in enumerate(pdf,1):
        text = "".join(page.get_text(sort=True).split())
        tokens = re.findall(r"(?:Line|Word|Para)\d{3}|(?:Lead|Body)\d{2}|Closing|\d",text)
        assert tokens and "".join(tokens) == text, (number,text[:100])
        for block in page.get_text("dict")["blocks"]:
            for line in block.get("lines",[]):
                for span in line["spans"]:
                    if span["flags"] & pymupdf.TEXT_FONT_BOLD:
                        bold.extend(re.findall(r"(?:Line|Word)\d{3}",span["text"]))
        lines = []
        foot = []
        digits = 0
        for i,word in enumerate(tokens):
            if word.isdecimal():
                continue
            if word.startswith(("Body","Para")):
                footer.append(word)
                if word in first_words:
                    assert i>0 and tokens[i-1].isdecimal()
                    starts.append([number,int(tokens[i-1])])
                    digits += 1
            else:
                body.append(word)
                if word in anchors:
                    assert tokens[i+1].isdecimal()
                    refs.append([number,int(tokens[i+1])])
                    digits += 1
        assert digits == sum(w.isdecimal() for w in tokens)
        for x,y,_,bottom,token,*_ in page.get_text("words"):
            if re.match(r"\d?(?:Body|Para)",token):
                foot.append(y)
            elif token.startswith(("Line","Word","Lead","Closing")):
                if not lines or abs(lines[-1][2]-y)>4:
                    lines.append((token,x,y,bottom))
        if ids is not None and lines:
            assert all(abs(x-(48 if label.startswith(("Word000","Line000")) else 36))<1
                       for label,x,_,_ in lines), "indent"
            assert all(abs(y-lines[0][2]-i*16)<1.2 for i,(_,_,y,_) in enumerate(lines)), "spacing"
            assert lines[-1][3]<min(foot,default=321), "overlap"
        rows.append(len(lines))
    assert body==expected_body and footer==sum(notes,[]), "missing or reordered text"
    assert len(refs)==len(starts)==4
    if bold!=expected_body[expected_body.index(anchors[1])+1:expected_body.index(anchors[2])+1]:
        differences.append("different_bold_range")
    if any(page!=dest for (page,_),(dest,_) in zip(refs,starts,strict=True)):
        differences.append("detached_note")
    if any(n!=5+sum(prev==page for prev,_ in refs[:i]) for i,(page,n) in enumerate(refs)):
        differences.append("different_start")
    if any(n!=label for (_,n),(_,label) in zip(refs,starts,strict=True)):
        differences.append("different_label")
    if ids is not None:
        assert not differences, differences
        # With 284 pt of printable height there is room for 17 full lines,
        # 16 above a short footnote and 15 above two. No global reservation.
        if case == "long-body-flow":
            # The first sheet of the continued note ends after its anchor.
            # Its final page has room for the next lines of the same paragraph.
            tail, = [p.number for p in pdf if p.search_for("Para040")]
            assert rows[tail] > 0 and len(pdf)==6, "unused continuation space"
        else:
            for number,count in enumerate(rows[:-1],1):
                on_page = sum(p==number for p,_ in refs)
                assert count == 17-on_page, "unused body space"
        assert sum(len(p.get_links()) for p in pdf)==4
        for i, (number,_) in enumerate(refs):
            page = pdf[number-1]
            anchor, = page.search_for(anchors[i])
            target, = page.search_for(first_words[i])
            link, = [link for link in page.get_links() if link.get("nameddest")=="writer-footnote-"+ids[i]]
            assert link["page"]==page.number and link["from"].intersects(anchor+(0,0,9,0)), "destination"
            assert target.y0 > anchor.y1
    return dict(result="different" if differences else "matched",differences=differences,
                pages=len(pdf),rows=rows,anchors=refs,starts=starts)


def controls(data, case, ids):
    for kind, reason in (("missing-word","missing or reordered text"),("swapped-targets","destination")):
        with pymupdf.open(stream=data,filetype="pdf") as pdf:
            if kind=="missing-word":
                label = "Line058" if case.endswith("lines") else "Word194"
                page, = [p for p in pdf if p.search_for(label)]
                word, = page.search_for(label)
                page.add_redact_annot(word,fill=False)
                page.apply_redactions(images=0,graphics=0)
            else:
                # The first two anchors are on the same page. A validator
                # checking only page numbers would miss the swapped targets.
                page = next(p for p in pdf if len(p.get_links())==2)
                for link, other in zip(page.get_links(),reversed(ids[:2]),strict=True):
                    pdf.xref_set_key(link["xref"],"Dest","/writer-footnote-"+other)
            damaged = pdf.tobytes()
        with pymupdf.open(stream=damaged,filetype="pdf") as pdf:
            try:
                contents(pdf,case,0,ids)
            except AssertionError as error:
                assert str(error)==reason,(case,kind,error)
            else:
                raise AssertionError("Accepted "+kind)
        yield case+"-"+kind
