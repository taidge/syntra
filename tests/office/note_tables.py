"""Independent DOCX note tables, including part-local picture and link targets."""
from io import BytesIO
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

BASE = Path(__file__).resolve().parents[2]/"crates/export/tests/fixtures/writer-citations.docx"
W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"


def source():
    out = BytesIO()
    with ZipFile(BASE) as archive, ZipFile(out, "w") as target:
        for member in archive.infolist():
            data = archive.read(member)
            for kind, prefix in (("footnote", "Foot"), ("endnote", "End")):
                if member.filename != f"word/notes/{kind}-entries.xml":
                    continue
                head, sep, tail = data.decode().partition(f'<w:{kind} w:id="9"><w:p><w:r><w:{kind}Ref/></w:r>')
                assert sep
                runs, sep, rest = tail.partition("</w:p>")
                assert sep
                def text(value):
                    return f"<w:p><w:r><w:t>{prefix}{value}</w:t></w:r></w:p>"
                grid = ('<w:tbl><w:tblPr><w:tblBorders>'
                        '<w:top w:val="double" w:sz="12" w:color="237096"/>'
                        '<w:bottom w:val="none"/><w:right w:val="nil"/>'
                        '<w:insideH w:val="dotted" w:sz="5" w:color="auto"/>'
                        '</w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="2280"/></w:tblGrid>'
                        '<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>'
                        + text("Header") + '</w:tc></w:tr>'
                        '<w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr>' + text("Left")
                        + '</w:tc><w:tc>' + text("Top")
                        + '<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2040"/></w:tblGrid><w:tr><w:tc>'
                        '<w:tcPr><w:tcBorders><w:right w:val="dashed" w:sz="7" w:color="8A512C" w:space="0"/>'
                        '<w:tl2br w:val="nil"/></w:tcBorders></w:tcPr><w:p>'
                        + runs + '</w:p></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr>'
                        '<w:tr><w:tc><w:tcPr><w:vMerge/><w:tcBorders><w:bottom w:val="thick" w:sz="9"/></w:tcBorders></w:tcPr><w:p/></w:tc><w:tc>'
                        + text("Bottom") + '</w:tc></w:tr></w:tbl>')
                data = (head + f'<w:{kind} w:id="9"><w:p><w:r><w:{kind}Ref/></w:r></w:p>'
                        + grid + text("After") + rest).encode()
            target.writestr(member, data)
    return out.getvalue()


EDITS = {"Header":"Title", "Left":"West", "After":"Final",
         "FirstNote":"FirstLink", "LastNote":"LastLink", "SecondNote":"SecondMemo"}


STAGES = {"edited":"reopened", "direct":"direct", "grid":"grid",
          "pending":"pending", "accepted":"accepted", "rejected":"rejected"}
GRID = {"grid","pending","accepted","rejected"}
REVIEWED = {**EDITS, "FirstNote":"FirstPage", "LastNote":"LastPage", "SecondNote":"SecondIdea"}


def words(stage, prefix="Foot"):
    if stage in ("pending","accepted"):
        return {**REVIEWED, "Header":"Topic" if prefix == "Foot" else "Title"}
    return EDITS if stage == "direct" or stage in GRID else {}


def check_redlines(part, prefix, pending, ids):
    """Verify each wrapper in its own paragraph and story, including deleted text."""
    from datetime import datetime
    changes = []
    expected = {}
    if pending:
        if prefix == "Foot":
            expected = {"FootT":("itle","opic"), "First":("Link","Page"), "Second":("Memo","Idea")}
        else:
            expected = {"Last":("Link","Page")}
    for p in part.iter(W+"p"):
        edits = [m for m in p.iter() if m.tag in (W+"del",W+"ins")]
        if not edits:
            continue
        assert [m.tag for m in edits] == [W+"del",W+"ins"]
        start = "".join(t.text or "" for t in p.iter(W+"t") if t not in edits[1].iter())
        assert start in expected, (prefix,start)
        old,new = expected.pop(start)
        for m,role,tag,value in ((edits[0],"Delete","delText",old),(edits[1],"Insert","t",new)):
            key = m.get(W+"id")
            assert key and key.isdecimal() and key not in ids
            ids.add(key)
            author = m.get(W+"author")
            assert author and author.strip()
            timestamp = datetime.fromisoformat(m.get(W+"date"))
            assert timestamp.tzinfo is not None
            assert "".join(t.text or "" for t in m.iter(W+tag)) == value
            assert "".join(m.itertext()) == value
            changes.append([role,author,value,list(timestamp.utctimetuple()[:6])])
    assert not expected, expected
    assert sum(1 for t in part.iter() if t.tag in (W+"del",W+"ins")) == len(changes)
    assert len(list(part.iter(W+"delText"))) == len(changes)//2
    return changes


