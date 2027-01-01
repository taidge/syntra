"""Match the Word font declarations to browser runs, UNO properties and PDF spans."""
from copy import deepcopy
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from unicodedata import normalize
from xml.etree import ElementTree as ET
from zipfile import ZipFile

from browser_inputs import BROWSERS
from writer_readback import SCRIPTS, digest, readback
import pdf_fonts

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
from writer_fonts import FACES, LATIN, HIGH, MONO, CJK, typeface


def expected_runs(edited, switched=False):
    # One declaration per run. The paragraph also identifies its PDF baseline.
    minor = HIGH if switched else LATIN
    size = 15 if switched else 14
    return [
        (1, "latin", ["Latin",minor,12,False,False,False]),
        (1, "latin", ["Ω",MONO if switched else HIGH,12,False,False,False]),
        (1, "latin", ["é",minor,12,False,False,False]),
        (1, "east", ["中文",CJK,12,False,False,False]),
        (1, "latin" if switched else "east", ["āǎɑ",LATIN if switched else CJK,12,False,False,False]),
        (2, "latin", ["Base",LATIN if switched else MONO,size,False,not switched,not switched]),
        (2, "latin", ["É",LATIN,size,False,not switched,not switched]),
        (3, "complex", ["שלום",LATIN,16,True,False,True]),
        (4, "complex", ["CS42",MONO,18,False,True,False]),
        (5, "latin", ["DirectZ" if edited else "Direct",HIGH,size,True,False,False]),
    ]


def expected(edited, switched=False):
    return [row for _,_,row in expected_runs(edited,switched)]


def paragraph_texts(edited):
    texts = []
    for p,_,row in expected_runs(edited):
        if len(texts) < p:
            texts.append("")
        texts[p-1] += row[0]
    return texts


