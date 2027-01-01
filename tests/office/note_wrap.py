"""Floating pictures in two independent DOCX stories, with shared and disjoint anchors."""
from io import BytesIO
import sys
from zipfile import ZipFile

from note_tables import BASE

PAPER = ("paper", "exclusion", "restart")
NARROW = ("narrow-section", "narrow-restart")
RESTART = ("restart", "narrow-restart")
FIELDS = ("restart", *NARROW)
FLOWS = ("continued", "paired", *PAPER)
STEMS = tuple("note-"+name for name in ("wrap", *FLOWS))


def source(variant="wrap"):
    restart = variant in RESTART
    if variant not in ("wrap", *FLOWS, *NARROW):
        raise ValueError(variant)
    continued = variant=="continued"
    paper = variant in PAPER or variant in NARROW

    def rows(prefix,count):
        return "".join(f'<w:r><w:t>{prefix}{j:02}</w:t></w:r></w:p>'+para for j in range(count))

    out = BytesIO()
    with ZipFile(BASE) as archive, ZipFile(out,"w") as target:
        for member in archive.infolist():
            data = archive.read(member)
            if paper and member.filename=="word/document.xml":
                if variant in NARROW:
                    # Leave just enough room for V and the last word on one line.
                    data = data.replace(b'<w:tblPr/>',b'<w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblLayout w:type="fixed"/></w:tblPr>')
                    data = data.replace(b'<w:tc><w:p>',b'<w:tc><w:p><w:pPr><w:ind w:right="7140"/></w:pPr>')
                    data = data.replace(b'<w:t>Tail',b'<w:t xml:space="preserve"> Tail')
                if restart:
                    data = data.replace(b'w:val="eachSect"',b'w:val="eachPage"')
                if variant in FIELDS:
                    from note_fields import field
                    data = data.replace(b'<w:t>Closing</w:t></w:r>',
                        b'<w:t xml:space="preserve">Closing </w:t></w:r>'+field("PAGE").encode())
                # Pin the page. Otherwise one reader defaults to Letter and
                # another to A4, moving the anchor before comparison starts.
                data = data.replace(b"</w:sectPr>",
                    b'<w:pgSz w:w="11906" w:h="16838"/>'
                    b'<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" '
                    b'w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>')
            for kind, letter in (("footnote","F"),("endnote","E")):
                if member.filename != f"word/notes/{kind}-entries.xml":
                    continue
                xml = data.decode()
                head, tail = xml.split(f'<w:{kind} w:id="9">')
                inner, suffix = tail.split(f'</w:{kind}>',1)
                drawing = inner[inner.index("<w:r xmlns:wp="):inner.index("</wp:inline>")]

                def picture(i):
                    # Later drawing starts six points lower, in the next
                    # paragraph in the footnote and the same one in the endnote.
                    y = i*76200
                    allow = int(i==0) if letter=="F" else int(i==1)
                    margin = continued and letter=="F"
                    x = -152400 if margin else 1333500
                    axis = "line" if continued and letter=="E" else "paragraph"
                    horizontal = "column"
                    if paper:
                        if letter=="F" or i:
                            horizontal, x = "page", 304800
                        if letter=="F" or not i:
                            axis, y = "page", 457200 + i*76200
                        if variant=="exclusion":
                            if horizontal=="page":
                                x = 177*12700
                            if axis=="page":
                                y = (705 if letter=="F" else 72)*12700 + i*76200
                    start = (f'<wp:anchor distL="38100" distR="38100" simplePos="0" relativeHeight="{42+i}" '
                             f'behindDoc="0" locked="0" layoutInCell="1" allowOverlap="{allow}">'
                             f'<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="{horizontal}">'
                             f'<wp:posOffset>{x}</wp:posOffset></wp:positionH>'
                             f'<wp:positionV relativeFrom="{axis}"><wp:posOffset>{y}</wp:posOffset></wp:positionV>')
                    wrap = '<wp:wrapSquare wrapText="bothSides"/>'
                    if letter=="E" and i:
                        wrap = '<wp:wrapTopAndBottom/>'
                    if paper and variant!='exclusion' and not (variant in FIELDS and letter=='E' and i==0):
                        wrap = '<wp:wrapNone/>'
                    return (drawing.replace("<wp:inline>",start)
                            .replace("<wp:docPr",wrap+"<wp:docPr")
                            .replace(f'wp:docPr id="{1 if letter=="F" else 2}"',
                                     f'wp:docPr id="{(10 if letter=="F" else 20)+i}"')
                            .replace(" badge",f" badge {i}")+"</wp:anchor></w:drawing></w:r>")

                para = '<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="300" w:lineRule="exact"/></w:pPr>'
                story = para + f'<w:r><w:{kind}Ref/></w:r>'
                if continued:
                    if letter=="F":
                        story += rows("Row",60)
                    else:
                        story += '<w:r><w:t>LineA</w:t><w:br/><w:t>LineB</w:t><w:br/></w:r>'
                if (variant=="paired" or paper) and letter=="F":
                    story += rows("Row",60 if paper else 56)
                    head = head.replace('<w:footnoteRef/></w:r>', '<w:footnoteRef/></w:r>'+rows("Extra",56))
                    head = head.replace('<w:p><w:r><w:footnoteRef/>',para+'<w:r><w:footnoteRef/>')
                story += picture(0)
                if letter=="F":
                    story += '<w:r><w:t>Intro</w:t></w:r></w:p>'+para
                words = " ".join(f"{letter}{i:02}" for i in range(80))
                story += picture(1) + f'<w:r><w:t>{words}</w:t></w:r></w:p>'
                data = (head + f'<w:{kind} w:id="9">' + story + f'</w:{kind}>' + suffix).encode()
            target.writestr(member, data)
    return out.getvalue()


