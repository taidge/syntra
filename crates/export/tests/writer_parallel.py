"""Check both cell stories independently, including their repeated links."""
from collections import Counter
import re
import pymupdf

from writer_pictures import W


ROWS = {"West": [f"A{i:02}" for i in range(43)], "East": [f"B{i:02}" for i in range(16)]}
LATER = {"West":"South","East":"North"}


def row_names(stem,title):
    if "multi" not in stem:
        return ROWS[title]
    side = next(k for k,v in LATER.items() if title in (k,v))
    cut = 22 if side=="West" else 11
    return ROWS[side][:cut] if side==title else ROWS[side][cut:]


NOTES = {"West": [f"Gold{i:03}" for i in range(35)],
         "B06": [f"Blue{i:03}" for i in range(31)], "A31": ["ShortNote"]}
FIELDS = {"A04","A26","A40","B03","B12"}
TOKENS = re.compile(r"Lead\d{2}|Overview|Side|Key|Stamp|Axis|Tag|Seal|Cap|Cut|Hidden|Edge|Pause|EndGrid|West|East|South|North|[AB]\d{2}|Closing|(?:Gold|Blue)\d{3}|ShortNote|P|\d")


def source(parts, stem, first, *, repeat="control"):
    root, ids, definitions = parts
    reverse = "reverse" in stem

    def text(node):
        return next((v.text or "" for v in node.iter(W+"t")), "")

    paragraphs = root.findall(W+"body/"+W+"p")
    assert list(map(text, paragraphs)) == [*(f"Lead{i:02}" for i in range(first,12)), "Closing"]
    table, = root.findall(W+"body/"+W+"tbl")
    multi, cross = "multi" in stem, "cross" in stem
    merged = "merge" in stem
    vertical = "vertical" in stem
    minimum = "minimum" in stem
    for grid in table.iter(W+"tbl"):
        borders = grid.find(W+"tblPr/"+W+"tblBorders")
        if minimum or (grid is table and merged):
            assert borders is not None
            assert {e.tag for e in borders} == {W+k for k in ("top","bottom","insideH")}
            assert all(e.get(W+"val")=="single" and e.get(W+"sz")=="6" for e in borders)
        else:
            assert borders is None
    head, *body = table.findall(W+"tr")
    assert text(head) == "Overview"
    assert head.find(W+"tc/"+W+"tcPr/"+W+"gridSpan").get(W+"val")==("3" if merged or vertical else "2")
    def skip_covered(header, rows, heights):
        def spans(row,kind):
            cells = row.findall(W+"tc")
            for c in cells:
                assert c.find(W+"tcPr/"+W+"vMerge").get(W+"val","continue")==kind
            return [int(s.get(W+"val")) if (s:=c.find(W+"tcPr/"+W+"gridSpan")) is not None else 1 for c in cells]
        columns = spans(header,"restart")
        for expected in heights:
            row = rows.pop(0)
            height = row.find(W+"trPr/"+W+"trHeight")
            assert int(height.get(W+"val"))==expected and height.get(W+"hRule")=="exact"
            assert not text(row) and spans(row,"continue")==columns

    if "covered" in stem:
        skip_covered(head,body,[240,160])
    headings = ["East","West"] if reverse else ["West","East"]
    widths = [2800 if h=="East" else 4000 for h in headings]
    if merged:
        widths.append(1150)
        def merges(row):
            return [m.get(W+"val","continue") for m in row.findall(W+"tc/"+W+"tcPr/"+W+"vMerge")]
        assert merges(body[0])==["restart"]*3
        assert text(body[0].findall(W+"tc")[-1])=="Stamp"
        covered = body.pop(1)
        assert merges(covered)==["continue"]*3 and not text(covered)
        assert merges(body[1])==merges(body[2])==["continue"] and not merges(body[3])
    if cross:
        widths.append(900)

    def check_height(row,twips,rule):
        height, = row.findall(W+"trPr/"+W+"trHeight")
        assert height.get(W+"hRule")==rule and height.get(W+"val")==str(twips)

    fixed_grid = None
    if minimum:
        check_height(body[0],2240,"atLeast")
    if vertical:
        widths.append(1150)
        direction = "btLr" if reverse else "tbRl"
        def vertical_text(row):
            cell = row.findall(W+"tc")[-1]
            assert cell.find(W+"tcPr/"+W+"textDirection").get(W+"val")==direction
            return [text(p) for p in cell.findall(W+"p")]
        assert vertical_text(body[0])==["Axis","Tag"]
        if minimum:
            fixed = body.pop()
            check_height(fixed,720,"exact")
            assert vertical_text(fixed)==["Edge"]
            fixed_grid, = fixed.findall(W+"tc/"+W+"tbl")
            assert list(map(text,fixed_grid.findall(W+"tr")))==["Seal","Cap","Cut","Hidden"]
    assert [int(col.get(W+"w")) for col in table.find(W+"tblGrid")] == widths
    assert len(body)==(4 if multi else 1)
    if multi:
        assert [text(body[i]) for i in (1,3)]==["Pause","EndGrid"]

    def crossing(grid,label):
        top,first = grid.findall(W+"tr")[:2]
        cells = [r.findall(W+"tc")[-1] for r in (top,first)]
        assert [text(c) for c in cells]==[label,""]
        assert [c.find(W+"tcPr/"+W+"vMerge").get(W+"val","continue") for c in cells]==["restart","continue"]

    if cross:
        crossing(table,"Side")
        assert body[0].findall(W+"tc")[-1].find(W+"tcPr/"+W+"vMerge").get(W+"val","continue")=="continue"
        assert body[1].findall(W+"tc")[-1].find(W+"tcPr/"+W+"vMerge").get(W+"val","continue")=="continue"
        assert body[2].find(W+"trPr/"+W+"gridAfter").get(W+"val")=="1"
    for i,group in enumerate(body[::2]):
        cells = group.findall(W+"tc")
        assert len(cells)==2+int(merged or vertical or (cross and i==0))
        for cell,side in zip(cells[:2],headings,strict=True):
            title = LATER[side] if i else side
            if "text" in stem and side=="East":
                assert not cell.findall(W+"tbl")
                rows = cell.findall(W+"p")
            else:
                grid, = cell.findall(W+"tbl")
                assert cell[-1].tag == W+"p" and not text(cell[-1])
                if cross and title=="South":
                    crossing(grid,"Key")
                h,*rows = grid.findall(W+"tr")
                assert text(h)==title
                if "covered" in stem and side=="West":
                    skip_covered(h,rows,[480])
                    if title=="South":
                        assert rows[0].findall(W+"tc")[-1].find(W+"tcPr/"+W+"vMerge").get(W+"val","continue")=="continue"
            assert list(map(text,rows)) == row_names(stem,title)
            for row in rows:
                instructions = [v.get(W+"instr") for v in row.iter(W+"fldSimple")]
                instructions += [v.text for v in row.iter(W+"instrText")]
                assert [s.strip() for s in instructions] == (["PAGE"] if text(row) in FIELDS else [])
                spacing = row.find(".//"+W+"spacing")
                assert int(spacing.get(W+"line")) == (320 if side=="West" else 640)
    for grid in root.iter(W+"tbl"):
        enabled = repeat=="control" or repeat==("inner-once" if grid is table else "outer-once")
        for i,row in enumerate(grid.findall(W+"tr")):
            mark = row.find(W+"trPr/"+W+"tblHeader")
            assert (mark is not None and mark.get(W+"val","true") in ("true","1","on")) == (enabled and grid is not fixed_grid and i==0)
    labels = [text(p) for p in root.iter(W+"p") if p.find(".//"+W+"footnoteReference") is not None]
    refs = dict(zip(labels,ids,strict=True))
    assert {label:definitions[n] for label,n in refs.items()} == NOTES
    return refs