def inspect_source(raw, edited=False, switched=False):
    # The oracle reads the exact document/styles/theme parts, independently of
    # the Rust style cascade. Record the source of each effective family.
    with ZipFile(BytesIO(raw)) as z:
        document = ET.fromstring(z.read("word/document.xml"))
        styles = ET.fromstring(z.read("word/styles.xml"))
        theme = ET.fromstring(z.read("word/theme/theme1.xml"))
        settings = ET.fromstring(z.read("word/settings.xml"))
        table = ET.fromstring(z.read("word/fontTable.xml"))
        rels = ET.fromstring(z.read("word/_rels/document.xml.rels"))
        links = [r.get("Target") for r in rels if r.get("Type","").endswith("/fontTable")]
        assert links == ["fontTable.xml"], ("font table relationship",links)
        assert table.tag==W+"fonts"
        fonts = table.findall(W+"font")
        assert len(fonts)==1 and fonts[0].get(W+"name")==CJK
        charsets = fonts[0].findall(W+"charset")
        assert len(charsets)==1 and charsets[0].attrib=={W+"val":"00" if switched else "86"}, ("font charset",[c.attrib for c in charsets])
    lang = settings.find(W+"themeFontLang")
    assert (lang.get(W+"eastAsia"),lang.get(W+"bidi")) == ("zh-CN","he-IL")
    slots = styles.find(".//"+W+"docDefaults//"+W+"rFonts").attrib
    assert slots == {W+"asciiTheme":"minorAscii", W+"hAnsiTheme":"majorHAnsi",
                     W+"eastAsiaTheme":"minorEastAsia", W+"cstheme":"minorBidi"}
    a = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
    def face(group, tag, script=None):
        path = ".//"+a+group+"Font/"+a+tag
        if script:
            path += f"[@script='{script}']"
        match = theme.find(path)
        assert match is not None, path
        return match.get("typeface")
    by_id = {s.get(W+"styleId"):s for s in styles.findall(W+"style")}
    ps = document.findall(W+"body/"+W+"p")
    if not edited:
        source_runs = ["".join(t.text or "" for t in r.iter(W+"t")) for r in ps[0].findall(W+"r")]
        assert source_runs == ["LatinΩe","\u0301中文","āǎɑ"], ("unsplit source",source_runs)
    def style_of(p, local):
        return p.find(".//"+W+local).get(W+"val")
    assert [style_of(ps[i],"pStyle") for i in (1,4)] == ["Child","Child"]
    assert style_of(by_id["Child"],"basedOn")=="Base"
    def direction(element):
        nodes = element.findall(W+"pPr/"+W+"bidi")
        assert len(nodes) <= 1
        return nodes[0].get(W+"val","1") if nodes else None
    assert direction(by_id["Base"]) == ("0" if switched else "1"), ("Base direction",direction(by_id["Base"]))
    assert direction(by_id["Child"]) is None
    assert [direction(p) for p in ps] == [None,None,"1",None,"0"], ("direct direction",[direction(p) for p in ps])
    for i in (1,2,4):
        ind = ps[i].find(W+"pPr/"+W+"ind")
        margins = (ind.get(W+"start",ind.get(W+"left")),ind.get(W+"end",ind.get(W+"right")),ind.get(W+"firstLine"))
        assert margins == ("720","240",None if i==2 else "360"), ("indent",i+1,margins)
        jc = ps[i].find(W+"pPr/"+W+"jc")
        align = jc.get(W+"val") if jc is not None else "start"
        assert align in (("right","end") if i==2 else ("left","start")), ("alignment",i+1,align)
    assert not any(r.find(W+"rPr/"+W+"rtl") is not None for r in ps[1].findall(W+"r")), ("false run RTL",)
    assert style_of(by_id["Base"],"basedOn")=="Normal"
    defaults = styles.find(W+"docDefaults")
    assert style_of(defaults,"sz")=="24" and style_of(defaults,"szCs")=="32"
    assert style_of(by_id["Child"],"sz")==("30" if switched else "28")
    assert (by_id["Accent"].find(W+"rPr/"+W+"i") is None)==switched
    assert style_of(ps[1],"rStyle")=="Accent"
    def declared(parent, slot):
        return parent.find(".//"+W+"rFonts").get(W+slot)
    extended = ps[0].findall(W+"r")[-1].find(W+"rPr")
    assert extended.find(W+"lang").attrib=={W+"eastAsia":"ja-JP"}, ("test language",extended.find(W+"lang").attrib)
    assert extended.find(W+"rFonts").attrib=={W+"ascii":LATIN,W+"hAnsi":LATIN,W+"hint":"eastAsia"}
    families = [
        ("minorAscii",face("minor","latin")), ("majorHAnsi",face("major","latin")),
        ("minorAscii",face("minor","latin")), ("minorEastAsia/Hans",face("minor","font","Hans")),
        ("direct/hAnsi",declared(extended,"hAnsi")) if switched else
            ("minorEastAsia/Hans/charset=86",face("minor","font","Hans")),
        ("Child/Base/ascii",declared(by_id["Base"],"ascii")),
        ("Accent/hAnsi",declared(by_id["Accent"],"hAnsi")),
        ("minorBidi/Hebr",face("minor","font","Hebr")),
        ("direct/cs",declared(ps[3],"cs")), ("direct/ascii",declared(ps[4],"ascii"))]
    assert ["".join(t.text for t in p.iter(W+"t")) for p in ps] == paragraph_texts(edited)
    assert ps[2].find(".//"+W+"rtl") is not None and ps[3].find(".//"+W+"cs") is not None
    rows = expected(edited,switched)
    assert [f for _,f in families] == [r[1] for r in rows]
    return [dict(text=row[0], source=path, family=f) for row,(path,f) in zip(rows, families, strict=True)]


