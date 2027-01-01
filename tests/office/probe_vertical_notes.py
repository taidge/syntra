"""Physical tracks and page-wide footnotes in vertical DOCX sections."""
import re
import sys
from pathlib import Path

import pymupdf
import print_probes
from browser_inputs import FIXTURES

sys.path.insert(0, str(FIXTURES.parent))
from writer_pagination import W, note_document, note_parts, note_section

CASES = {"right": "tbRl", "left": "tbLrV", "bottom": "btLr", "rotated": "tbRlV",
         "unequal": "tbRl", "forced": "tbRl", "three": "tbLrV", "dense": "tbRl",
         "lines": "tbRl", "blank": "tbLrV", "auto": "tbRl", "long": "tbRl"}


def marks(case):
    if case == "auto":
        return (7,60,97,147)
    return (3,17,49) if case == "blank" else (3,17,25,49)


def footnotes(case):
    notes = [(i+1, f"Note{i}") for i in range(len(marks(case)))]
    if case == "dense":
        notes[2] = (3, ["Note2", "TailA", "TailB", "TailC"])
    if case == "long":
        notes[2] = (3, [f"Tail{i:02}" for i in range(34)])
    return notes


def tokens(case):
    return [f"X{i:03} " for i in range(168)] if case=="auto" else [f"V{i:02}" for i in range(54)]


def fixture(case):
    n = 3 if case == "three" else 2
    cols = f'<w:cols w:num="{n}" w:space="320" w:sep="1"/>'
    if case == "unequal":
        cols = ('<w:cols w:num="2" w:equalWidth="0" w:sep="1">'
                '<w:col w:w="2000" w:space="320"/><w:col w:w="3360"/></w:cols>')
    props = note_section(cols + f'<w:textDirection w:val="{CASES[case]}"/>').replace("8640","5900")
    spacing = '<w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
    lines = []
    for i,word in enumerate(tokens(case)):
        br = '<w:br w:type="column"/>' if case == "forced" and i==6 else ""
        mark = f'<w:footnoteReference w:id="{marks(case).index(i)+1}"/>' if i in marks(case) else ""
        if case=="auto":
            lines.append('<w:r><w:rPr><w:rFonts w:ascii="Courier New"/><w:sz w:val="20"/></w:rPr>'
                         f'<w:t xml:space="preserve">{word}</w:t>{mark}</w:r>')
        else:
            lines.append(f'<w:r>{br}<w:t>{word}</w:t>{mark}</w:r>')
    if case=="auto":
        lines = ["".join(lines)]
    elif case == "lines":
        lines = ["<w:r><w:br/></w:r>".join(lines)]
    body = "".join(f'<w:p><w:pPr>{spacing}</w:pPr>{line}</w:p>' for line in lines)
    return note_document(body, footnotes(case), section=props)


def check_package(path):
    case = path.stem
    hits = marks(case)
    br = ("column",) if case == "forced" else (None,)*53 if case == "lines" else ()
    root, ids, definitions = note_parts(path.read_bytes(), len(hits), breaks=br)
    for key, (_, text) in zip(ids, footnotes(case), strict=True):
        assert definitions[key] == ([text] if isinstance(text,str) else text), "note text"
    section, = root.iter(W+"sectPr")
    assert section.find(W+"textDirection").get(W+"val") == CASES[case], "writing mode"
    size = section.find(W+"pgSz")
    assert [size.get(W+k) for k in ("w","h")] == ["5900","7200"]
    cols = section.find(W+"cols")
    assert cols.get(W+"sep") in ("1","true")
    if case == "unequal":
        assert cols.get(W+"equalWidth") == "0"
        assert [(c.get(W+"w"),c.get(W+"space","0")) for c in cols] == [("2000","320"),("3360","0")]
    else:
        assert cols.get(W+"num") == ("3" if case=="three" else "2") and cols.get(W+"space") == "320"
    ps = root.findall(W+"body/"+W+"p")
    assert len(ps) == (1 if case in ("lines","auto") else 54)
    sequence = []
    for p in ps:
        space = p.find(W+"pPr/"+W+"spacing")
        assert space.get(W+"line")=="360" and space.get(W+"lineRule")=="exact"
        for elem in p.iter():
            if elem.tag==W+"t":
                sequence.extend(elem.text or "")
            elif elem.tag==W+"footnoteReference":
                sequence.append(ids.index(elem.get(W+"id")))
            elif elem.tag==W+"br" and elem.get(W+"type")=="column":
                sequence.append("turn")
    expected = []
    for i,word in enumerate(tokens(case)):
        if i==6 and case=="forced":
            expected.append("turn")
        expected.extend(word)
        if i in hits:
            expected.append(hits.index(i))
    assert sequence == expected, "reference order"