def check_docx(data, variant="wrap"):
    restart = variant in RESTART
    continued = variant=="continued"
    paper = variant in PAPER or variant in NARROW
    from xml.etree import ElementTree as ET
    wp = "{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}"
    with ZipFile(BytesIO(data)) as z:
        if paper:
            w = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
            document = ET.fromstring(z.read("word/document.xml"))
            section = document.find(".//"+w+"sectPr")
            rule = section.find(w+"footnotePr")
            assert rule.find(w+"numRestart").get(w+"val")==("eachPage" if restart else "eachSect"), "restart rule"
            assert rule.find(w+"numStart").get(w+"val")=="4", "restart value"
            if variant in NARROW:
                width, = document.iter(w+"tblW")
                assert (width.get(w+"type"),width.get(w+"w"))==("pct","5000"), "table width"
                layout, = document.iter(w+"tblLayout")
                assert layout.get(w+"type")=="fixed", "table layout"
                indent, = document.iter(w+"ind")
                assert indent.get(w+"right")=="7140", "reference width"
            if variant in FIELDS:
                instructions = [node.get(w+"instr") for node in document.iter(w+"fldSimple")]
                instructions += [node.text for node in document.iter(w+"instrText")]
                assert [s.strip() for s in instructions]==["PAGE"], "page field"
            assert [section.find(w+"pgSz").get(w+k) for k in ("w","h")] == ["11906","16838"]
            assert all(section.find(w+"pgMar").get(w+k)=="1440" for k in ("left","top","right","bottom"))
        for story in ("footnote", "endnote"):
            part = next(p for p in (f"word/{story}s.xml",f"word/notes/{story}-entries.xml") if p in z.namelist())
            anchors = list(ET.fromstring(z.read(part)).iter(wp+"anchor"))
            assert len(anchors) == 2
            for i,a in enumerate(anchors):
                assert a.get("allowOverlap") == str(int((story=="footnote") == (i==0)))
                assert a.get("distL") == a.get("distR") == "38100"
                x = -152400 if continued and story=="footnote" else 1333500
                y = "line" if continued and story=="endnote" else "paragraph"
                axes = (("H","column",x),("V",y,i*76200))
                if paper and variant!="exclusion":
                    axes = {
                        ("footnote",0): (("H","page",304800),("V","page",457200)),
                        ("footnote",1): (("H","page",304800),("V","page",533400)),
                        ("endnote",0): (("H","column",1333500),("V","page",457200)),
                        ("endnote",1): (("H","page",304800),("V","paragraph",76200)),
                    }[story,i]
                elif variant=="exclusion":
                    axes = {
                        ("footnote",0): (("H","page",2247900),("V","page",8953500)),
                        ("footnote",1): (("H","page",2247900),("V","page",9029700)),
                        ("endnote",0): (("H","column",1333500),("V","page",914400)),
                        ("endnote",1): (("H","page",2247900),("V","paragraph",76200)),
                    }[story,i]
                for axis,origin,value in axes:
                    pos = a.find(wp+"position"+axis)
                    assert pos.get("relativeFrom") == origin, "position origin"
                    assert int(pos.findtext(wp+"posOffset")) == value, "stored offset"
                if paper and variant!="exclusion" and not (variant in FIELDS and story=="endnote" and i==0):
                    assert a.find(wp+"wrapNone") is not None
                elif story=="endnote" and i:
                    assert a.find(wp+"wrapTopAndBottom") is not None
                else:
                    assert a.find(wp+"wrapSquare").get("wrapText") == "bothSides"