def printed_page(pg, rows, refs, starts, ids, stem):
    # Check actual positions as well as text extraction. A copied header
    # number can be hidden by a white rectangle or link to a different note.
    words = pg.get_text("words")
    assert words and abs(pg.rect.width-432)<1 and abs(pg.rect.height-360)<1
    assert all(34 <= w[0] < w[2] <= 398 and 34 <= w[1] < w[3] <= 322 for w in words)
    footer = [w for w in words if re.search("Gold|Blue|ShortNote",w[4])]
    body = [w for w in words if w not in footer and not w[4].isdigit()]
    if body and footer:
        assert max(w[3] for w in body) < min(w[1] for w in footer), "footer overlaps body"
    plain = "text" in stem
    reverse = "reverse" in stem
    for left,right in (("West","East"),("South","North")):
        if rows.get(left) and rows.get(right):
            west, = pg.search_for(left)
            east, = pg.search_for(rows[right][0] if plain else right)
            assert (west.x0 > east.x0) == reverse, "column order"
    for title,group in rows.items():
        if group:
            bare = plain and title=="East"
            head, = pg.search_for(group[0] if bare else title)
            prev = None if bare else head
            for name in group:
                box, = pg.search_for(name)
                assert abs(box.x0-head.x0)<1 and (prev is None or prev.y1 < box.y0), "row position"
                prev = box
    for label,peer in (("Side","Overview"),("Key","South")):
        for box in pg.search_for(label):
            other, = pg.search_for(peer)
            assert box.x0>other.x1 and abs(box.y0-other.y0)<1, "merged column"
    for left,right in LATER.items():
        if rows.get(left) and rows.get(right):
            first, = pg.search_for(left)
            second, = pg.search_for(right)
            pauses = pg.search_for("Pause")
            assert len(pauses)==1, "row_boundaries"
            last, = pg.search_for(rows[left][-1])
            pause = pauses[0]
            assert abs(first.x0-second.x0)<1 and last.y1<pause.y0<pause.y1<second.y0, "row transition"
    if "minimum" in stem:
        borders = sorted({r.y0 for d in pg.get_drawings() if (r:=d["rect"]).x0<40
                          and r.width>50 and 0<r.height<2})
        if "A00" in rows["West"]:
            assert len(borders)>=3 and abs(borders[2]-borders[1]-112)<1, "row minimum"
        if "A42" in rows["West"] and "-edited" in stem:
            assert len(borders)>=3 and borders[2]-borders[1]<90, "repeated minimum"
        if pg.search_for("Seal"):
            seal, = pg.search_for("Seal")
            top = max(y for y in borders if y<seal.y0)
            bottom = min(y for y in borders if y>seal.y0)
            assert abs(bottom-top-36)<1, "fixed height"
            assert all(top < box.y0 < box.y1 <= bottom+1 for label in ("Seal","Cap","Edge")
                       for box in pg.search_for(label)), "fixed clip"
    if "vertical" in stem:
        labels = {"Axis","Tag"} if "A00" in rows["West"] else set()
        if pg.search_for("Seal"):
            labels.add("Edge")
        if labels:
            vertical = {}
            for block in pg.get_text("dict")["blocks"]:
                for line in block.get("lines",[]):
                    for span in line["spans"]:
                        if span["text"] in labels:
                            assert line["dir"]==(0,-1 if reverse else 1), "writing direction"
                            vertical[span["text"]] = pymupdf.Rect(span["bbox"])
            assert labels==vertical.keys(), "vertical text"
            if "Axis" in labels:
                axis, tag = vertical["Axis"], vertical["Tag"]
                pitch = tag.x0-axis.x0 if reverse else axis.x0-tag.x0
                assert min(axis.x0,tag.x0)>340 and abs(pitch-16)<1, "vertical columns"
                assert abs(axis.y1-tag.y1 if reverse else axis.y0-tag.y0)<1, "vertical alignment"
    if "covered" in stem:
        # The 12+8pt outer continuation precedes the first pair only.
        # Each western grid similarly starts with 24pt of continuation.
        # Later copies of the header must not repeat either space.
        def check_gap(heading, first_row, extra):
            h, = pg.search_for(heading)
            following, = pg.search_for(first_row)
            assert abs(following.y0-h.y0-(17+extra))<2, "covered height"
            if extra:
                assert not any(r.x0 <= h.x0 < r.x1 and 0 < r.height < 2
                               and 9 < r.y0-h.y0 < 17+extra-4 for r in edges), "covered border"

        edges = [d["rect"] for d in pg.get_drawings()]
        if rows["West"]:
            check_gap("Overview","West",20 if rows["West"][0]=="A00" else 0)
        for title,initial in (("West","A00"),("South","A22")):
            if group := rows.get(title):
                check_gap(title,group[0],24 if group[0]==initial else 0)
    if "merge" in stem and pg.search_for("Pause"):
        # The divider above Pause must stop at the continuing third cell.
        pause, = pg.search_for("Pause")
        edges = [d["rect"] for d in pg.get_drawings() if 0 < d["rect"].height < 2
                 and 0 < pause.y0-d["rect"].y0 < 5]
        assert any(342 < e.x1 < 346 for e in edges) and not any(e.x1>346 for e in edges), "split merge"
    links = pg.get_links()
    assert len(links)==len(refs), "link count"
    for name in refs:
        label, = pg.search_for(name)
        target = "writer-footnote-"+ids[name]
        hits = [a for a in links if a.get("nameddest")==target and a["from"].intersects(label+(0,0,8,0))]
        assert len(hits)==1 and hits[0]["page"]+1==starts[name], "link target"
        image = pg.get_pixmap(clip=hits[0]["from"], colorspace=pymupdf.csGRAY, annots=False)
        assert min(image.samples)<150, "hidden number"