def inspect_download(raw, switched=False):
    inspect_source(raw,True,switched)
    with ZipFile(BytesIO(raw)) as z:
        body = z.read("word/document.xml")
    xml = ET.fromstring(body)
    paragraphs = xml.findall(W+"body/"+W+"p")
    assert [len(p.findall(W+"r")) for p in paragraphs] == [5,2,1,1,1]
    # Only direct declarations belong on the run. Even an identical literal
    # face here would stop a later theme or parent change from taking effect.
    direct = [
        {}, {"rFonts":{"asciiTheme":"majorHAnsi"}}, {}, {},
        {"rFonts":{"ascii":LATIN,"hAnsi":LATIN,"hint":"eastAsia"},"lang":{"eastAsia":"ja-JP"}},
        {"rStyle":{"val":"Accent"}},
        {"rStyle":{"val":"Accent"},"rFonts":{"ascii":LATIN}},
        {"b":{},"bCs":{},"sz":{"val":"32"},"rtl":{}},
        {"rFonts":{"ascii":MONO,"cs":MONO},"i":{},"iCs":{},"sz":{"val":"36"},"szCs":{"val":"36"},"cs":{}},
        {"rFonts":{"ascii":HIGH},"b":{}},
    ]
    for r,row,props in zip(xml.iter(W+"r"), expected(True,switched), direct, strict=True):
        assert "".join(t.text for t in r.iter(W+"t")) == row[0]
        nodes = r.findall(W+"rPr/*")
        assert len(nodes)==len(props)
        assert {n.tag:n.attrib for n in nodes} == {
            W+k:{W+a:v for a,v in values.items()} for k,values in props.items()}, row
    return body


def browsers(reports):
    import writer_fonts
    result = {}
    for _, project, report, files in reports:
        name = BROWSERS[project]
        assert name not in result and report["browser"] == name and report["browser_version"]
        assert set(files) == {"fonts-edited.docx","fonts-edited.pdf","fonts-switch.docx",
                              "fonts-resaved.docx","fonts-resaved.pdf"}
        assert report["deleted"] == ["Latin","Ω","中文","āǎɑ"], (name,"cluster deletion",report["deleted"])
        assert report["undone"] == expected(False), (name,"cluster undo",report["undone"])
        for phase in ("before","saved","reopened","restyled","resaved"):
            assert report[phase] == expected(phase!="before",phase in ("restyled","resaved")), (name,phase,report[phase])
        assert set(report["layout"]) == {"before","undone","saved","edited","switch","resaved"}
        for stage,layout in report["layout"].items():
            forward = ["ltr","left",48,16,24,24,False]
            base = forward if stage in ("switch","resaved") else ["rtl","right",16,48,24,24,False]
            assert layout == [base,["rtl","left",16,48,0,0,True],forward], (name,stage,"paragraph layout",layout)
        raw = files["fonts-edited.docx"]
        switched = files["fonts-switch.docx"]
        resaved = files["fonts-resaved.docx"]
        assert switched == writer_fonts.restyle(raw)
        assert inspect_download(raw) == inspect_download(switched,True) == inspect_download(resaved,True)
        # Disregard prefix changes made by ElementTree while editing the two parts.
        with ZipFile(BytesIO(switched)) as src, ZipFile(BytesIO(resaved)) as dst:
            for part in ("word/styles.xml","word/theme/theme1.xml","word/settings.xml","word/fontTable.xml"):
                assert ET.tostring(ET.fromstring(src.read(part))) == ET.tostring(ET.fromstring(dst.read(part))), part
        pdf = pdf_fonts.inspect(files["fonts-edited.pdf"], bounds=True)
        second = pdf_fonts.inspect(files["fonts-resaved.pdf"], bounds=True)
        check_print(pdf, True, False)
        check_print(second, True, False, True)
        result[name] = dict(**report, docx_sha256=sha256(raw).hexdigest(), pdf=pdf,
                            switch_sha256=sha256(switched).hexdigest(),
                            resaved_sha256=sha256(resaved).hexdigest(), resaved_pdf=second)
    assert result.keys() == set(BROWSERS.values())
    return result