def picture_boxes(page):
    # A bitmap may extend outside its crop. Only the visible box excludes text.
    return sorted((s for d in page.get_drawings(extended=True) if d["type"]=="clip"
                   and abs((s:=d["scissor"]).width-30)<.6 and abs(s.height-24)<.6), key=lambda s:s.y0)


def check_colors(pixels, box, prefix):
    red, green, blue, yellow = (240,40,40), (0,180,60), (0,80,240), (240,200,0)
    colors = [green,red,yellow,blue] if prefix=="E" else [red,green,blue,yellow]
    for i,expected in enumerate(colors):
        rgb = pixels.pixel(round(box.x0+6+18*(i%2)),round(box.y0+6+12*(i//2)))
        assert max(abs(a-b) for a,b in zip(rgb,expected))<6, "picture pixels"


def check_pdf(data, edited):
    import pymupdf
    import re
    with pymupdf.open(stream=data,filetype="pdf") as pdf:
        assert len(pdf)==1
        page = pdf[0]
        assert len(page.get_image_info()) == 4
        assert page.search_for("Entry" if edited else "Intro")
        clips = picture_boxes(page)
        assert len(clips)==4
        pixels = page.get_pixmap(annots=False)
        for prefix, boxes, left in (("E",clips[:2],177),("F",clips[2:],178)):
            assert abs(boxes[1].y0-boxes[0].y1)<.6, "overlap"
            assert (boxes[0].y0 > 500) == (prefix=="F")
            for box in boxes:
                assert abs(box.x0-left)<.6, "horizontal position"
                check_colors(pixels,box,prefix)
            words = [w for w in page.get_text("words") if re.fullmatch(prefix+r"\d\d",w[4])]
            sides = [set(),set()]
            for word in words:
                x0,y0,x1,y1 = word[:4]
                for i,box in enumerate(boxes):
                    if box.y0 <= (y0+y1)/2 < box.y1:
                        assert not (i and prefix=="E"), "top and bottom"
                        assert x1<=box.x0-2.4 or x0>=box.x1+2.4, "square gap"
                        sides[i].add(x1<box.x0)
            assert [w[4] for w in words] == [f"{prefix}{i:02}" for i in range(80)]
            assert sides == [{False,True},set() if prefix=="E" else {False,True}]
            assert any(w[1]>boxes[1].y1 and w[0]<boxes[1].x1 and w[2]>left for w in words), "column not restored"
        return clips


def rejection(name, reason, check, *args, **kwargs):
    try:
        check(*args, **kwargs)
    except AssertionError as error:
        assert str(error)==reason, (reason,error)
        return name+"-"+reason.replace(" ","-")
    raise AssertionError("Missed "+reason)


def change_drawing(saved, story, old, new):
    changed = BytesIO()
    with ZipFile(BytesIO(saved)) as original, ZipFile(changed,"w") as target:
        for part in original.infolist():
            payload = original.read(part)
            if part.filename == f"word/{story}s.xml":
                assert old in payload
                payload = payload.replace(old,new,1)
            target.writestr(part,payload)
    return changed.getvalue()


def verify(browser, observations, saved, data, reopened):
    import pymupdf
    for i,(item, letter) in enumerate(zip(observations,"FFFEEFFFF",strict=True)):
        assert item["frames"] == [[140,0,40,32],[140,32,40,32]]
        assert item["words"] == [f"{letter}{i:02}" for i in range(80)]
        allowed = [True,True] if i<6 else [i==6, i!=6]
        assert item["sides"] == [allowed,allowed if letter=="F" else [False,False]]
    check_docx(source())
    check_docx(saved)
    boxes = check_pdf(data,True)
    for original,copy in zip(boxes,check_pdf(reopened,True),strict=True):
        assert all(abs(a-b)<.6 for a,b in zip(original,copy))
    name = f"note-wrap-{browser}"
    # The second frame moves to the first free vertical band for display.
    # Persisting that displacement would move it again after a later edit.
    changed = change_drawing(saved,"endnote",b">76200<",b">304800<")
    controls = [rejection(name, "stored offset", check_docx, changed)]
    for reason in ("picture pixels","square gap","top and bottom"):
        with pymupdf.open(stream=data,filetype="pdf") as pdf:
            page = pdf[0]
            if reason=="picture pixels":
                page.draw_rect(boxes[-1],color=None,fill=(1,1,1))
            else:
                box = boxes[0 if reason=="square gap" else 1]
                page.insert_text((box.x0+(10 if reason=="square gap" else -40),box.y0+14),"E99",fontsize=5)
            changed = pdf.tobytes()
        controls.append(rejection(name, reason, check_pdf, changed, True))
    return controls


def note_numbers(pdf):
    import re
    # The same reference may be its own word or run into adjacent letters.
    labels = []
    closing = []
    for page in pdf:
        text = "".join(w[4] for w in page.get_text("words",sort=True))
        for pattern in ("EditHere([IVX]+)After","([IVX]+)Row00","Middle([IVX]+)Tail","([IVX]+)Extra00"):
            if match:=re.search(pattern,text):
                labels.append([page.number+1,match[1]])
        if match:=re.search(r"Closing(\d+|STALE)",text):
            closing.append([page.number+1,match[1]])
    return labels,closing


def check_flow(data, variant, *, reopened, edited, check_links=True):
    restart = variant in RESTART
    paper = variant in PAPER or variant in NARROW
    paired = variant=="paired" or paper
    import pymupdf
    import re
    with pymupdf.open(stream=data,filetype="pdf") as pdf:
        assert len(pdf)==(4 if paired else 2), "page count"
        end = len(pdf)-1
        short = end-1 if paired else end
        entries = [(p.number,w) for p in pdf for w in p.get_text("words",sort=True)]
        def one(label, page):
            row, = [w for i,w in entries if w[4]==label and i==page]
            return row
        def series(prefix, count, page):
            hits = [(i,w) for i,w in entries if re.fullmatch(prefix+r"\d\d",w[4])]
            assert [(i,w[4]) for i,w in hits]==[(page,f"{prefix}{j:02}") for j in range(count)], prefix
            return [w for _,w in hits]

        rows = series("Row",56 if paired and not paper else 60,0)
        if paper:
            numerals,closing = note_numbers(pdf)
            second = "IV" if restart else "V"
            assert numerals==[[1,"IV"],[1,"IV"],[3,second],[3,second]], "footnote numbers"
            assert closing==([[3,"3"]] if variant in FIELDS else []), "page result"
            if variant in NARROW:
                delta = one("Tail",short)[1]-one("Middle",short)[1]
                assert (delta>8 if restart else abs(delta)<1), "reference line"
        assert one("EditHere",0)[3] < rows[0][1] and rows[-1][3]<770, "clipped note"
        f = series("F",80,1)
        e = series("E",80,end)
        label = one("Entry" if edited else "Intro",1)
        last = one("SecondNote",short)
        close = one("Closing",short)
        if paired:
            extra = series("Extra",56,short)
            assert close[3]<extra[0][1] and extra[-1][1]<last[1]
        else:
            assert close[3] < one("LineA",end)[1] < one("LineB",end)[1] < e[0][1]
            assert e[-1][3] < label[1] and f[-1][3]<last[1], "footer collision"
        if check_links:
            start_id,second_id,end_id = (1,2,1) if reopened else (9,3,9)
            expected = [(0,f"writer-footnote-{start_id}",0),
                        (short,f"writer-footnote-{second_id}",short),
                        (short,f"writer-endnote-{end_id}",end)]
            links = [(p.number,l.get("nameddest"),l.get("page")) for p in pdf for l in p.get_links()]
            assert sorted(links)==sorted(expected), "link ownership"
            assert all(l["from"].height>5 for p in pdf for l in p.get_links())
        clips = [picture_boxes(p) for p in pdf]
        assert [len(c) for c in clips] == ([0,2,0,2] if paired else [0,4]), "frame page"
        foot, tail = clips[1][-2:], clips[end][:2]
        if paper:
            # The second footnote picture keeps its saved offset at 42 pt,
            # but must clear the 24 pt high first picture at 36 pt.
            targets = [(24,36),(24,60),(177,36),(24,e[0][1]+6)]
            if variant=="exclusion":
                targets = [(177,705),(177,729),(177,72),(177,96)]
                for prefix,words,boxes in (("F",f,foot),("E",e,tail)):
                    assert 0 <= boxes[1].y0-boxes[0].y1 < 1.1, "placement gap"
                    for i,box in enumerate(boxes):
                        page = 1 if prefix=="F" else end
                        band = [w for n,w in entries if n==page and box.y0 <= (w[1]+w[3])/2 < box.y1]
                        if prefix=="E" and i:
                            assert not band, "top and bottom"
                            continue
                        assert all(w[2]<=box.x0-2.3 or w[0]>=box.x1+2.3 for w in band), "square gap"
                        assert any(w[2]<box.x0 for w in band) and any(w[0]>box.x1 for w in band), "empty side"
                    assert any(w[1]>boxes[-1].y1 and w[0]<190<w[2] for w in words), "column not restored"
            for i,(box,(x,y)) in enumerate(zip(foot+tail,targets,strict=True)):
                assert abs(box.x0-x)<1 and abs(box.y0-y)<1.75, ("paper anchor",i,box,x,y)
                check_colors(pdf[1 if i<2 else end].get_pixmap(annots=False),box,"F" if i<2 else "E")
            return [list(r) for r in foot+tail]
        for prefix,page,boxes,left,line in (("F",1,foot,178 if paired else 61,label),("E",end,tail,177,e[0])):
            assert abs(boxes[0].y0-line[1])<2, "line anchor"
            assert abs(boxes[1].y0-boxes[0].y1)<.7, "overlap"
            pixels = pdf[page].get_pixmap(annots=False)
            for box in boxes:
                assert abs(box.x0-left)<.7, "column anchor"
                check_colors(pixels,box,prefix)
            for w in ([label]+f if prefix=="F" else e):
                y = (w[1]+w[3])/2
                if boxes[0].y0<=y<boxes[1].y1:
                    assert prefix!="E" or y<boxes[1].y0, "top and bottom"
                    assert w[2]<=left-2.3 or w[0]>=left+32.3, "square gap"
        if not paired:
            assert any(w[1]>foot[1].y1 and w[0]<75 for w in f), "column not restored"
        return [list(r) for r in foot+tail]


def check_sheets(sheets, data, reopened, before, after):
    import pymupdf
    expected = []
    for stage,raw,boxes in (("original",data,before),("reopened",reopened,after)):
        with pymupdf.open(stream=raw,filetype="pdf") as pdf:
            for kind,i,page in (("endnote",2,4),("footnote",0,2)):
                for panel in (".writer-note-preview",".writer-note-content"):
                    expected.append((stage,kind,panel,page,pdf[page-1].rect,boxes[i:i+2]))
    assert len(sheets)==len(expected)
    for item,(stage,kind,panel,page,size,boxes) in zip(sheets,expected,strict=True):
        assert (item["stage"],item["kind"],item["selector"],item["page"])==(stage,kind,panel,page), "preview page"
        assert abs(item["aspect"]-size.width/size.height)<.003, "preview paper"
        for (x,y,w,h),(l,t,r,b) in zip(item["boxes"],boxes,strict=True):
            values = [x*size.width,y*size.height,w*size.width,h*size.height]
            assert all(abs(a-b)<1.4 for a,b in zip(values,[l,t,r-l,b-t])), "preview frame"


def damage(name, pdf):
    import pymupdf
    page = pdf[2]
    word = {"stale":"3","missing":"IV","line":"Tail"}[name]
    hit = [w for w in page.get_text("words") if w[4]==word][-1]
    page.add_redact_annot(pymupdf.Rect(hit[:4])+(1,1,-1,-1))
    page.apply_redactions()
    if name=="line":
        middle, = page.search_for("Middle")
        page.insert_text((middle.x1+12,middle.y1-2),"Tail",fontsize=10)
    elif name=="stale":
        page.insert_text((hit[0],hit[3]-1),"1",fontsize=9)


def verify_flow(browser, stem, saved, data, reopened, sheets=None):
    import pymupdf
    variant = stem.removeprefix("note-")
    check_docx(source(variant),variant)
    check_docx(saved,variant)
    before = check_flow(data,variant,reopened=False,edited=False)
    after = check_flow(reopened,variant,reopened=True,edited=True)
    for original,copy in zip(before,after,strict=True):
        assert all(abs(a-b)<1.1 for a,b in zip(original,copy)), (original,copy)

    name = stem+"-"+browser
    controls = []
    if variant in PAPER:
        from copy import deepcopy
        wrong_axis = change_drawing(saved,"footnote",b'positionH relativeFrom="page"',b'positionH relativeFrom="column"')
        controls.append(rejection(name,"position origin",check_docx,wrong_axis,variant))
        offset = b">9029700<" if variant=="exclusion" else b">533400<"
        displaced = change_drawing(saved,"footnote",offset,b">762000<")
        controls.append(rejection(name,"stored offset",check_docx,displaced,variant))
        args = (data,reopened,before,after)
        check_sheets(sheets,*args)
        wrong = deepcopy(sheets)
        wrong[0]["page"] = 3
        controls.append(rejection(name,"preview page",check_sheets,wrong,*args))
        wrong = deepcopy(sheets)
        wrong[-1]["boxes"][1][1] = wrong[-1]["boxes"][0][1]
        controls.append(rejection(name,"preview frame",check_sheets,wrong,*args))
    reasons = ["Row", "picture pixels" if variant=="continued" else "link ownership"]
    if variant=="exclusion":
        reasons.extend(["square gap","top and bottom"])
    if variant=="restart":
        reasons.extend(["page result","footnote numbers"])
    for reason in reasons:
        with pymupdf.open(stream=reopened,filetype="pdf") as pdf:
            if reason=="Row":
                page = pdf[0]
                start, = page.search_for("Row00")
                page.add_redact_annot(start+(1,1,-1,-1))
                page.apply_redactions()
            elif reason=="link ownership":
                ref, = [l for l in pdf[2].get_links() if l["nameddest"]=="writer-endnote-1"]
                pdf.xref_set_key(ref["xref"], "Dest", "/writer-footnote-1")
            elif reason in ("page result","footnote numbers"):
                damage("stale" if reason=="page result" else "missing",pdf)
            elif reason=="square gap":
                pdf[1].insert_text((182,718),"X",fontsize=6)
            elif reason=="top and bottom":
                pdf[3].insert_text((105,112),"X",fontsize=6)
            else:
                # Cover only the part of the first picture outside the text column.
                x,y,_,bottom = after[0]
                pdf[1].draw_rect((x,y,72,bottom),color=None,fill=(1,1,1))
            damaged = pdf.tobytes()
        controls.append(rejection(name, reason, check_flow, damaged, variant, reopened=True, edited=True))
    return controls


if __name__ == "__main__":
    args = sys.argv[1:]
    if args and args not in [["--"+name] for name in FLOWS]:
        raise SystemExit("Expected --" + ", --".join(FLOWS))
    sys.stdout.buffer.write(source(args[0][2:] if args else "wrap"))
