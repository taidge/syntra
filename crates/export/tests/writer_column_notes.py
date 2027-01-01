"""Independent checks for body columns above a shared page-wide footnote area."""
import re

import pymupdf

from writer_pictures import W


JOINS = {
    "column-note-next": ("Middle07",),
    "column-note-next-unequal": ("Before31","Middle07"),
    "column-note-next-three": ("Before64","Middle07","After03"),
}


def column_body(first, case):
    count = 65 if case.removesuffix("-edited").endswith("-three") else 32
    return [*(f"Before{i:02}" for i in range(first,count)), "FirstAnchor",
            *(f"Middle{i:02}" for i in range(8)), *(f"Across{i:02}" for i in range(6)),
            "SecondAnchor", *(f"After{i:02}" for i in range(8)), "LastAnchor", "Closing"]


def check_docx(parts, first, case):
    forced = case == "column-note-break"
    document, ids, definitions = parts
    ends = JOINS.get(case, ())
    sections = list(document.iter(W+"sectPr"))
    assert len(sections) == len(ends)+1
    for i, section in enumerate(sections):
        if i:
            assert section.find(W+"type").get(W+"val") == "nextColumn"
            assert section.find(W+"pgNumType").get(W+"start") == str(i*10)
        assert [v.get(W+"val") for v in section.find(W+"footnotePr")] == ["decimal","5","eachPage"]
        cols, = section.findall(W+"cols")
        assert cols.get(W+"sep") == "1"
        if case.endswith("-unequal"):
            assert cols.get(W+"equalWidth") == "0"
            assert [c.get(W+"w") for c in cols] == ["2600","4200"] and cols[0].get(W+"space") == "400"
        else:
            triple = case.endswith("-three")
            assert cols.get(W+"num") == ("3" if triple else "2")
            assert cols.get(W+"space") == ("360" if triple else "400")
    labels = column_body(first,case)
    if forced:
        labels.insert(labels.index("Across00"),"break")
    references = dict(zip(("FirstAnchor","SecondAnchor","LastAnchor"), ids, strict=True))
    for p, label in zip(document.findall(W+"body/"+W+"p"), labels, strict=True):
        assert (p.find(W+"pPr/"+W+"sectPr") is not None) == (label in ends)
        fields = list(p.iter(W+"fldSimple"))
        numbered = ends and label in (*ends,"Across00","Closing")
        assert [field.get(W+"instr").strip() for field in fields] == (
            ["PAGE","SECTIONPAGES","NUMPAGES"] if numbered else [])
        if numbered:
            assert all("".join(field.itertext()) == ("" if first else "999") for field in fields)
            assert "".join(t.text or "" for t in p.findall(W+"r/"+W+"t")) == label+"///"
        elif label == "break":
            assert p.find(W+"r/"+W+"br").get(W+"type") == "column" and not list(p.iter(W+"t"))
        else:
            assert "".join(t.text or "" for t in p.iter(W+"t")) == label
        assert [ref.get(W+"id") for ref in p.iter(W+"footnoteReference")] == (
            [references[label]] if label in references else [])
    assert definitions[ids[0]] == [f"Para{i:03}" for i in range(43)]
    assert definitions[ids[1]] == [" ".join(f"Wrap{i:03}" for i in range(330))]
    assert definitions[ids[2]] == ["ShortNote"]
    return ids


def left_edges(case):
    if case.endswith("-three"):
        return [36,162,288]
    return [36,186 if case.endswith("-unequal") else 226]


def extract_fields(text, page, values):
    def read(match):
        label, *parts = match.groups()
        assert label not in values, label
        values[label] = dict(page=page, values=[int(x) if x else None for x in parts])
        return label
    return re.sub(r"(Before\d{2}|Middle07|Across00|After03|Closing)/(\d+)/(\d*)/(\d+)",read,text)