def check_print(pdf, edited, writer, switched=False):
    assert len(pdf["pages"]) == 1
    # PDF shaping can compose the combining accent. XML and DOM are compared verbatim.
    glyphs = [(char,span) for span in pdf["pages"][0]["spans"] for char in normalize("NFD",span["text"])]
    pos = 0
    differences = []
    substitutions = {}
    baselines = []
    known = {"Ω":(LATIN,12,False), "É":(MONO,14,True), "CS42":(LATIN,12,False)} if writer and not edited else {}
    if writer and not switched:
        known["āǎɑ"] = (LATIN,12,False)
    # 612 pt paper, 72 pt margins. The 36 pt start and 18 pt first line
    # insets mirror when Base changes. Hebrew is end-aligned 12 pt from the left.
    edges = {2:(0,126) if switched else (1,486), 3:(0,84), 5:(0,126)}
    positions = {}
    for paragraph, _, (text, family, size, bold, italic, _) in expected_runs(edited,switched):
        token = normalize("NFD", text)
        chars = glyphs[pos:pos+len(token)]
        pos += len(token)
        assert "".join(c for c,_ in chars) == token, (text, chars)
        if paragraph in edges:
            side, _ = edges[paragraph]
            extreme = max if side else min
            x = extreme(span["x"][side] for _,span in chars)
            positions[paragraph] = extreme(positions.get(paragraph,x),x)
        for _,span in chars:
            y = span["origin"][1]
            if len(baselines) < paragraph:
                assert not baselines or y - baselines[-1] > 8, (text,y,baselines)
                baselines.append(y)
            assert abs(y-baselines[-1]) <= 1, (text,y,baselines)
            face = span["face"].split("+")[-1].replace(" ","").lower()
            points = span["points"]
            expected_italic = italic
            actual = typeface(face)
            if actual in FACES[family] and abs(points-size) <= 0.1:
                if actual != FACES[family][0]:
                    substitutions[text] = dict(requested=family, printed=span["face"])
            else:
                assert text in known, (text,family,size,span)
                alternate, height, expected_italic = known[text]
                assert actual in FACES[alternate] and abs(points-height)<=0.1, (text,span)
                if text not in differences:
                    differences.append(text)
            assert ("bold" in face)==bold, (text,face)
            assert ("italic" in face or "oblique" in face)==expected_italic, (text,face)
    assert len(glyphs)==pos, glyphs[pos:]
    for p,(_,target) in edges.items():
        assert abs(positions[p]-target) <= 1, ("paragraph edge",p,target,positions[p])
    pdf.update(substitutions=substitutions, baselines=baselines, paragraph_edges={str(p):x for p,x in positions.items()})
    return differences


def verify_readback(folder, packages, observed):
    assert observed["observer_sha256"] == digest(SCRIPTS/"writer_fonts_uno.py")
    assert observed["cases"].keys() == packages.keys()
    results = {}
    for name,raw in packages.items():
        edited = name!="source"
        switched = name.endswith(("-switch","-resaved"))
        case = observed["cases"][name]
        assert case["sha256"] == sha256(raw).hexdigest(), (name,"DOCX digest")
        for p in (2,3,5):
            actual = case["layout"][p-1]
            mode = int(p==3 or (p==2 and not switched))
            assert actual["mode"] == mode, (name,"paragraph",p,"direction",mode,actual)
            for key,value in [("left",1270),("right",423),("first",0 if p==3 else 635)]:
                assert abs(actual[key]-value)<=1, (name,"paragraph",p,key,value,actual)
        paragraphs = case["paragraphs"]
        texts = paragraph_texts(edited)
        assert len(paragraphs)==len(texts), (name,"paragraph count",len(paragraphs))
        for p,(runs,text) in enumerate(zip(paragraphs,texts,strict=True),1):
            actual = "".join(r["text"] for r in runs)
            assert actual==text, (name,"paragraph",p,text,actual)
        # Index each scalar by its actual UNO text portion. Writer can split
        # a combining mark from its base or coalesce the whole paragraph.
        portions = [[(j,r) for j,r in enumerate(runs,1) for _ in r["text"]] for runs in paragraphs]
        offsets = [0] * len(texts)
        for p,slot,row in expected_runs(edited,switched):
            text,font,size = row[:3]
            start = offsets[p-1]
            offsets[p-1] += len(text)
            if not edited and text in ("Ω","É"):
                continue
            for j,run in portions[p-1][start:offsets[p-1]]:
                actual = run.get(slot),run.get("size" if slot=="latin" else slot+"_size")
                assert actual==(font,size), (name,"paragraph",p,"portion",j,text,slot,(font,size),actual)
        try:
            pdf = pdf_fonts.inspect((folder/(name+".pdf")).read_bytes(), case["pdf_sha256"], bounds=True)
            differences = check_print(pdf,edited,True,switched)
        except AssertionError as exc:
            raise AssertionError((name,"PDF",*exc.args)) from exc
        results[name] = dict(**case, pdf=pdf, print_differences=differences)
    return results