def edges(item, kind):
    group = item.find(W+kind+"Pr/"+W+kind+"Borders")
    if group is None:
        return []
    return [(edge.tag.removeprefix(W), {k.removeprefix(W):v for k,v in edge.attrib.items()})
            for edge in group]


def check_package(data, stage):
    assert stage == "original" or stage in STAGES
    changes, ids_seen = [], set()
    from posixpath import dirname, normpath, join, basename
    from make_writer_pictures import bitmap
    with ZipFile(BytesIO(data)) as z:
        def rels(part):
            path = join(dirname(part), "_rels", basename(part) + ".rels")
            links = {}
            for link in ET.fromstring(z.read(path)):
                target = link.get("Target")
                external = link.get("TargetMode") == "External"
                if not external:
                    target = normpath(join(dirname(part), target))
                rid = link.get("Id")
                assert rid and rid not in links
                links[rid] = (link.get("Type"), external, target)
            return links

        main = "word/document.xml"
        body = ET.fromstring(z.read(main))
        def text(node):
            return "".join(t.text or "" for t in node.iter(W+"t"))
        assert text(body) == "HeadingEditHere" + ("" if stage == "original" else "!") + "AfterCellMiddleTailClosing", text(body)
        check_redlines(body, "Body", False, ids_seen)
        targets = rels(main)
        base = R[1:-1]+"/"
        for kind, prefix in (("footnote", "Foot"), ("endnote", "End")):
            ids = [n.get(W+"id") for n in body.iter(W+kind+"Reference")]
            assert len(ids) == len(set(ids)) == (2 if prefix == "Foot" else 1)
            path, = [t for typ, external, t in targets.values() if typ == base+kind+"s" and not external]
            part = ET.fromstring(z.read(path))
            labels = words(stage,prefix)
            changes.extend(check_redlines(part,prefix,stage == "pending",ids_seen))
            notes = [n for n in part if n.get(W+"type","normal") == "normal"]
            assert sorted(n.get(W+"id") for n in notes) == sorted(ids)
            by_id = {n.get(W+"id"): n for n in notes}
            if prefix == "Foot":
                assert text(by_id[ids[1]]) == labels.get("SecondNote", "SecondNote")
            note = by_id[ids[0]]
            assert [n.tag for n in note] == [W+"p", W+"tbl", W+"p"], kind
            lead, grid, after = note
            assert lead.find(".//"+W+kind+"Ref") is not None and text(after) == prefix+labels.get("After", "After")
            foot = kind == "footnote"
            assert edges(grid, "tbl") == [
                ("top", {"val":"double", "sz":"12", "color":"237096"}),
                ("bottom", {"val":"none"}), ("right", {"val":"nil"}),
                ("insideH", {"val":"dotted", "sz":"5", "color":"auto"})]
            widths = [c.get(W+"w") for c in grid.find(W+"tblGrid")]
            rows = grid.findall(W+"tr")
            assert rows[0].find(".//"+W+"tblHeader").get(W+"val", "1") in ("1", "true", "on")
            assert all(r.find(".//"+W+"tblHeader") is None for r in rows[1:])
            cells = [row.findall(W+"tc") for row in rows]
            if stage in GRID:
                assert widths == (["1440","2280","2280"] if foot else ["2280"])
                for row in cells:
                    assert len(row) == len(widths)
                    for cell in row:
                        span = cell.find(W+"tcPr/"+W+"gridSpan")
                        assert span is None or span.get(W+"val") == "1"
                if foot:
                    assert [[text(c) for c in row] for row in cells] == [
                        ["Foot"+labels["Header"],"Center","East"],
                        ["FootWest","BridgeLower","FootTop"+labels["FirstNote"]+"NestedRow"],
                        ["","","Band"], ["","","FootBottom"]]
                    assert [text(p) for p in cells[1][1].findall(W+"p")] == ["Bridge","Lower"]
                    right = cells[1][2]
                else:
                    assert [[text(c) for c in row] for row in cells] == [["EndTitle"],["EndTop"+labels["LastNote"]]]
                    right = cells[1][0]
                expected_merges = {(1,0):"restart", (1,1):"restart", (2,0):"continue",
                                   (2,1):"continue", (3,0):"continue"} if foot else {}
            else:
                assert widths == ["1440", "2280"]
                assert [len(row) for row in cells] == [1,2,2]
                (header,), (left, right), (_, last) = cells
                assert text(header) == prefix+labels.get("Header", "Header")
                assert header.find(".//"+W+"gridSpan").get(W+"val") == "2"
                assert text(left) == prefix+labels.get("Left", "Left") and text(last) == prefix+"Bottom"
                expected_merges = {(1,0):"restart",(2,0):"continue"}
            merges = {(y,x):merge.get(W+"val","continue") for y,row in enumerate(cells)
                      for x,c in enumerate(row) if (merge := c.find(W+"tcPr/"+W+"vMerge")) is not None}
            assert merges == expected_merges, merges
            overrides = {(i,j):lines for i,row in enumerate(cells) for j,c in enumerate(row)
                         if (lines := edges(c, "tc"))}
            expected_edges = {(len(rows)-1,0):[("bottom", {"val":"thick","sz":"9"})]}
            assert overrides == ({} if stage in GRID and not foot else expected_edges), overrides
            assert text(right.find(W+"p")) == prefix+"Top" and right[-1].tag == W+"p"
            inner = right.find(W+"tbl")
            expected = "FirstNote" if foot else "LastNote"
            assert [c.get(W+"w") for c in inner.find(W+"tblGrid")] == ["2040"]
            inner_rows = inner.findall(W+"tr")
            extra = ["NestedRow"] if stage in GRID and foot else []
            assert [text(r) for r in inner_rows] == [labels.get(expected,expected), *extra]
            assert all(len(r.findall(W+"tc")) == 1 for r in inner_rows)
            assert edges(inner, "tbl") == []
            cell = inner_rows[0].find(W+"tc")
            assert edges(cell, "tc") == [
                ("right", {"val":"dashed","sz":"7","color":"8A512C","space":"0"}),
                ("tl2br", {"val":"nil"})]
            local = rels(path)
            links = list(cell.iter(W+"hyperlink"))
            title = labels.get(expected, expected)
            assert "".join(map(text,links)) == (title[5:] if prefix == "Foot" else title)
            if stage == "pending":
                assert "".join(t.text or "" for link in links for t in link.iter(W+"delText")) == "Link"
            for link in links:
                assert local[link.get(R+"id")] == (base+"hyperlink", True, "https://example.org/"+kind)
                for run in link.iter(W+"r"):
                    assert run.find(".//"+W+"i").get(W+"val", "1") in ("1","true","on")
                    assert run.find(".//"+W+"u").get(W+"val") == "single"
            blip, = cell.findall(".//{*}blip")
            typ, external, image = local[blip.get(R+"embed")]
            assert typ == base+"image" and not external and z.read(image) == bitmap(kind == "endnote")
    if stage == "pending":
        assert len(changes) == 8 and len({row[1] for row in changes}) == 1
    return changes


