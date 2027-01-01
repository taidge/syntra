"""Independent split instructions and deliberately stale caches in three stories."""
from io import BytesIO
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile, ZipInfo

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"


def long_endnote():
    body = ('<w:body><w:p><w:r><w:t>Start</w:t><w:endnoteReference w:id="4"/></w:r></w:p>'
            '<w:sectPr><w:pgSz w:w="8640" w:h="7200"/><w:pgMar w:top="720" w:right="720" '
            'w:bottom="800" w:left="720" w:header="0" w:footer="0" w:gutter="0"/>'
            '<w:pgNumType w:start="9"/></w:sectPr></w:body>')
    rows = []
    for n in range(47):
        text = '<w:r><w:endnoteRef/></w:r>' if n == 0 else ""
        text += f'<w:r><w:t xml:space="preserve"> Line{n:02} </w:t></w:r>'
        if n in (0,23,46):
            text += field("PAGE")+'<w:r><w:t>/</w:t></w:r>'+field("NUMPAGES")
        rows.append('<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>'
                    '</w:pPr>'+text+'</w:p>')
    return package(body, "", '<w:endnote w:id="4">'+"".join(rows)+'</w:endnote>')


def check_long_endnote(data, edited, *, note_id=4):
    import pymupdf
    import re
    labels, values = [], []
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == 2
        for page in doc:
            links = [(link.get("nameddest"),link.get("page")) for link in page.get_links()]
            assert links == ([] if page.number else [(f"writer-endnote-{note_id}",0)]), "endnote-link"
            words = page.get_text("words",sort=True)
            for word in words:
                if not re.fullmatch(r"Line\d\d",word[4]):
                    continue
                label = int(word[4][4:])
                labels.append(label)
                if label in (0,23,46):
                    result, = [w for w in words if w[0] > word[2] and abs(w[1]-word[1]) < 1]
                    assert result[4] == f"{9+page.number}/{len(doc)}"
                    parts = result[4].split("/")
                    for part in parts:
                        box, = page.search_for(part, clip=pymupdf.Rect(result[:4]))
                        ink = page.get_pixmap(clip=box+(1,1,-1,-1), annots=False, dpi=144)
                        assert ink.samples and min(ink.samples) < 120, "hidden-field"
                    values.extend(parts)
        assert labels == [0,*range(19 if edited else 1,47)]
        assert values[::2] == (["9","9","10"] if edited else ["9","10","10"])
    return values


def verify_endnote(browser, observed, original, edited):
    import pymupdf
    expected = [check_long_endnote(original,False), check_long_endnote(edited,True)]
    assert observed == expected
    controls = []
    for reason in ("hidden-field", "endnote-link"):
        with pymupdf.open(stream=original, filetype="pdf") as doc:
            page = doc[0]
            if reason == "hidden-field":
                # Leave PAGE visible and NUMPAGES extractable under a white patch.
                row, = page.search_for("9/2")
                box, = page.search_for("2",clip=row)
                page.draw_rect(box,color=None,fill=(1,1,1))
            else:
                link, = page.get_links()
                page.delete_link(link)
            damaged = doc.tobytes()
        try:
            check_long_endnote(damaged,False)
        except AssertionError as error:
            assert str(error) == reason, (reason,error)
            controls.append(f"long-endnote-{browser}-{reason}")
        else:
            raise AssertionError("Missed "+reason)
    return controls


def field(code):
    return f'<w:fldSimple w:instr=" {code} "><w:r><w:rPr><w:b/></w:rPr><w:t>STALE</w:t></w:r></w:fldSimple>'