def read_styles(name, raw):
    # A consumer has to resolve references by *type* as well as id. Reading
    # w:rStyle from XML alone would miss a paragraph style used as a character style.
    from docx import Document
    paragraphs = Document(BytesIO(raw)).paragraphs
    switched = name.endswith(("-switch","-resaved"))
    child = paragraphs[1].style
    assert child and child.style_id=="Child" and paragraphs[4].style==child, name
    parent = child.base_style
    assert parent and parent.style_id=="Base" and parent.base_style.style_id=="Normal", name
    runs = paragraphs[1].runs
    assert runs and all(r.style and r.style.style_id=="Accent" for r in runs), (name,"Accent")
    direct, = paragraphs[4].runs
    assert all(r.font.size is None for r in [*runs,direct]), (name,"local size")
    assert all(r.italic is None for r in runs) and runs[0].font.name is None, name
    actual = dict(parent_font=parent.font.name, child_points=child.font.size.pt,
                  accent_italic=runs[0].style.font.italic, direct_font=direct.font.name, bold=direct.bold)
    assert actual==dict(parent_font=LATIN if switched else MONO, child_points=15 if switched else 14,
                        accent_italic=None if switched else True, direct_font=HIGH, bold=True), (name,actual)
    return dict(sha256=sha256(raw).hexdigest(), **actual)