def sheets(case):
    # Body width 223pt, line pitch 18pt. A forced turn leaves six slots
    # unused. Column fractions apply after removing this page's notes.
    count = 3 if case=="three" else 2
    cursor = 0
    while cursor < 54:
        tracks = []
        for _ in range(count):
            end = min(54, cursor+(6 if case=="forced" and not cursor else 12))
            tracks.append(range(cursor,end))
            cursor = end
        local = [i for i,mark in enumerate(marks(case)) if mark in range(tracks[0].start,cursor)]
        # A short note is 16pt including padding and the rounding allowance.
        # The three additional paragraphs in Note2 consume another 33pt.
        reserve = 6+16*len(local) if local else 0
        if case=="dense" and 2 in local:
            reserve += 33
        extent = 284-reserve
        interval = extent-16*(count-1)
        widths = [interval/count]*count
        if case=="unequal":
            widths = [interval*100/268,interval*168/268]
        offset = 36
        rows, rules = {}, []
        reverse = case=="bottom"
        for track,width in zip(tracks,widths,strict=True):
            if track and offset>36:
                rules.append(36+extent-(offset-36-8) if reverse else offset-8)
            for line,i in enumerate(track):
                x = 38.9+18*line if CASES[case] in ("btLr","tbLrV") else 244.4-18*line
                rows[i] = (x,36+extent-(offset-36) if reverse else offset)
            offset += width+16
        yield rows,rules,local


def ink(image, rect):
    return any(image.pixel(x,y)[0]<190 for y in range(round(rect.y0),round(rect.y1))
               for x in range(round(rect.x0),round(rect.x1)))


def check_edge(page):
    # Include the last point above the margin. A raised reference from
    # the following page can leak into that fractional strip.
    margin = page.get_pixmap(clip=(0,319,295,360), colorspace=pymupdf.csGRAY,dpi=144)
    assert min(margin.samples)==255, "footnote in margin"