def compare_series(observed, expected):
    # Keep each story in reading order. Columns can interleave, and a
    # duplicate in one column cannot make up for a missing label elsewhere.
    counts = Counter(observed)
    missing = []
    reordered = False
    for series in expected:
        missing.extend(w for w in series if w not in counts)
        if [w for w in counts if w in series] != [w for w in series if w in counts]:
            reordered = True
    duplicates = {k:v for k,v in counts.items() if v>1}
    return missing, duplicates, reordered


def contents(data, stem, first, *, ids=None, libreoffice=False):
    with pymupdf.open(stream=data,filetype="pdf") as pdf:
        pages, anchors, starts, order = [], {}, {}, []
        multi, cross = "multi" in stem, "cross" in stem
        titles = list(ROWS) + (list(LATER.values()) if multi else [])
        expected_rows = {k:row_names(stem,k) for k in titles}
        rows = {k:[] for k in titles}
        boundaries = []
        seen = {k:[] for k in NOTES}
        differences = set()
        text = []
        for pg in pdf:
            n = pg.number+1
            s = "".join(pg.get_text(sort=True).split())
            words = TOKENS.findall(s)
            if not s and libreoffice and stem == "parallel-multi-cross-reverse" and n == len(pdf):
                assert n > 1 and not pg.get_texttrace() and not pg.get_links(), (stem, n)
                image = pg.get_pixmap(colorspace=pymupdf.csGRAY)
                assert image.is_unicolor and image.pixel(0, 0) == (255,), (stem, n, "not blank")
                differences.add("blank_last_page")
            else:
                assert s and "".join(words)==s, (stem,n,s[:50])
            entries = {k:[w for w in words if w in group] for k,group in expected_rows.items()}
            for title, group in entries.items():
                rows[title].extend(group)
                if words.count(title)!=int(bool(group) and not ("text" in stem and title=="East")):
                    differences.add("different_headers")
            has_table = any(entries.values()) or "Pause" in words or "EndGrid" in words or "Seal" in words
            if words.count("Overview")!=int(has_table):
                differences.add("different_headers")
            if (words.count("Side")!=int(cross and has_table)
                    or words.count("Key")!=int(cross and bool(entries.get("South")))):
                differences.add("merge_headers")
            if "vertical" in stem:
                if any(words.count(k)!=int("A00" in words) for k in ("Axis","Tag")):
                    differences.add("vertical_labels")
                if "minimum" in stem:
                    if any(words.count(k)!=words.count("Seal") for k in ("Cap","Edge")) or "Cut" in words or "Hidden" in words:
                        differences.add("fixed_clip")
            if words.count("Stamp")!=int("merge" in stem and "A00" in words):
                differences.add("merge_owner")
            if multi:
                boundaries.extend(w for w in words if w in ("A21","B10","Pause","A22","B11","A42","B15","EndGrid","Closing"))
            text.extend(w for w in words if w.startswith("Lead") or w=="Closing")
            for v in FIELDS.intersection(words):
                pos = words.index(v)+1
                if words[pos:pos+2] != ["P",str(n)]:
                    differences.add("wrong_page_field")
            refs = []
            for name, note in NOTES.items():
                seen[name].extend(w for w in words if w in note)
                if name in words:
                    refs.append(name)
                    anchors.setdefault(name,n)
                    i = words.index(name)+1
                    label = words[i] if i<len(words) and words[i].isdigit() else None
                    if label != "5":
                        differences.add("different_reference_number")
                if note[0] in words:
                    starts[name] = n
                    order.append(name)
                    i = words.index(note[0])
                    if not i or words[i-1]!="5":
                        differences.add("different_note_number")
            if ids:
                printed_page(pg, entries, refs, starts, ids, stem)
            pages.append(dict(rows=entries,refs=refs))
        lead = [f"Lead{i:02}" for i in range(first,12)]
        if libreoffice and stem == "parallel-multi" and text == lead:
            assert "EndGrid" not in boundaries and not any(page.search_for("Closing") for page in pdf)
            differences.add("missing_closing")
        else:
            assert text == [*lead, "Closing"], (stem, text)
        missing_notes, duplicate_notes, wrong_order = compare_series(
            (v for group in seen.values() for v in group), NOTES.values())
        if missing_notes:
            differences.add("missing_notes")
        if duplicate_notes:
            differences.add("duplicate_notes")
        if wrong_order:
            differences.add("note_paragraph_order")
        if multi and not (sorted(boundaries[:2])==["A21","B10"] and boundaries[2:3]==["Pause"]
                          and sorted(boundaries[3:5])==["A22","B11"] and sorted(boundaries[5:7])==["A42","B15"]
                          and boundaries[7:]==["EndGrid","Closing"]):
            differences.add("row_boundaries")
        missing, duplicates, reordered = compare_series(
            (v for group in rows.values() for v in group), expected_rows.values())
        if reordered:
            differences.add("row_order")
        if missing:
            differences.add("missing_rows")
        if duplicates:
            differences.add("duplicate_rows")
        if order != list(NOTES):
            differences.add("note_order")
        if starts != anchors:
            differences.add("detached_notes")
        if "minimum" in stem and "vertical" in stem and sum(len(pg.search_for("Seal")) for pg in pdf)!=1:
            differences.add("fixed_row")
        if ids:
            assert not differences, differences
            # Moving a page break must not leave a partially filled page
            # containing only the middle of an otherwise short note.
            for name, parts in NOTES.items():
                if len(parts)==1:
                    continue
                used = [pg.number for pg in pdf if pg.search_for(parts[0][:4])]
                assert used == list(range(used[0],used[-1]+1))
                for n in used[1:-1]:
                    assert max(w[3] for w in pdf[n].get_text("words")) >= 295, "early split"
            if "text" in stem:
                # Twelve 16pt paragraphs still leave room for the first
                # row and note if B00 starts without another 16pt header.
                assert starts["West"]==1
                page = pdf[0]
                b, = page.search_for("B00")
                h, = page.search_for("West")
                a, = page.search_for("A00")
                assert h.y0 < b.y0 < a.y0, "text column charged for table header"
                assert any(len(p["rows"]["West"])>=10 and len(p["rows"]["East"])>=5 for p in pages)
            else:
                # Without implicit borders the first pair fits beside Gold
                # unless a minimum height or covered rows consume the space.
                deferred = not first and ("minimum" in stem or "covered" in stem)
                assert starts["West"] == (2 if deferred else 1), (stem, starts)
                if "covered" in stem:
                    # A single 16pt western row beside the first 32pt eastern
                    # row accounts for the extra space under West.
                    first_pair = pages[starts["West"]-1]["rows"]
                    assert first_pair["West"]==["A00"] and first_pair["East"]==["B00"]
                    assert any(len(p["rows"]["West"])>=9 and len(p["rows"]["East"])>=5 for p in pages)
                else:
                    assert any(len(p["rows"]["West"])>=2*len(p["rows"]["East"])>=6 for p in pages)
            left,right = ("South","North") if multi else ("West","East")
            assert any(p["rows"][left] and not p["rows"][right] for p in pages)
            assert set(pdf.resolve_names())=={"writer-footnote-"+v for v in ids.values()}
        return dict(pages=pages, starts=starts, anchors=anchors, order=order, missing=missing,
                    duplicates=duplicates, missing_notes=missing_notes, duplicate_notes=duplicate_notes,
                    differences=sorted(differences),result="different" if differences else "matched")