def section_layout(pdf, case, first, fields, differences):
    # Derive spans from the locations of the actual body labels. Never
    # use the cached field values to decide which page belongs to a section.
    ends = JOINS.get(case, ())
    body = column_body(first,case)
    labels = [body[0], *(body[body.index(end)+1] for end in ends)]
    edges = left_edges(case)
    def position(label):
        (page,x), = [(p.number+1,box.x0) for p in pdf for box in p.search_for(label)]
        col = min(range(len(edges)),key=lambda i:abs(edges[i]-x))
        if abs(edges[col]-x)>2:
            differences.append("different_section_position")
        return [page,col]
    starts = [position(label) for label in labels]
    stops = [position(end) for end in ends]
    transitions = []
    for a,b in zip(stops,starts[1:],strict=True):
        turn = a[1]+1
        expected = [a[0]+int(turn == len(edges)),turn%len(edges)]
        if b != expected and "different_section_turn" not in differences:
            differences.append("different_section_turn")
        transitions.append(dict(end=a,start=b,expected=expected))
    spans = [end[0]-start[0]+1 for start,end in zip(starts,[*stops,[len(pdf),0]],strict=True)]
    assert all(v>0 for v in spans)
    assert set(fields)==set((*ends,"Across00","Closing")), fields
    section = 0
    for label in body:
        if label in fields:
            value = fields[label]
            page = value["page"]
            assert position(label)[0] == page
            value["expected"] = [(section*10 or 1) + page-starts[section][0],spans[section],len(pdf)]
            for observed,want,kind in zip(value["values"],value["expected"],("page","section_pages","total_pages"),strict=True):
                if observed != want and "different_"+kind not in differences:
                    differences.append("different_"+kind)
        if label in ends:
            section += 1
    return dict(transitions=transitions,spans=spans,fields=fields)


def observations(pdf, labels, starts):
    # Capture the consumer's own layout. In particular, a word on the far
    # right may be in a different note column on the same physical line.
    refs, notes, body = {}, {}, {}
    for page in pdf:
        for word in page.get_text("words"):
            if word[4].startswith(("Before","Middle","Across","After","Closing")):
                body[word[4].split("/")[0]] = [page.number+1, round(word[0],2)]
        for label in labels:
            if boxes := page.search_for(label):
                box, = boxes
                refs[label] = [page.number+1, round(box.x0,2), round(box.y0,2)]
    for key, number, _ in starts:
        box, = pdf[number].search_for(key)
        notes[key] = [number+1, round(box.x0,2), round(box.y0,2)]
    page = pdf[notes["Wrap000"][0]-1]
    first_line = []
    for i in range(12):
        boxes = page.search_for(f"Wrap{i:03}")
        if not boxes:
            break
        box, = boxes
        if abs(box.y0-notes["Wrap000"][2]) > 1:
            break
        first_line.append(round(box.x1,2))
    return dict(references=refs, notes=notes, first_line_right=first_line,
                left=sorted({x for _,x in body.values()}),
                turn=[body[label] for label in ("Middle07","Across00")])


def consumer_columns(result, case):
    layout = result["columns"]
    edges = left_edges(case)
    # Allow rounding differences between print drivers.
    if (any(min(abs(x-e) for e in edges)>2 for x in layout["left"])
            or any(not any(abs(x-e)<=2 for x in layout["left"]) for e in edges)):
        result["differences"].append("different_column_width")
    if case == "column-note-break":
        (page,x), (following,y) = layout["turn"]
        if not ((page==following and x<y) or (following==page+1 and x>y)):
            result["differences"].append("different_column_break")
    if result["differences"]:
        result["result"] = "different"


def check_pages(pdf, result, case, first):
    # The text stream alone cannot detect a missing column rule, two
    # superposed tracks, or a continuation hidden under body text.
    triple = case.endswith("-three")
    left = left_edges(case)
    rules = [x-(9 if triple else 10) for x in left[1:]]
    positions, tracks = {}, []
    for page in pdf:
        words = page.get_text("words")
        body = [w for w in words if re.match("Before|Middle|Across|After|Closing|.*Anchor",w[4])]
        notes = [w for w in words if re.search("Wrap|Para|ShortNote",w[4])]
        if not body:
            assert notes
            continue
        if notes:
            assert max(w[3] for w in body) < min(w[1] for w in notes), "column over note"
        counts = [0]*len(left)
        previous = None
        for x,y,_,bottom,label,*_ in body:
            col = min(range(len(left)), key=lambda i:abs(x-left[i]))
            assert abs(x-left[col]) < 1.5, "wrong column width"
            if previous is not None:
                assert col > previous[0] or (col == previous[0] and y > previous[1]), "column order"
            counts[col] += 1
            previous = col,bottom
            positions[label.split("/")[0]] = (page.number+1,col)
        tracks.append(dict(page=page.number+1,lines=counts))
        pixels = page.get_pixmap(colorspace=pymupdf.csGRAY,annots=False)
        for i,x in enumerate(rules):
            if counts[i+1]:
                top = round(min(w[1] for w in body)) + 3
                assert min(pixels.pixel(x+dx,top)[0] for dx in (-1,0,1)) < 205, "missing column rule"
        if case != "column-note-break" and case not in JOINS:
            # All body paragraphs are single lines with identical spacing.
            # Fill every earlier track before advancing to another page.
            assert counts == sorted(counts,reverse=True)
            if max(counts)-min(counts)>1:
                assert counts[-1] < max(counts) and counts[:-1] == [max(counts)]*(len(counts)-1)
    if case == "column-note-break":
        assert positions["Middle07"][1] == 0 and positions["Across00"][1] == 1, "lost column break"
    if triple:
        assert tracks[0]["lines"] == [17,17,17]
    else:
        edited = [12,12] if case=="column-note-next-unequal" else [13,12]
        assert tracks[0]["lines"] == (edited if first else [16,16])
    assert all(len(parts) >= 2 for parts in result["fragments"].values())
    assert result["starts"][0] == (2 if triple or not first or case=="column-note-next-unequal" else 1)
    observation = result["columns"]
    assert all(42 <= x <= 46 for _,x,_ in observation["notes"].values())
    assert observation["first_line_right"][-1] > 355, "narrow note"
    return dict(result,tracks=tracks)