def measure_flow(case, path, native):
    # No manual line breaks. A long footnote includes 34 numbered paragraphs.
    auto = case=="auto"
    lengths = [94,74] if auto else [24,2,24,4]
    differences = set()
    anchors, seen, tail, printed = [], [], [], []
    with pymupdf.open(path) as doc:
        assert len(doc)==len(lengths), "page count"
        for page, length in zip(doc,lengths,strict=True):
            number = page.number
            text = page.get_text()
            body = list(map(int,re.findall(r"X(\d{3})" if auto else r"V(\d{2})",text)))
            extra = list(map(int,re.findall(r"Tail(\d{2})",text)))
            tags = re.findall(r"Note\d|Tail00",text)
            words = page.get_text("words")
            anchors.append([[w[4],round(w[0],2),round(w[1],2)] for w in words])
            local = [i for i,m in enumerate(marks(case)) if m in body]
            assert tags == ["Tail00" if not auto and i==2 else f"Note{i}" for i in local], "note page"
            seen.extend(body)
            tail.extend(extra)
            printed.extend(local)
            if len(body)!=length:
                assert native, "body page"
                differences.add("pagination")
            if not auto and len(extra)!=[0,19,15,0][number]:
                assert native, "continuation cut"
                differences.add("continuation cut")
            if native:
                for j,tag in enumerate(tags):
                    hit, = [w for w in words if tag in w[4]]
                    if hit[1]<250 and tag!="Tail00":
                        differences.add("note direction")
                    if hit[4].removesuffix(tag)!=str(5+j):
                        differences.add("numbering")
                continue
            check_edge(page)
            lines = [line for b in page.get_text("dict")["blocks"] for line in b.get("lines",[])]
            vertical = [line for line in lines if any(s["text"].startswith("X" if auto else "V") for s in line["spans"])]
            assert vertical and all(line["dir"]==(0,1) for line in vertical), "line direction"
            image = page.get_pixmap(colorspace=pymupdf.csGRAY)
            for w in words:
                assert ink(image,pymupdf.Rect(w[:4])), "missing ink"
            if extra:
                parts = [w for w in words if w[4].startswith("Tail")]
                assert len(parts)==len(extra)
                assert all(abs(w[1]-(110 if number==1 else 135)-11*j)<2 for j,w in enumerate(parts)), "tail positions"
            if auto:
                assert sorted(w[4] for w in words if w[4].isdigit())==["5","5","6","6"], "extra marker"
                words_per_track = [sum(w[1]<160 for w in words if w[4].startswith("X")),
                                   sum(w[1]>=160 for w in words if w[4].startswith("X"))]
                assert words_per_track==([47,47] if number==0 else [47,27]), "automatic wrap"
            if sys.argv[1:2] != ["--word"]:
                assert sorted((l.get("page"),l.get("nameddest")) for l in page.get_links()) == [
                    (number,f"writer-footnote-{i+1}") for i in local], "destination"
    assert printed == list(range(4)), "note sequence"
    assert tail == ([] if auto else list(range(34))), "tail sequence"
    if seen!=list(range(len(tokens(case)))):
        assert native and not auto and seen==[*range(26),*range(34,54)], "missing text"
        differences.add("missing text")
    return dict(anchors_pt=anchors,differences=sorted(differences))