def controls(data, stem, first, ids):
    faults = [("lost-row","missing_rows"), ("missing-page-field","wrong_page_field"),
              ("covered-header","hidden number"), ("wrong-link","link target"), ("duplicate-link","link count")]
    labels = {"lost-row":"B04","missing-page-field":"B12"}
    if "multi" in stem:
        faults.extend([("lost-divider","row_boundaries"),("lost-note","missing_notes")])
        labels["lost-note"] = "ShortNote"
        labels["lost-divider"] = "Pause"
    if "merge" in stem:
        faults.extend([("lost-owner","merge_owner"),("split-merge","split merge")])
        labels["lost-owner"] = "Stamp"
    if "cross" in stem:
        faults.extend([("outer-merge","merge_headers"),("inner-merge","merge_headers")])
        labels.update({"outer-merge":"Side","inner-merge":"Key"})
    if "minimum" in stem:
        faults.append(("short-row","row minimum"))
    if "vertical" in stem:
        faults.append(("horizontal-label","writing direction"))
        if "minimum" in stem:
            faults.append(("overflow","fixed_clip"))
    if "covered" in stem:
        faults.extend([("outer-line","covered border"),("inner-line","covered border"),
                       ("lost-height","covered height")])
    for fault, reason in faults:
        with pymupdf.open(stream=data, filetype="pdf") as doc:
            if fault=="short-row":
                page, = [p for p in doc if p.search_for("A00")]
                y = page.search_for("A00")[0].y0+55
                page.draw_rect((36,y,145,y+0.75),color=None,fill=(0.6,0.6,0.6))
            elif fault=="horizontal-label":
                page, = [p for p in doc if p.search_for("Tag")]
                box, = page.search_for("Tag")
                page.add_redact_annot(box+(1,1,-1,-1))
                page.apply_redactions()
                page.insert_text((box.x0,box.y1-3),"Tag",fontsize=8)
            elif fault=="overflow":
                page, = [p for p in doc if p.search_for("Seal")]
                box, = page.search_for("Cap")
                page.insert_text((box.x0+70,box.y1+16),"Hidden",fontsize=11)
            elif fault in ("outer-line","inner-line"):
                page, = [p for p in doc if p.search_for("A00")]
                head, = page.search_for("Overview" if fault=="outer-line" else "West")
                page.draw_rect((head.x0-4,head.y0+15,head.x1+15,head.y0+15.75),color=None,fill=(0.6,0.6,0.6))
            elif fault=="lost-height":
                page, = [p for p in doc if p.search_for("A00")]
                box, = page.search_for("A00")
                page.add_redact_annot(box + (1,3,-1,-3))
                page.apply_redactions()
                page.insert_text((box.x0,box.y1-13),"A00",fontsize=11)
            elif fault=="split-merge":
                page, = [p for p in doc if p.search_for("Pause")]
                y = page.search_for("Pause")[0].y0-2
                page.draw_rect((344,y,396,y+0.75),color=None,fill=(0.6,0.6,0.6))
            elif fault in labels:
                label = labels[fault]
                page = [p for p in doc if p.search_for(label)][-1]
                box, = page.search_for(label)
                if fault == "missing-page-field":
                    number, = [r for r in page.search_for(str(page.number+1)) if r.x0 > box.x1 and abs(r.y0-box.y0)<1]
                    box = number
                page.add_redact_annot(box + (1,3,-1,-3))
                page.apply_redactions()
            else:
                page = [p for p in doc if p.search_for("West")][1]
                link, = [a for a in page.get_links() if a.get("nameddest")=="writer-footnote-"+ids["West"]]
                if fault == "covered-header":
                    page.draw_rect(link["from"]+(0,-1,1,2), color=None, fill=(1,1,1))
                elif fault == "wrong-link":
                    doc.xref_set_key(link["xref"], "Dest", "/writer-footnote-"+ids["B06"])
                else:
                    annots = " ".join(f'{a["xref"]} 0 R' for a in [*page.get_links(),link])
                    doc.xref_set_key(page.xref, "Annots", "["+annots+"]")
            damaged = doc.tobytes()
        if fault=="lost-note":
            result = contents(damaged, stem, first)
            assert result["result"]=="different" and reason in result["differences"]
            assert result["missing_notes"]==["ShortNote"]
            yield stem+"-"+fault
            continue
        try:
            contents(damaged, stem, first, ids=ids)
        except AssertionError as e:
            assert reason in str(e), (stem,fault,e)
            yield stem+"-"+fault
        else:
            raise AssertionError("Missed "+fault)