def source():
    def run(t):
        return f'<w:r><w:t xml:space="preserve">{t}</w:t></w:r>'

    def row(name, *fields):
        return run(name+" ") + run(" / ").join(map(field,fields))

    seq = r"SEQ Ticket \n"
    br = '<w:p><w:r><w:br w:type="page"/></w:r></w:p>'
    body = ('<w:body><w:p><w:bookmarkStart w:id="12" w:name="Rate"/>'+run("17")+
            '<w:bookmarkEnd w:id="12"/></w:p><w:p>'+run("AnchorOne")+
            '<w:r><w:footnoteReference w:id="1"/></w:r></w:p><w:p>'+
            row("Begin",r"SEQ Ticket \r 40", "PAGE")+'</w:p>'+br+
            '<w:p>'+run("AnchorEnd")+'<w:r><w:endnoteReference w:id="1"/></w:r>'+
            run("AnchorTwo")+'<w:r><w:footnoteReference w:id="2"/></w:r></w:p>'+br+
            '<w:p>'+row("LastSheet",seq,"PAGE")+'</w:p>'+
            '<w:sectPr><w:pgNumType w:start="9"/></w:sectPr></w:body>')
    choice = ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
              '<w:r><w:instrText> IF </w:instrText></w:r>'+field("PAGE")+
              '<w:r><w:instrText> = 9 "First" "Later" </w:instrText></w:r>'
              '<w:r><w:fldChar w:fldCharType="separate"/></w:r>'+run("STALE")+
              '<w:r><w:fldChar w:fldCharType="end"/></w:r>')
    table = ('<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="1620"/><w:gridCol w:w="1620"/></w:tblGrid>'
             '<w:tr><w:tc><w:p>'+run("13")+'</w:p></w:tc><w:tc><w:p>'+field("= A1 * 3")+
             '</w:p></w:tc></w:tr></w:tbl>')
    foot = ('<w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r>'+
            row(" Small","PAGE","NUMPAGES","REF Rate",seq)+run(" / ")+choice+
            '</w:p>'+table+'<w:p>'+run("FootTail")+'</w:p></w:footnote>'+
            '<w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r>'+
            row(" Other","PAGE","SECTIONPAGES",seq)+'</w:p></w:footnote>')
    end = ('<w:endnote w:id="1"><w:p><w:r><w:endnoteRef/></w:r>'+
           row(" Finish","PAGE","NUMPAGES","REF Rate",seq)+'</w:p></w:endnote>')
    return package(body, foot, end)


def package(body, foot, end):
    types, links = [], []
    zip_bytes = BytesIO()
    pkg = 'http://schemas.openxmlformats.org/package/2006'
    with ZipFile(zip_bytes,'w') as z:
        def add(name,content):
            entry = ZipInfo(name)
            entry.create_system = 0
            z.writestr(entry, content)
        for tag,content in (("document",body),("footnotes",foot),("endnotes",end)):
            if not content:
                continue
            add(f"word/{tag}.xml", f'<w:{tag} xmlns:w="{W[1:-1]}">{content}</w:{tag}>')
            suffix = "document.main" if tag=="document" else tag
            types.append(f'<Override PartName="/word/{tag}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{suffix}+xml"/>')
            if tag!="document":
                links.append(f'<Relationship Id="{tag}" Type="{REL}/{tag}" Target="{tag}.xml"/>')
        add("[Content_Types].xml",f'<Types xmlns="{pkg}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>{"".join(types)}</Types>')
        add("_rels/.rels",f'<Relationships xmlns="{pkg}/relationships"><Relationship Id="main" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>')
        add("word/_rels/document.xml.rels",f'<Relationships xmlns="{pkg}/relationships">{"".join(links)}</Relationships>')
    return zip_bytes.getvalue()


def check_package(data, edited):
    with ZipFile(BytesIO(data)) as package:
        body, foot, end = [ET.fromstring(package.read(f"word/{part}.xml"))
                           for part in ("document","footnotes","endnotes")]
    assert body.find(".//"+W+"pgNumType").get(W+"start") == "9"
    assert [x.get(W+"id") for x in body.iter(W+"footnoteReference")] == ["1","2"]
    assert [x.get(W+"id") for x in body.iter(W+"endnoteReference")] == ["1"]
    rate = body.find(".//"+W+"p")
    start = rate.find(W+"bookmarkStart")
    assert start.get(W+"name") == "Rate"
    assert rate.find(W+"bookmarkEnd").get(W+"id") == start.get(W+"id")
    assert "".join(rate.itertext()) == ("127" if edited else "17")
    assert [n.get(W+"id") for n in foot] == ["1","2"]
    assert [n.get(W+"id") for n in end] == ["1"]

    def fields(node, *commands):
        simple = list(node.iter(W+"fldSimple"))
        assert [f.get(W+"instr").strip() for f in simple] == list(commands)
        for field in simple:
            assert field.find(".//"+W+"b") is not None
            if edited:
                assert field.get(W+"dirty") == "true" and not list(field.iter(W+"t"))
            else:
                assert "".join(field.itertext()) == "STALE"

    seq = r"SEQ Ticket \n"
    fields(body, r"SEQ Ticket \r 40", "PAGE", seq, "PAGE")
    first, second = foot
    fields(first[0], "PAGE", "NUMPAGES", "REF Rate", seq, *([] if edited else ["PAGE"]))
    fields(second, "PAGE", "SECTIONPAGES", seq)
    fields(end, "PAGE", "NUMPAGES", "REF Rate", seq)
    left, right = first.find(W+"tbl").findall(".//"+W+"tc")
    assert "".join(left.itertext()) == ("24" if edited else "13")
    fields(right, "= A1 * 3")
    # The source wraps a simple PAGE inside a split IF. The writer emits
    # genuinely nested complex fields with no cached result in either one.
    tokens = []
    for node in first[0].iter():
        if node.tag == W+"fldChar":
            kind = node.get(W+"fldCharType")
            if edited and kind == "begin":
                assert node.get(W+"dirty") == "true"
            tokens.append(f" [{kind}] ")
        elif node.tag == W+"instrText":
            tokens.append(node.text)
        elif node.tag == W+"fldSimple" and tokens:
            tokens.append(" [begin] "+node.get(W+"instr")+" [end] ")
    expected = '[begin] IF [begin] PAGE [end] = 9 "First" "Later" [separate] [end]'
    assert "".join(tokens).split() == expected.split()
    assert sum(t.text == "STALE" for part in (body,foot,end)
               for t in part.iter(W+"t")) == (0 if edited else 18)