def collect(folder, reports, uno_python, soffice):
    import docx
    import writer_fonts
    clients = browsers(reports)
    packages = {"source":writer_fonts.source()}
    for _,project,_,files in reports:
        name = BROWSERS[project]
        packages[name] = files["fonts-edited.docx"]
        packages[name+"-switch"] = files["fonts-switch.docx"]
        packages[name+"-resaved"] = files["fonts-resaved.docx"]
    styles = {name:read_styles(name,raw) for name,raw in packages.items()}
    observed = readback(folder, packages, "fonts", uno_python, soffice)
    declarations = inspect_source(packages["source"])
    cases = verify_readback(folder, packages, observed)
    controls = []

    def reject(label, check, *args, location=None):
        try:
            check(*args)
        except AssertionError as exc:
            if location is not None:
                assert exc.args[0][:len(location)]==location, (label,exc.args)
            controls.append(label)
        else:
            raise AssertionError(label)

    reject("missing-font-browser",browsers,reports[:1])
    def mutate(name,part,old,new):
        data = BytesIO()
        with ZipFile(BytesIO(packages[name])) as src, ZipFile(data,"w") as dst:
            for path in src.namelist():
                raw = src.read(path)
                if path==part:
                    assert old in raw
                    raw = raw.replace(old,new)
                dst.writestr(path,raw)
        return data.getvalue()

    reject("unsplit-source-accent",inspect_source,
           mutate("source","word/document.xml",b"e</w:t></w:r><w:r><w:t>",b"e</w:t><w:t>"),
           location=("unsplit source",))
    bad = deepcopy(reports)
    bad[0][2]["deleted"].insert(2,"e")
    reject("deleted-accent-only",browsers,bad)
    reject("unlinked-font-table",inspect_source,
           mutate("source","word/_rels/document.xml.rels",b'Target="fontTable.xml"',b'Target="styles.xml"'),
           location=("font table relationship",))
    reject("misleading-chinese-language",inspect_source,
           mutate("source","word/document.xml",b'ja-JP',b'zh-CN'),location=("test language",))
    reject("lost-parent-direction",inspect_source,
           mutate("source","word/styles.xml",b"<w:bidi/>",b""),location=("Base direction",))
    reject("frozen-paragraph-direction",inspect_source,
           mutate("source","word/document.xml",b'<w:ind w:start=',b'<w:bidi/><w:ind w:start='),location=("direct direction",))
    reject("lost-direction-override",inspect_download,
           mutate("firefox-resaved","word/document.xml",b'<w:bidi w:val="0"/>',b""),True,location=("direct direction",))
    reject("inverted-indent",inspect_source,
           mutate("source","word/document.xml",b'w:start="720"',b'w:start="240"'),location=("indent",2))
    reject("lost-gb2312-charset",inspect_download,
           mutate("chromium","word/fontTable.xml",b'val="86"',b'val="80"'),location=("font charset",))
    reject("stale-resaved-charset",inspect_download,
           mutate("firefox-resaved","word/fontTable.xml",b'val="00"',b'val="86"'),True,location=("font charset",))
    reject("missing-hans-mapping",inspect_source,
           mutate("source","word/theme/theme1.xml",b'script="Hans"',b'script="Xxxx"'))
    reject("wrong-character-style-kind",read_styles,"source",
           mutate("source","word/styles.xml",b'w:type="character"',b'w:type="paragraph"'),location=("source","Accent"))
    reject("lost-parent-style",inspect_download,
           mutate("chromium-resaved","word/styles.xml",b'w:basedOn w:val="Base"',b'w:basedOn w:val="Normal"'),True)
    reject("flattened-theme-slot",inspect_download,
           mutate("firefox-resaved","word/document.xml",b'w:asciiTheme="majorHAnsi"',b'w:ascii="Courier New"'),True)
    for label,attachment,wrong in [("unchanged-theme-package","fonts-switch.docx","fonts-edited.docx"),
                                   ("stale-theme-print","fonts-resaved.pdf","fonts-edited.pdf")]:
        bad = deepcopy(reports)
        bad[0][3][attachment] = bad[0][3][wrong]
        reject(label,browsers,bad)
    bad = deepcopy(reports)
    bad[0][3]["fonts-resaved.docx"] = mutate(BROWSERS[bad[0][1]]+"-resaved","word/document.xml",
                                            b'w:line="240"',b'w:line="280"')
    reject("altered-theme-body",browsers,bad)
    for label,stage,p,col,value in [
            ("stale-layout-direction","switch",0,0,"rtl"),
            ("unmirrored-paragraph","before",0,2,48),
            ("lost-first-line-offset","resaved",2,5,0),
            ("forced-run-direction","edited",0,6,True)]:
        bad = deepcopy(reports)
        bad[0][2]["layout"][stage][p][col] = value
        reject(label,browsers,bad,location=(BROWSERS[bad[0][1]],stage,"paragraph layout"))
    for label,stage,index,col,value in [
            ("collapsed-high-ansi","before",1,1,LATIN),
            ("normalized-source-text","before",2,0,"é"),
            ("split-cluster-undo","undone",2,0,"e"),
            ("ignored-font-charset","reopened",4,1,LATIN),
            ("stale-charset-face","restyled",4,1,CJK),
            ("stale-font-edit","saved",9,0,"Direct"),
            ("stale-parent-size","restyled",5,2,14),
            ("lost-direct-override","resaved",9,1,LATIN),
            ("lost-rtl-direction","reopened",7,5,False)]:
        bad = deepcopy(reports)
        bad[0][2][stage][index][col] = value
        reject(label,browsers,bad)
    bad = deepcopy(clients["chromium"]["pdf"])
    bad["pages"][0]["spans"][1]["origin"][1] += 8
    reject("split-font-baseline",check_print,bad,True,False)
    bad = deepcopy(clients["chromium"]["pdf"])
    for span in bad["pages"][0]["spans"]:
        if abs(span["origin"][1] - bad["baselines"][1]) <= 1:
            span["x"] = [x + 12 for x in span["x"]]
    reject("shifted-paragraph-edge",check_print,bad,True,False,location=("paragraph edge",2,486))
    bad = deepcopy(observed)
    bad["cases"]["firefox-switch"]["layout"][1]["mode"] = 1
    reject("stale-uno-direction",verify_readback,folder,packages,bad,
           location=("firefox-switch","paragraph",2,"direction",0))
    bad = deepcopy(clients["chromium"]["pdf"])
    bad["pages"][0]["spans"][-1]["points"] = 11
    reject("changed-font-size",check_print,bad,True,False)
    bad = deepcopy(clients["chromium"]["pdf"])
    bad["pages"][0]["spans"][-1]["face"] = "TimesNewRomanPSMT"
    reject("lost-font-weight",check_print,bad,True,False)
    bad = deepcopy(observed)
    runs = bad["cases"]["source"]["paragraphs"][0]
    j, = [i for i,r in enumerate(runs,1) if "中" in r["text"]]
    runs[j-1]["east"] = "Unknown"
    reject("wrong-theme-face",verify_readback,folder,packages,bad,
           location=("source","paragraph",1,"portion",j,"中文","east",(CJK,12),("Unknown",12)))
    bad = deepcopy(observed)
    runs = bad["cases"]["source"]["paragraphs"][0]
    runs[:] = [dict(r,text=c) for r in runs for c in r["text"]]
    verify_readback(folder,packages,bad)
    j, = [i for i,r in enumerate(runs,1) if r["text"]=="\u0301"]
    runs[j-1]["latin"] = MONO
    reject("wrong-uno-accent-face",verify_readback,folder,packages,bad,
           location=("source","paragraph",1,"portion",j,"é","latin",(LATIN,12),(MONO,12)))
    bad = deepcopy(observed)
    runs = bad["cases"]["chromium"]["paragraphs"][0]
    runs[:] = [dict(r,text=c) for r in runs for c in r["text"]]
    j, = [i for i,r in enumerate(runs,1) if r["text"]=="ɑ"]
    runs[j-1]["east"] = LATIN
    reject("wrong-uno-ipa-face",verify_readback,folder,packages,bad,
           location=("chromium","paragraph",1,"portion",j,"āǎɑ","east",(CJK,12),(LATIN,12)))
    bad = deepcopy(observed)
    bad["cases"]["firefox-switch"]["paragraphs"][1][0]["size"] = 14
    reject("stale-uno-parent-size",verify_readback,folder,packages,bad,
           location=("firefox-switch","paragraph",2,"portion",1,"Base","latin",(LATIN,15),(LATIN,14)))
    bad = deepcopy(clients["chromium"]["pdf"])
    bad["pages"][0]["spans"][0]["face"] = "Unknown"
    reject("wrong-printed-family",check_print,bad,True,False)
    bad["pages"][0]["spans"][0]["face"] = "ArialNarrow"
    reject("wrong-font-width",check_print,bad,True,False)
    # An observed LibreOffice substitution must still fail for Syntra and Word PDFs.
    bad = deepcopy(clients["chromium"]["pdf"])
    spans = bad["pages"][0]["spans"]
    i, = [i for i,s in enumerate(spans) if "ɑ" in s["text"]]
    run = spans[i]
    prefix, _, suffix = run["text"].partition("ɑ")
    spans[i:i+1] = [dict(run,text=t,face=f) for t,f in (
        (prefix,run["face"]),("ɑ","ArialMT"),(suffix,run["face"])) if t]
    assert check_print(bad,True,True) == ["āǎɑ"]
    reject("leaked-ipa-substitution",check_print,bad,True,False,location=("āǎɑ",CJK,12))
    bad = deepcopy(observed)
    bad["cases"]["firefox"]["pdf_sha256"] = observed["cases"]["source"]["pdf_sha256"]
    reject("wrong-font-print",verify_readback,folder,packages,bad,location=("firefox","PDF"))
    return dict(source_sha256=sha256(packages["source"]).hexdigest(),
                python_docx=dict(version=docx.__version__, cases=styles),
                declarations=declarations, browsers=clients, libreoffice=dict(version=observed["version"], cases=cases),
                validator_sha256=digest(Path(__file__))), controls


if __name__ == "__main__":
    import argparse
    if not __debug__:
        raise RuntimeError("Word verification requires Python assertions")
    parser = argparse.ArgumentParser(description="Verify the printed text, fonts and sizes in the Word export")
    parser.add_argument("sample", choices=["source.docx"] + [
        browser+suffix+".docx" for browser in BROWSERS.values() for suffix in ("","-switch","-resaved")])
    parser.add_argument("pdf", type=Path)
    args = parser.parse_args()
    rendered = pdf_fonts.inspect(args.pdf.read_bytes(), bounds=True)
    check_print(rendered, args.sample!="source.docx", False, "-" in args.sample)
    print(rendered)