def section_faults(data, case):
    if case not in JOINS:
        return
    if case == "column-note-next":
        # Keep text order, links and all three fields intact. Put the first
        # line of the second section just below the end of the first one.
        with pymupdf.open(stream=data,filetype="pdf") as pdf:
            page, = [p for p in pdf if p.search_for("Across00")]
            lines = page.get_text("words")[:3]
            assert [w[4].split("/")[0] for w in lines] == ["Middle06","Middle07","Across00"]
            for word in lines:
                page.add_redact_annot(word[:4],fill=False)
            page.apply_redactions(images=0,graphics=0)
            for i, word in reversed(list(enumerate(lines))):
                page.insert_text((lines[0][0],lines[0][3]-2+i*16),word[4],fontsize=10,overlay=False)
            yield "section_turn",pdf.tobytes()
    # Replace just the closing counter line in the PDF. All source XML,
    # anchors, note links and physical section boundaries stay unchanged.
    for index,kind in enumerate(("page","section_pages","total_pages"),1):
        with pymupdf.open(stream=data,filetype="pdf") as pdf:
            page = pdf[-1]
            word, = [w for w in page.get_text("words") if w[4].startswith("Closing/")]
            rect = pymupdf.Rect(word[:4])
            parts = word[4].split("/")
            parts[index] = "999" if index==2 else str(int(parts[index])+1)
            page.add_redact_annot(rect,fill=False)
            page.apply_redactions(images=0,graphics=0)
            page.insert_text((rect.x0,rect.y1-2),"/".join(parts),fontsize=10)
            yield kind,pdf.tobytes()


def controls(data, case, raw, check, consumer):
    for kind,damaged in section_faults(data,case):
        fault = "different_"+kind
        result = consumer(damaged,case)
        assert result["result"] == "different" and result["differences"] == [fault]
        try:
            check(damaged)
        except AssertionError as error:
            assert error.args == ((case,[fault]),), error
        else:
            raise AssertionError("Accepted "+fault)
        yield case+"-"+kind.replace("_","-")

    # Keep the source text, order, page and link targets unchanged.
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        x = left_edges(case)[-1] - (9 if case.endswith("-three") else 10)
        pdf[0].draw_rect((x-2,36,x+2,292),color=None,fill=(1,1,1))
        covered = pdf.tobytes()
    trials = [("missing column rule",covered)]
    if case in ("column-note","column-note-unequal"):
        other = "column-note" if case.endswith("-unequal") else "column-note-unequal"
        trials.append(("wrong column width",raw[other+".pdf"]))
    if case == "column-note-break":
        trials.append(("lost column break",raw["column-note.pdf"]))
    for fault, damaged in trials:
        try:
            check(damaged)
        except AssertionError as error:
            assert str(error) == fault, (case,error)
        else:
            raise AssertionError("Missed "+fault)
        if fault != "missing column rule":
            expected = "different_column_break" if case=="column-note-break" else "different_column_width"
            result = consumer(damaged,case)
            assert result["result"] == "different" and result["differences"] == [expected]
        yield case+"-"+fault.replace(" ","-")