def table_objects(page, positions, prefix, labels):
    """Locate links and images inside the inner cell even when Writer wraps the badge."""
    import pymupdf
    foot = prefix == "Foot"
    title = "FirstNote" if foot else "LastNote"
    title = labels.get(title, title)
    _, left, top = positions["Top"]
    bottom = positions.get("NestedRow", positions.get("Bottom", positions["After"]))[2]
    # Writer can export the two portions of a revised hyperlink as separate
    # words. Require adjacency, a common baseline and the correct URI on both.
    boxes = [pymupdf.Rect(w[:4]) for w in page.get_text("words")
             if w[0] >= left and top < w[1] < bottom and w[4] == title]
    if not boxes and not foot:
        boxes = []
        for part in ("Last", title[4:]):
            box, = [pymupdf.Rect(w[:4]) for w in page.get_text("words")
                    if w[0] >= left and top < w[1] < bottom and w[4] == part]
            boxes.append(box)
        assert abs(boxes[1].x0-boxes[0].x1) < 1 and abs(boxes[1].y0-boxes[0].y0) < 1
        bounds = boxes[0] | boxes[1]
    else:
        assert len(boxes) == 1, (title,boxes)
        bounds = boxes[0]
    uri = "https://example.org/"+prefix.lower()+"note"
    y = (bounds.y0+bounds.y1)/2
    for x in (bounds.x0+3,bounds.x1-3):
        point = pymupdf.Point(x,y)
        links = [a["uri"] for a in page.get_links() if a.get("uri") and point in a["from"]]
        assert links == ([] if foot and x < bounds.x0+4 else [uri]), (title,x,links)
    matches = [pymupdf.Rect(i["bbox"]) for i in page.get_image_info()
               if top < (i["bbox"][1]+i["bbox"][3])/2 < bottom]
    assert len(matches) == 1, (title, matches)
    full = matches[0]
    x = full.x0 + full.width * (.2 if foot else .3)
    y = full.y0 + full.height * (.1 if foot else .2)
    width, height = full.width * .5, full.height * .7
    assert abs(width-30) < 1 and abs(height-24) < 1, (title, full)
    assert left <= x and top < y < y+height <= bottom+1, (title, positions, x, y, height)
    patch = page.get_pixmap(clip=full, matrix=pymupdf.Matrix(3, 3), annots=False)
    for i, u in enumerate((.15, .4, .6, .85)):
        for j, v in enumerate((.15, .4, .6, .85)):
            rgb = patch.pixel(round((x+u*width)*3)-patch.x, round((y+v*height)*3)-patch.y)
            expected = [(240,40,40),(0,180,60),(0,80,240),(240,200,0)][((i//2) + (j//2)*2) ^ (not foot)]
            assert max(abs(a-b) for a,b in zip(rgb, expected)) < 24, (title, u, v, rgb)
    return dict(link=uri, crop=[round(t,2) for t in (x, y, width, height)],
                wrapped=y >= bounds.y1-1)


def painted_borders(page, positions, *, libreoffice):
    """Check the two table levels independently of the saved XML."""
    import pymupdf
    import re
    _, x, y = positions["Header"]
    top, end = positions["Top"][2], positions["After"][2]
    strokes = []
    for line in page.get_drawings():
        # Writer strokes paths. Chrome fills rectangles and compound dash paths.
        color = line["color" if libreoffice else "fill"]
        if color and y-12 < line["rect"].y0 < end:
            strokes.append((tuple(round(v*255) for v in color), line))
    outer = [line for rgb,line in strokes if rgb == (35,112,150)]
    inner = [line for rgb,line in strokes if rgb == (138,81,44)]
    assert outer and inner, "missing table border ink"
    bands = sorted({round(line["rect"].y0, 1) for line in outer})
    assert len(bands) == 2 and abs(bands[1]-bands[0]-3) < .25, "outer double rule"
    widths = []
    for band in bands:
        pieces = sorted((l for l in outer if round(l["rect"].y0,1) == band),
                        key=lambda l:l["rect"].x0)
        left = right = pieces[0]["rect"].x0
        for line in pieces:
            rect = line["rect"]
            assert abs(rect.x0-right) < 1
            if libreoffice:
                assert rect.height < .1 and abs(line["width"]-1.5) < .1
            else:
                assert abs(rect.height-1.5) < .05
            right = rect.x1
        assert 0 < x-left < 10 and right > positions["Top"][1]
        widths.append(round(right-left, 1))
    assert abs(widths[0]-widths[1]) < 1
    line, = inner
    rect = line["rect"]
    assert rect.height > 20 and top < rect.y0 < rect.y1 < end
    assert rect.x0 > positions["Top"][1]
    if libreoffice:
        assert rect.width < .1 and abs(line["width"]-7/8) < .1
        assert re.search(r"\[\s*[1-9]", line["dashes"]), "missing inner dash pattern"
    else:
        assert abs(rect.width-7/8) < .02, "rounded inner dash width"
    # A PDF can contain the right line commands hidden under a white rectangle.
    for rgb, lines in (((35,112,150),outer), ((138,81,44),inner)):
        for stroke in lines:
            ink = page.get_pixmap(clip=stroke["rect"]+(-1,-1,1,1), matrix=pymupdf.Matrix(3,3),
                                  colorspace=pymupdf.csRGB, annots=False)
            vertical = lines is inner
            length = ink.height if vertical else ink.width
            track = [ink.pixel(ink.width//2, i) if vertical else ink.pixel(i, ink.height//2)
                     for i in range(4, length-4)]
            # MuPDF truncates some normalized colors by one channel value.
            visible = bytes(all(abs(a-b) <= 1 for a,b in zip(pixel,rgb)) for pixel in track)
            assert track and visible.count(1) >= len(track)*(.4 if vertical else .9), "covered table border"
            if vertical:
                assert visible.count(b"\x01\x00") >= 2 and visible.count(b"\x00\x01") >= 2, "solid inner border"
    return dict(double_width=widths[0], dash_height=round(rect.height,1),
                dash_width=round(line["width"] if libreoffice else rect.width,3))


def check_pdf(data, stage="edited", *, libreoffice=False):
    labels = words(stage)
    import pymupdf
    observations = {}
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        if not libreoffice:
            assert len(pdf) == 1, "A short table note spilled onto another page"
            page = pdf[0]
            page_height = page.rect.height
            first, = page.search_for("EditHere!")
            after, = [w for w in page.get_text("words") if w[4] == "After"]
            assert abs(first.y0-after[1]) < 1 and after[0] > first.x0, "Table interrupted body text"
            closing, = page.search_for("Closing")
            addresses = sorted(a["uri"] for a in page.get_links() if "uri" in a)
            # The endnote link spans a retained prefix and a revised suffix.
            count = 2 if stage in ("accepted","rejected") else 1
            assert addresses == ["https://example.org/endnote"]*count+["https://example.org/footnote"]
        expected = labels.get("SecondNote", "SecondNote")
        found = [(p.number+1, r.y0) for p in pdf for r in p.search_for(expected)]
        assert len(found) == 1, (expected, found)
        second = found[0]
        for prefix in ("Foot","End"):
            positions = {}
            labels = words(stage,prefix)
            one_column = stage in GRID and prefix == "End"
            def locate(word):
                # FootTop is also a prefix of the revised header FootTopic.
                matches = [(p.number, w) for p in pdf for w in p.get_text("words") if w[4] == word]
                assert len(matches) == 1, (word, matches)
                page, box = matches[0]
                return [page + 1, round(box[0], 2), round(box[1], 2)]
            for suffix in ("Header","Top","After"):
                positions[suffix] = locate(prefix+labels.get(suffix, suffix))
            header, top, after = positions.values()
            assert header[2] < top[2] < after[2], positions
            if one_column:
                assert abs(header[1]-top[1]) < 1
                assert not any(p.search_for(label) for label in ("EndWest","EndBottom") for p in pdf)
            else:
                left = positions["Left"] = locate(prefix+labels.get("Left","Left"))
                bottom = positions["Bottom"] = locate(prefix+"Bottom")
                assert top[2] < bottom[2] < after[2], positions
                assert left[1]+30 < top[1] and abs(top[1]-bottom[1]) < 1, positions
                assert header[2] < left[2] < after[2], positions
                if stage in GRID:
                    for label in ("Center","East","Bridge","Lower","NestedRow","Band"):
                        positions[label] = locate(label)
                    center, east = positions["Center"], positions["East"]
                    assert header[1] < center[1] < east[1]
                    assert abs(center[1]-header[1]-72) < 1, positions
                    assert abs(east[1]-center[1]-114) < 1, positions
                    assert max(abs(p[2]-header[2]) for p in (center,east)) < 2, positions
                    assert max(abs(p[2]-top[2]) for p in (left,positions["Bridge"])) < 2, positions
                    assert 0 < positions["NestedRow"][1]-top[1] < 10, positions
                    assert abs(center[1]-positions["Bridge"][1]) < 1
                    assert abs(positions["Lower"][1]-positions["Bridge"][1]) < 1
                    assert abs(east[1]-top[1]) < 1 and abs(positions["Band"][1]-top[1]) < 1
                    assert header[2] < positions["Bridge"][2] < positions["Lower"][2] < bottom[2]
                    assert top[2] < positions["NestedRow"][2] < positions["Band"][2] < bottom[2]
            assert len({v[0] for v in positions.values()}) == 1, positions
            if not libreoffice:
                if prefix == "Foot":
                    assert page_height * 0.6 < header[2] < after[2] < second[1], positions
                else:
                    assert closing.y0 < header[2] < observations["Foot"]["Header"][2], positions
            positions["inner"] = table_objects(pdf[header[0]-1], positions, prefix, labels)
            positions["borders"] = painted_borders(pdf[header[0]-1], positions, libreoffice=libreoffice)
            # Grid edits add a 114 pt column to the footnote and remove
            # the first 72 pt column from the endnote.
            width = 186 if stage not in GRID else 114 if one_column else 300
            assert abs(positions["borders"]["double_width"]-width) < 1, "outer table width"
            observations[prefix] = positions
        foot = observations["Foot"]
        assert (foot["After"][0], foot["After"][2]) < second or second < (foot["Header"][0], foot["Header"][2])
        observations["second_note"] = [second[0], round(second[1], 2)]
        observations["reversed"] = second < (foot["Header"][0], foot["Header"][2])
    return observations


def border_controls(folder):
    import pymupdf
    controls = []
    for title,color in (("outer-double",(35,112,150)), ("inner-dash",(138,81,44))):
        with pymupdf.open(folder/"original-Open.pdf") as pdf:
            for page in pdf:
                for line in page.get_drawings():
                    if line["color"] and tuple(round(v*255) for v in line["color"]) == color:
                        page.draw_rect(line["rect"]+(-1,-1,1,1), color=None, fill=(1,1,1))
            try:
                check_pdf(pdf.tobytes(), "original", libreoffice=True)
            except AssertionError as e:
                assert e.args == ("covered table border",), (title,e)
                controls.append("writer-uno-hidden-"+title)
            else:
                raise AssertionError("Accepted covered table border: "+title)
    return controls


def check_stories(notes, name, reversed_order):
    original = name == "original"
    stage = name.partition("-")[2]
    labels = words(stage)
    direct = bool(labels)
    if reversed_order:
        assert original, "Wrong order after reimport"
    footer = "Final" if direct else "After"
    bodies = ["Foot"+footer, labels.get("SecondNote","SecondNote")]
    if reversed_order:
        bodies.reverse()
    assert notes["footnotes"] == [
        dict(before="e" if original else "!", after="A", paragraphs=bodies[:1]),
        dict(before="e", after="T", paragraphs=bodies[1:]),
    ], notes["footnotes"]
    assert notes["endnotes"] == [dict(before="l", after="M", paragraphs=["End"+footer])]
    if stage in GRID:
        foot = {"A1":["Foot"+labels["Header"]], "B1":["Center"], "C1":["East"], "A2":["FootWest"],
                "B2":["Bridge","Lower"], "C2":["FootTop", {"A1":[labels["FirstNote"]],"A2":["NestedRow"]}, ""],
                "C3":["Band"], "B4":[""], "C4":["FootBottom"]}
        end = {"A1":["EndTitle"], "A2":["EndTop", {"A1":[labels["LastNote"]]}, ""]}
        assert notes["tables"].count(foot) == notes["tables"].count(end) == 1, notes["tables"]
        return
    for prefix, first in (("Foot","First"), ("End","Last")):
        expected = {
            "A1": [prefix+("Title" if direct else "Header")],
            "A2": [prefix+("West" if direct else "Left")],
            "B2": [prefix+"Top", {"A1":[first+("Link" if direct else "Note")]}, ""],
            "B3": [prefix+"Bottom"],
        }
        assert notes["tables"].count(expected) == 1, (prefix, notes["tables"])


def story_controls(cases):
    from copy import deepcopy
    controls = []
    for label in ("wrong-anchor", "swapped-bodies", "missing-inner-cell", "old-link-text",
                  "lost-merged-paragraph", "lost-nested-row"):
        name = "chromium-grid" if label.startswith("lost-") else "chromium-direct"
        notes = deepcopy(cases[name]["stories"])
        if label == "wrong-anchor":
            notes["endnotes"][0]["before"] = "!"
        elif label == "swapped-bodies":
            first, second = notes["footnotes"]
            first["paragraphs"], second["paragraphs"] = second["paragraphs"], first["paragraphs"]
        else:
            table = next(t for t in notes["tables"] if t["A1"] == ["FootTitle"])
            if label in ("missing-inner-cell", "lost-merged-paragraph"):
                del table["B2"][1]
            elif label == "old-link-text":
                table["B2"][1]["A1"] = ["FirstNote"]
            else:
                del table["C2"][1]["A2"]
        try:
            check_stories(notes, name, False)
        except AssertionError:
            controls.append("writer-uno-"+label)
        else:
            raise AssertionError("Accepted damaged Writer observation: "+label)
    for label in ("wrong-note-author", "wrong-note-time", "missing-note-change", "unchanged-note-decision"):
        accepted = cases["chromium-pending-Accept"]
        changed = deepcopy(accepted)
        if label == "wrong-note-author":
            changed["changes"][0][1] = "Someone else"
        elif label == "wrong-note-time":
            changed["changes"][0][3][0] -= 1
        elif label == "missing-note-change":
            changed["changes"].pop()
        else:
            changed["stories"] = cases["chromium-pending-Reject"]["stories"]
        try:
            check_decision(changed, cases["chromium-accepted"], accepted["changes"])
        except AssertionError:
            controls.append("writer-uno-"+label)
        else:
            raise AssertionError("Accepted damaged Writer decision: "+label)
    return controls


def check_decision(decision, saved, changes):
    assert sorted(decision["changes"]) == sorted(changes)
    assert decision["positions"] == saved["positions"]
    assert decision["stories"] == saved["stories"]


def verify_downloads(files):
    check_package(source(), "original")
    assert files.keys() == ({f"note-tables-{stage}.docx" for stage in STAGES}
                            | {f"note-tables-{output}.pdf" for output in STAGES.values()})
    result = {}
    for stage, output in STAGES.items():
        check_package(files[f"note-tables-{stage}.docx"], stage)
        result[stage] = check_pdf(files[f"note-tables-{output}.pdf"], stage)
    return result


def collect(folder, reports, uno_python, soffice):
    from hashlib import sha256
    from browser_inputs import BROWSERS
    from writer_readback import readback, digest, SCRIPTS

    packages = {"original": source()}
    for name, project, _, files in reports:
        if name == "browser-note-tables.json":
            browser = BROWSERS[project]
            for stage in STAGES:
                key = browser if stage == "edited" else f"{browser}-{stage}"
                packages[key] = files[f"note-tables-{stage}.docx"]
    suffixes = ["" if stage == "edited" else "-"+stage for stage in STAGES]
    assert set(packages) == {"original"} | {b+s for b in ("chromium","firefox") for s in suffixes}
    observed = readback(folder, packages, "breaks", uno_python, soffice)
    assert observed["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
    cases = {}
    seen = set()
    expected_by_browser = {}
    for name, data in packages.items():
        browser,_,stage = name.partition("-")
        pending = stage == "pending"
        if pending:
            expected_by_browser[browser] = check_package(data, "pending")
        for action in (("Accept","Reject") if pending else ("Open",)):
            stem = name+"-"+action
            seen.add(stem)
            case = observed["cases"][stem]
            assert case["sha256"] == sha256(data).hexdigest()
            pdf = folder/(stem+".pdf")
            assert case["pdf_sha256"] == digest(pdf)
            assert case["before"]["tree"] == case["after"]["tree"]
            assert not case["after"]["changes"]
            if not pending:
                assert not case["before"]["changes"]
            result = action.lower()+"ed" if pending else stage or "edited"
            positions = check_pdf(pdf.read_bytes(), result, libreoffice=True)
            check_stories(case["notes"], f"{browser}-{result}" if pending else name, positions["reversed"])
            cases[stem if pending else name] = dict(sha256=case["sha256"], pdf_sha256=case["pdf_sha256"],
                                        positions=positions, stories=case["notes"], changes=case["before"]["changes"])
    assert observed["cases"].keys() == seen
    for key,case in cases.items():
        if key.startswith("chromium"):
            assert case["positions"] == cases[key.replace("chromium","firefox")]["positions"]
    for browser in ("chromium","firefox"):
        for action in ("Accept","Reject"):
            decision = cases[browser+"-pending-"+action]
            saved = cases[browser+"-"+action.lower()+"ed"]
            check_decision(decision, saved, expected_by_browser[browser])
    return dict(version=observed["version"], cases=cases, validator_sha256=digest(Path(__file__)),
                observer_sha256=observed["driver_sha256"])


if __name__ == "__main__":
    sys.stdout.buffer.write(source())