def measure(case, path, *, native=False):
    if case in ("auto","long"):
        return measure_flow(case,path,native)
    differences = set()
    anchors = []
    plan = list(sheets(case))
    visible, printed = [], []
    with pymupdf.open(path) as doc:
        assert len(doc)==len(plan), "page count"
        for page, (rows,rules,local) in zip(doc,plan,strict=True):
            assert abs(page.rect.width-295)<1 and abs(page.rect.height-360)<1, "paper"
            words = page.get_text("words")
            anchors.append([[w[4],round(w[0],2),round(w[1],2)] for w in words])
            body = [(int(w[4][1:3]),w) for w in words if w[4].startswith("V")]
            labels = [(int(w[4][-1]),w) for w in words if "Note" in w[4]]
            visible.extend(i for i,_ in body)
            printed.extend(i for i,_ in labels)
            numbers = [i for i,_ in body]
            assert numbers == sorted(set(numbers)), "line order"
            if numbers != list(rows):
                assert native, "body page"
                differences.add("pagination")
            assert [i for i,_ in labels] == [j for j,m in enumerate(marks(case)) if m in numbers], "note page"
            if native:
                if any(w[4][:-5]!=str(5+j) for j,(_,w) in enumerate(labels)):
                    differences.add("numbering")
                if any(w[1]<260 for _,w in labels):
                    differences.add("note direction")
                if any(i in rows and abs(w[0]-rows[i][0])>2 for i,w in body):
                    differences.add("line position")
                continue
            image = page.get_pixmap(colorspace=pymupdf.csGRAY)
            reverse = case=="bottom"
            check_edge(page)
            # Words may include the superscript. Measure the base run alone.
            spans = [(s["text"],s["bbox"],line["dir"]) for b in page.get_text("dict")["blocks"]
                     for line in b.get("lines",[]) for s in line["spans"] if s["text"].startswith("V")]
            for (i,(x,y)),(text,box,direction) in zip(rows.items(),spans,strict=True):
                assert text==f"V{i:02}", "line order"
                if abs(x-box[0])>=1.25 or abs(y-box[3 if reverse else 1])>=1.25:
                    raise AssertionError("line position",i,box,x,y)
                assert direction==(0,-1 if reverse else 1), "line direction"
                assert ink(image,pymupdf.Rect(box)), "missing line"
            for y in rules:
                strip = page.get_pixmap(clip=(36,y-1.5,259,y+1.5),dpi=144,colorspace=pymupdf.csGRAY)
                assert any(all(strip.pixel(x,k)[0] < 230 for x in range(6,strip.width-6,8))
                           for k in range(strip.height)), "missing divider"
            digits = [w for w in words if w[4].isdigit()]
            for j,(i,w) in enumerate(labels):
                y = 305-16*(len(local)-j-1)-(33 if case=="dense" and i==2 else 0)
                assert abs(w[0]-45)<2 and abs(w[1]-y)<1.5, "note position"
                assert ink(image,pymupdf.Rect(w[:4])), "missing note"
                assert any(d[4]==str(5+j) and abs(d[0]-37)<1 and abs(d[1]-y)<2 for d in digits), "numbering"
            if case=="dense" and 2 in local:
                tail = [w for w in words if w[4].startswith("Tail")]
                assert [w[4] for w in tail] == ["TailA","TailB","TailC"]
                assert all(abs(w[1]-283-j*11)<1 for j,w in enumerate(tail))
            if sys.argv[1:2] != ["--word"]:
                links = page.get_links()
                assert len(links)==len(local), "link count"
                for j,i in enumerate(local):
                    hits = [l for l in links if l.get("nameddest")==f"writer-footnote-{i+1}"]
                    assert len(hits)==1 and hits[0].get("page")==page.number, "destination"
                    box = hits[0]["from"]
                    x,y = rows[marks(case)[i]]
                    assert abs(box.x0-x)<4 and abs(box.y0-y-(-25 if reverse else 19.5))<2, "link origin"
                    assert any(d[4]==str(5+j) and box.intersects(pymupdf.Rect(d[:4])) for d in digits) or (
                        dict(body)[marks(case)[i]][4]==f"V{marks(case)[i]:02}{5+j}"), "body number"
    assert printed==list(range(len(marks(case)))), "note sequence"
    if visible!=list(range(54)):
        missing = set(range(27,39)) if case in ("right","bottom","forced","unequal") else (
            set(range(26,42)) if case=="dense" else set())
        assert native and visible==[i for i in range(54) if i not in missing], "missing text"
        differences.add("missing text")
    return dict(anchors_pt=anchors, differences=sorted(differences))


CONTROLS = {"swapped": "right", "turn": "forced", "weight": "unequal",
            "backwards": "bottom", "erased": "lines", "rule": "dense",
            "footer": "right", "link": "three"}


def damage(name, doc):
    if name=="swapped":
        doc.move_page(1,0)
    elif name in ("turn","weight","backwards"):
        # Preserve the text and references, but replace its physical flow.
        n = len(doc)
        with pymupdf.open(Path(doc.name).with_name("right-original.pdf")) as other:
            doc.insert_pdf(other)
        doc.delete_pages(0, n-1)
    elif name=="link":
        page = doc[0]
        page.delete_link(page.get_links()[1])
    else:
        page = doc[1]
        rect = {"erased":(188,34,204,57), "rule":(37,147,258,153), "footer":(43,303,79,319)}[name]
        page.draw_rect(rect, color=None, fill=(1,1,1))


def check_failure(name, path, error):
    expected = {"swapped":"body page", "turn":"body page", "weight":"line position",
                "backwards":"line position", "erased":"missing line", "rule":"missing divider",
                "footer":"missing note", "link":"link count"}
    assert error.args and error.args[0]==expected[name], (path,error)


if __name__=="__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         controls=(CONTROLS,damage,check_failure),
                         max_passes={**dict.fromkeys(CASES,3), "long":6},
                         check_prints=lambda folder: print_probes.check_pages(folder, CASES))