def check_pdf(data, edited, *, external=False, native_word=False):
    import pymupdf
    rate, value, result = ("127","24","72") if edited else ("17","13","39")
    expected = [
        [rate, "AnchorOne1", "Begin 40 / 9", f"1 Small 9 / 3 / {rate} / 1 / First", value, result, "FootTail"],
        ["AnchorEndiAnchorTwo2", "2 Other 10 / 3 / 2"],
        ["LastSheet 41 / 11", f"i Finish 11 / 3 / {rate} / 1"],
    ]
    if external:
        # Writer refreshes REF and the calculation during PDF export, but
        # numbers all three parts together and displays two field caches.
        cache = "" if edited else "STALE"
        expected[0][3] = expected[0][3].replace("First",cache)
        expected[1][1] = f"2 Other 10 / {cache} / 41"
        expected[2] = ["LastSheet 43 / 11", f"i Finish 11 / 3 / {rate} / 42"]
    positions = {}
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        assert len(pdf) == 3
        for i, page in enumerate(pdf):
            words = page.get_text("words")
            def one(label):
                matches = [w for w in words if w[4] == label]
                assert len(matches) == 1, (i, label, matches)
                return matches[0]
            # Chrome paints the absolutely positioned notes directly after
            # the reference. Compare by physical line instead of paint order.
            lines = []
            for word in sorted(words, key=lambda w: w[1]):
                if not lines or word[1] - lines[-1][0][1] > 4:
                    lines.append([])
                lines[-1].append(word)
            actual = "".join(w[4] for line in lines for w in sorted(line))
            assert actual == "".join(expected[i]).replace(" ",""), (i,actual,expected[i])
            label = ("Small","Other","Finish")[i]
            y = one(label)[1]
            if i < 2:
                assert .75 * page.rect.height < y < page.rect.height - 20
            else:
                assert y > one("LastSheet")[3]
            if i == 0:
                assert y < one(value)[1] < one("FootTail")[1]
                assert abs(one(value)[1]-one(result)[1]) < 1 and one(result)[0] > one(value)[2]+25
            # Text extraction also finds covered glyphs. Sample the printed
            # pixels for each number and the result of the nested condition.
            for x0,y0,x1,y1,text,*_ in words:
                if not (text.isdecimal() or text == "First"):
                    continue
                clip = pymupdf.Rect(x0,y0,x1,y1)
                pixels = page.get_pixmap(matrix=pymupdf.Matrix(2,2), clip=clip, colorspace=pymupdf.csGRAY)
                assert pixels.samples and min(pixels.samples) < 150, (i,text,"invisible result")
            if not external and not native_word:
                targets = {"writer-footnote-1":0, "writer-footnote-2":1, "writer-endnote-1":2}
                expected_links = [["writer-footnote-1"], ["writer-endnote-1","writer-footnote-2"], []]
                visible = []
                for link in page.get_links():
                    name = link.get("nameddest")
                    assert name in targets and targets[name] == link.get("page"), link
                    # Chrome also clips the top of the second-page links
                    # into the preceding margin. Never count that as a marker.
                    if link["from"].height <= 3:
                        assert i == 0 and name in expected_links[1] and link["from"].y0 > .9 * page.rect.height
                    else:
                        visible.append(name)
                assert sorted(visible) == expected_links[i], visible
            positions[label] = dict(page=i+1, y=round(y,2), text=actual)
    return positions


def check_stories(notes, tree, edited):
    # The UNO snapshot precedes Writer's PDF refresh. Assert what was
    # actually read separately from the recalculated print results.
    cache = "" if edited else "STALE"
    choice = "" if edited else "0STALE"
    gap = [] if edited else [["body",""]]
    assert tree == [
        ["body","127" if edited else "17"], ["body","AnchorOne1"], ["body",f"Begin {cache} / 9"],
        *gap, ["body","AnchorEndiAnchorTwo2"], *gap, ["body",f"LastSheet {cache} / 11"]]
    assert notes == dict(
        footnotes=[
            dict(before="e", after="\r\n", paragraphs=[f" Small 9 / 3 / {cache} / {cache} / {choice}", "FootTail"]),
            dict(before="o", after="\r\n", paragraphs=[f" Other 10 / {cache} / {cache}"])],
        endnotes=[dict(before="d", after="A", paragraphs=[f" Finish 11 / 3 / {cache} / {cache}"])],
        tables=[dict(A1=["24" if edited else "13"], B1=[cache])]), notes


def verify_downloads(files):
    assert files.keys() == {"note-fields-original.pdf", "note-fields-reopened.pdf", "note-fields-edited.docx"}
    check_package(files["note-fields-edited.docx"], True)
    return {stage: check_pdf(files[f"note-fields-{stage}.pdf"], stage == "reopened")
            for stage in ("original", "reopened")}


def collect(folder, reports, uno_python, soffice):
    from copy import deepcopy
    from hashlib import sha256
    from browser_inputs import BROWSERS
    from writer_readback import readback, digest, SCRIPTS

    packages = {"original":source()}
    for name, project, _, files in reports:
        if name == "browser-note-fields.json":
            packages[BROWSERS[project]] = files["note-fields-edited.docx"]
    assert set(packages) == {"original","chromium","firefox"}
    observed = readback(folder, packages, "breaks", uno_python, soffice)
    assert observed["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
    assert observed["cases"].keys() == {name+"-Open" for name in packages}
    cases = {}
    for name, data in packages.items():
        edited = name != "original"
        check_package(data, edited)
        case = observed["cases"][name+"-Open"]
        assert case["sha256"] == sha256(data).hexdigest()
        pdf = folder/(name+"-Open.pdf")
        assert case["pdf_sha256"] == digest(pdf)
        assert case["before"] == case["after"] and not case["before"]["changes"]
        tree = case["before"]["tree"]
        check_stories(case["notes"], tree, edited)
        positions = check_pdf(pdf.read_bytes(), edited, external=True)
        cases[name] = dict(sha256=case["sha256"], pdf_sha256=case["pdf_sha256"],
                           positions=positions, stories=case["notes"], tree=tree)
    assert cases["chromium"]["positions"] == cases["firefox"]["positions"]
    controls = []
    for fault in ("source-value","reversed-anchors","stale-bookmark","wrong-end-page"):
        case = deepcopy(cases["chromium"])
        notes = case["stories"]
        if fault == "source-value":
            notes["tables"][0]["A1"] = ["13"]
        elif fault == "reversed-anchors":
            notes["footnotes"].reverse()
        elif fault == "stale-bookmark":
            case["tree"][0][1] = "17"
        else:
            note = notes["endnotes"][0]["paragraphs"]
            note[0] = note[0].replace("11","10")
        try:
            check_stories(notes, case["tree"], True)
        except AssertionError:
            controls.append("note-fields-"+fault)
        else:
            raise AssertionError(fault)
    return dict(version=observed["version"], cases=cases, validator_sha256=digest(Path(__file__)),
                observer_sha256=observed["driver_sha256"]), controls


if __name__ == "__main__":
    if len(sys.argv) == 1:
        sys.stdout.buffer.write(source())
    elif sys.argv[1:] == ["--long-endnote"]:
        sys.stdout.buffer.write(long_endnote())
    else:
        from hashlib import sha256
        import json
        sample, path = sys.argv[1:]
        assert sample in ("original.docx","chromium.docx","firefox.docx")
        pdf = Path(path).read_bytes()
        positions = check_pdf(pdf, sample != "original.docx", native_word=True)
        print(json.dumps(dict(sha256=sha256(pdf).hexdigest(), positions=positions)))
