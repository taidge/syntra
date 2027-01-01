"""Ensure the first failure survives disposal and cannot be replayed as a pass."""
import json
from contextlib import contextmanager
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from unittest.mock import Mock, PropertyMock, patch

from run_checks import require_writer_inputs
from writer_readback import SCRIPTS, digest, readback

sys.path.insert(0, str(SCRIPTS))
from writer_fonts_uno import observe


def check_inline_print(local):
    import pymupdf
    from word_layout import inspect

    def print_tokens(name, per_page, skip=None):
        tokens = [f"{letter}{i:03}" for letter in "NMS" for i in range(224)]
        path = local / (name + ".pdf")
        with pymupdf.open() as doc:
            for start in range(0, len(tokens), per_page):
                page = doc.new_page(width=360, height=432)
                page.insert_text((155, 34), f"Title{len(doc)}")
                page.insert_text((155, 405), "Intro")
                for row in range(start, min(start+per_page, len(tokens)), 14):
                    line = tokens[row:min(row+14,start+per_page)]
                    page.insert_text((24, 80+(row-start)//14*16),
                                     " ".join(t for t in line if t != skip), fontsize=7)
            doc.save(path)
        return path

    split = print_tokens("split", 112)
    joined = print_tokens("continuous", 140)
    sample = "inline-pending.docx"
    assert len(inspect(sample, split, "accepted")["pages"]) == 6
    assert len(inspect(sample, joined, "rejected")["pages"]) == 5
    for pdf, target in ((joined, "accepted"), (print_tokens("loss", 140, "M137"), "rejected")):
        try:
            inspect(sample, pdf, target)
        except AssertionError:
            continue
        raise AssertionError((pdf, target))
    print("Verified inline break decisions, lost page boundary and missing body text")


def check(folder, local, fault):
    source = folder/"sample.docx"
    source.write_bytes(b"sample")
    record = folder/"writer-fonts.json"
    record.write_text('{"result":"passed"}', encoding="utf8")
    doc = Mock()
    doc.Footnotes.Count = int(fault == "notes")
    doc.Endnotes.Count = 0
    if fault == "notes":
        doc.Footnotes.getByIndex.side_effect = RuntimeError(fault)
    load = Mock(return_value=doc)
    blocks = doc.Text.createEnumeration.return_value
    blocks.hasMoreElements.side_effect = [True, False]
    paragraph = Mock(WritingMode=1, ParaAdjust=5, ParaLeftMargin=1270,
                     ParaRightMargin=423, ParaFirstLineIndent=635)
    blocks.nextElement.return_value = paragraph
    runs = paragraph.createEnumeration.return_value
    runs.hasMoreElements.side_effect = [True, False]
    runs.nextElement.return_value = Mock(String="A", CharFontName="Arial", CharFontNameAsian="SimSun",
                                        CharFontNameComplex="Arial", CharHeight=12,
                                        CharHeightAsian=12, CharHeightComplex=16)
    doc.storeToURL.side_effect = lambda *_: (local/"sample.pdf").write_bytes(b"PDF")
    if fault=="paragraph":
        type(paragraph).WritingMode = PropertyMock(side_effect=RuntimeError(fault))
    if fault=="open":
        load.side_effect = RuntimeError(fault)
    if fault=="portion":
        runs.nextElement.side_effect = RuntimeError(fault)
    if fault in ("portion","close"):
        doc.close.side_effect = RuntimeError("close")
    if fault=="print":
        doc.storeToURL.side_effect = RuntimeError(fault)
    try:
        observe(folder, local, load, lambda *a:a, "test")
    except RuntimeError as exc:
        assert str(exc)==fault
    else:
        assert not fault
    if fault=="open":
        doc.close.assert_not_called()
    else:
        doc.close.assert_called_once_with(True)
    data = json.loads(record.read_bytes())
    packages = {"sample":source.read_bytes()}
    if not fault:
        trace = folder/"uno-fonts.jsonl"
        bridge = folder/"uno-fonts.bridge.json"
        events = [dict(stage=stage, sample="fonts", launcher=123, observed_ns=i, elapsed_ms=i, status=0)
                  for i,stage in enumerate(("connected","shutdown","accepted","reaped"), 1)]
        closed = dict(sample="fonts", pid=data["pid"], disposed_ns=3)
        receipt = folder/"uno-fonts.exit.json"
        def evidence(rows, close, *, bind=True):
            trace.write_text("".join(json.dumps(row)+"\n" for row in rows), encoding="utf8")
            bridge.write_text(json.dumps(close), encoding="utf8")
            if bind:
                receipt.write_text(json.dumps({p.name:digest(p) for p in (record, trace, bridge)}), encoding="utf8")

        def rejected(reason):
            try:
                readback(folder, packages, "fonts", None, None)
            except ValueError as exc:
                assert reason in str(exc), str(exc)
            else:
                raise AssertionError("Replayed unverified Writer shutdown")

        evidence(events, closed, bind=False)
        rejected("exit receipt")
        for rows, close, reason in (
            (events[:-1], closed, "shutdown evidence"),
            (events, dict(closed, disposed_ns=1), "bridge disposal"),
            (events, dict(closed, pid=-1), "bridge disposal"),
            ([*events[:-1],dict(events[-1],status=1)], closed, "process shutdown"),
        ):
            evidence(rows, close)
            rejected(reason)
        evidence(events, closed)
        assert readback(folder, packages, "fonts", None, None)==data
        evidence(events, dict(closed, disposed_ns=4), bind=False)
        rejected("exit receipt")
        child = dict(pid=456, name="soffice.bin", code=0, signalled=True)
        tracked = [dict(row, members=[123, 456], code=259,
                        children=[dict(child, code=259, signalled=False)]) for row in events[:-1]]
        last = dict(events[-1], members=[], code=0, children=[child])
        evidence([*tracked, last], closed)
        assert readback(folder, packages, "fonts", None, None) == data
        for final, reason in (
            (events[-1], "process tracking"),
            (dict(last, code=259), "process shutdown"),
            (dict(last, children=[]), "tracked fonts process"),
            (dict(last, children=[dict(child, name="helper.exe")]), "tracked fonts process"),
            (dict(last, children=[dict(child, code=1)]), "application exit"),
        ):
            evidence([*tracked, final], closed)
            rejected(reason)
        assert data["cases"]["sample"]["paragraphs"][0][0]["latin"]=="Arial"
        assert data["cases"]["sample"]["layout"] == [dict(mode=1,align=5,left=1270,right=423,first=635)]
        return
    pos = data["position"]
    assert data["result"]=="failed" and not data["cases"]
    assert pos["file"]==source.name and pos["stage"]==fault and pos["sha256"]==digest(source)
    assert data["error"].rstrip().endswith("RuntimeError: "+fault)
    if fault=="notes":
        assert pos["location"] == dict(story="Footnotes", index=1, operation="lookup")
    if fault=="paragraph":
        assert pos["location"]==dict(paragraph=1)
        paragraph.createEnumeration.assert_not_called()
    if fault=="portion":
        assert pos["location"]==dict(paragraph=1, portion=1)
        assert data["cleanup_error"].rstrip().endswith("RuntimeError: close")
    try:
        readback(folder, packages, "fonts", None, None)
    except AssertionError as error:
        assert error.args[0][1]==pos
    else:
        raise AssertionError("Accepted a failed Writer run")


def check_review_failure(folder, stage):
    from writer_downloads import ObservedDocument
    source = folder/"sample.docx"
    output = folder/"boundaries-evidence.json"
    doc = Mock()
    doc.close.side_effect = RuntimeError("release")
    load = Mock(return_value=doc)
    if stage == "open":
        load.side_effect = RuntimeError("open")
    try:
        with ObservedDocument(output, source, load, family="edges", action="Accept") as (_, step):
            if stage != "close":
                step(stage, target="lo-edges-source-Accept.docx")
                raise RuntimeError(stage)
    except RuntimeError as exc:
        assert str(exc) == ("release" if stage == "close" else stage)
    else:
        raise AssertionError("Expected a review failure")
    evidence = json.loads(output.read_bytes())
    assert evidence["result"] == "failed"
    pos = evidence["position"]
    assert pos["file"] == source.name and pos["sha256"] == digest(source)
    assert (pos["family"], pos["action"], pos["stage"]) == ("edges", "Accept", stage)
    if stage == "open":
        doc.close.assert_not_called()
    else:
        doc.close.assert_called_once_with(True)
    if stage == "save":
        assert pos["location"] == dict(target="lo-edges-source-Accept.docx")
        assert evidence["error"].rstrip().endswith("RuntimeError: save")
        assert evidence["cleanup_error"].rstrip().endswith("RuntimeError: release")
    else:
        assert "cleanup_error" not in evidence and not pos["location"]


def check_nested_failure(folder, local):
    from writer_downloads import observe_downloads
    doc = Mock()
    doc.Footnotes.Count = 0
    doc.Endnotes.Count = doc.TextTables.Count = 1
    note = doc.Endnotes.getByIndex.return_value
    note.createEnumeration.return_value.hasMoreElements.return_value = False
    table = doc.TextTables.getByIndex.return_value
    table.getCellNames.return_value = ["B3"]
    blocks = table.getCellByName.return_value.createEnumeration.return_value
    blocks.hasMoreElements.side_effect = [True, True]
    first, nested = Mock(String="Header"), Mock()
    first.supportsService.return_value = False
    blocks.nextElement.side_effect = [first, nested]
    nested.getCellNames.return_value = ["A2"]
    nested.getCellByName.side_effect = RuntimeError("missing cell")
    record = folder/"writer-breaks.json"
    def close(_):
        first = json.loads(record.read_bytes())
        assert first["result"] == "failed" and "missing cell" in first["error"]
        raise RuntimeError("close")
    doc.close.side_effect = close
    try:
        observe_downloads(folder, local, lambda _:doc, None, "test", "breaks", __file__, lambda *_:{})
    except RuntimeError as exc:
        assert str(exc) == "missing cell"
    else:
        raise AssertionError("Missing nested cell did not stop readback")
    doc.storeToURL.assert_not_called()
    doc.close.assert_called_once_with(True)
    data = json.loads(record.read_bytes())
    assert data["result"] == "failed" and data["position"]["stage"] == "notes"
    assert data["position"]["location"] == dict(story="TextTables", index=1, path=["B3", 2, "A2"], operation="cell")
    assert data["error"].rstrip().endswith("RuntimeError: missing cell")
    assert data["cleanup_error"].rstrip().endswith("RuntimeError: close")


def check_covered_rows():
    from lxml import etree as ET
    from parallel_readback import TABLE, STYLE, docx_geometry, odt_geometry, read_note_parts
    from writer_pagination import parallel_source

    document, _, _ = read_note_parts(parallel_source("parallel-covered"),3)
    src = docx_geometry(document)
    assert src == dict(merges=[[0,0,0,2,3],[1,0,0,1,2]],
                       covered=[[0,0,1],[0,1,0],[0,1,1],[0,2,0],[0,2,1],[1,1,0]],
                       exact_twips=[[0,1,240],[0,2,160],[1,1,480]],minimum_twips=[],writing=[])
    xml = f'''<root xmlns:t="{TABLE[1:-1]}" xmlns:s="{STYLE[1:-1]}">
      <s:style s:name="a"><s:table-row-properties s:row-height="0.423cm"/></s:style>
      <s:style s:name="b"><s:table-row-properties s:row-height="8pt"/></s:style>
      <s:style s:name="c"><s:table-row-properties s:row-height="0.847cm"/></s:style>
      <t:table>
        <t:table-header-rows><t:table-row>
          <t:table-cell t:number-columns-spanned="2" t:number-rows-spanned="3"/><t:covered-table-cell/>
        </t:table-row></t:table-header-rows>
        <t:table-row t:style-name="a"><t:covered-table-cell t:number-columns-repeated="2"/></t:table-row>
        <t:table-row t:style-name="b"><t:covered-table-cell/><t:covered-table-cell/></t:table-row>
        <t:table-row><t:table-cell><t:table>
          <t:table-row><t:table-cell t:number-rows-spanned="2"/></t:table-row>
          <t:table-row t:style-name="c"><t:covered-table-cell/></t:table-row>
        </t:table></t:table-cell></t:table-row>
      </t:table>
    </root>'''
    assert odt_geometry(ET.fromstring(xml)) == src
    doc, _, _ = read_note_parts(parallel_source("parallel-minimum-vertical-reverse"),3)
    expected = docx_geometry(doc)
    assert expected["minimum_twips"] == [[0,1,2240]] and expected["exact_twips"] == [[0,2,720]]
    assert expected["writing"] == [[0,1,2,"bt-lr"],[0,2,2,"bt-lr"]]
    sample = f'''<root xmlns:t="{TABLE[1:-1]}" xmlns:s="{STYLE[1:-1]}" xmlns:lo="urn:test">
      <s:style s:name="m"><s:table-row-properties s:min-row-height="3.951cm"/></s:style>
      <s:style s:name="v"><s:table-cell-properties lo:writing-mode="bt-lr"/></s:style>
      <t:table>
        <t:table-row/>
        <t:table-row t:style-name="m"><t:table-cell/><t:table-cell/><t:table-cell t:style-name="v"/></t:table-row>
        <t:table-row><t:table-cell/><t:covered-table-cell/><t:table-cell t:style-name="v"/></t:table-row>
      </t:table>
    </root>'''
    observed = odt_geometry(ET.fromstring(sample))
    assert observed["minimum_twips"] == expected["minimum_twips"]
    assert observed["writing"] == expected["writing"]
    assert odt_geometry(ET.fromstring(sample.replace("bt-lr","tb-rl")))["writing"] != expected["writing"]
    assert not odt_geometry(ET.fromstring(sample.replace("min-row-height","row-height")))["minimum_twips"]
    for old,new,key in [('spanned="3"','spanned="2"',"merges"),
                        ('repeated="2"','repeated="1"',"covered"),
                        ("8pt","9pt","exact_twips")]:
        observed = odt_geometry(ET.fromstring(xml.replace(old,new)))
        assert [k for k in src if src[k]!=observed[k]] == [key]


def check_float_readback(folder):
    from zipfile import ZipFile
    from body_note_readback import inspect_odt

    # The style prefix is arbitrary. Follow the frame's style name even
    # when the style declarations are in reverse drawing order.
    rows = "".join(f"Row{i:02}" for i in range(36))
    xml = f"""<root xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
                  xmlns:s="urn:oasis:names:tc:opendocument:xmlns:style:1.0">
      <s:style s:name="page"><s:graphic-properties s:wrap="run-through"
        s:horizontal-rel="page-start-margin" s:vertical-rel="page"/></s:style>
      <s:style s:name="cell"><s:graphic-properties s:wrap="run-through"/></s:style>
      <body>{rows}<d:frame d:style-name="cell"/><d:frame d:style-name="page"/>
        <note-body>Para000</note-body><note-body>Wrap000</note-body><note-body>ShortNote</note-body>
      </body></root>"""
    path = folder/"float.odt"
    for old, new, expected in [
        ("", "", []),
        ("Row13", "", ["rows"]),
        ('vertical-rel="page"', 'vertical-rel="page-content"', ["picture_origin"]),
        ("run-through", "right", ["picture_wrap"]),
        ('<d:frame d:style-name="cell"/>', "", ["picture_count"]),
        ("Para000</note-body><note-body>Wrap000", "Wrap000</note-body><note-body>Para000", ["note_order"]),
    ]:
        with ZipFile(path,"w") as package:
            package.writestr("content.xml",xml.replace(old,new))
        assert inspect_odt(path,"ledger-float")["differences"] == expected


def check_column_readback(folder):
    from zipfile import ZipFile
    from body_note_readback import inspect_odt

    def run(label):
        keys = {"FirstAnchor":"Para000","SecondAnchor":"Wrap000","LastAnchor":"ShortNote"}
        note = f"<note><note-body><p>{keys[label]}</p></note-body></note>" if label in keys else ""
        return f"<p>{label}{note}</p>"

    body = "".join(run(label) for label in (
        *(f"Before{i:02}" for i in range(8,32)), "FirstAnchor",
        *(f"Middle{i:02}" for i in range(8)), *(f"Across{i:02}" for i in range(6)),
        "SecondAnchor", *(f"After{i:02}" for i in range(8)), "LastAnchor", "Closing"))
    xml = f"""<root xmlns:s="urn:oasis:names:tc:opendocument:xmlns:style:1.0">
      <columns><column s:rel-width="14*"/><column s:rel-width="22*"/></columns>
      <body>{body}</body></root>"""
    path = folder/"columns.odt"
    for old,new,expected in [
        ("", "", []),
        ("22*", "14*", ["columns"]),
        ("<p>After00</p>", "", ["body_lines"]),
        ("<p>Middle07</p>", "<p>Middle06</p>", ["body_lines"]),
        (run("SecondAnchor")+run("After00"),
         "<p>SecondAnchor</p>"+run("SecondAnchor").replace("SecondAnchor","After00"), ["references"]),
        ("Para000", "Wrap000", ["note_order"]),
    ]:
        assert old in xml
        with ZipFile(path,"w") as package:
            package.writestr("content.xml",xml.replace(old,new))
        result = inspect_odt(path,"column-note-unequal",8)
        assert result["differences"] == expected, (old,result["differences"])

    # An unhandled field may keep its stale text or lose it on a second save.
    # Detect the field code in both cases, independently of the PAGE/NUMPAGES tags.
    mark = ('<fieldmark-start s:type="vnd.oasis.opendocument.field.UNHANDLED">'
            '<param s:value="SECTIONPAGES"/></fieldmark-start>')
    joined = xml.replace("22*", "14*")
    for label in ("Middle07","Across00","Closing"):
        joined = joined.replace(run(label),
            f"<p>{label}/<page-number>1</page-number>/{mark}999/<page-count>2</page-count></p>")
    for old,new in [("999",""), ("<page-number>1</page-number>","1"), ("<page-count>2</page-count>","2")]:
        with ZipFile(path,"w") as package:
            package.writestr("content.xml",joined.replace(old,new,1))
        result = inspect_odt(path,"column-note-next",8)
        expected = [] if old=="999" else ["counter_fields"]
        assert result["differences"] == [*expected, "unsupported_section_pages"]
        for label, value in (("Middle07","" if old=="999" else "999"),("Across00","999"),("Closing","999")):
            assert result["counters"][label]["unsupported"] == ["SECTIONPAGES"]
            assert result["counters"][label]["values"] == ["1",value,"2"]


def check_long_body_readback(folder):
    from zipfile import ZipFile
    from body_note_readback import inspect_odt

    ns = "urn:oasis:names:tc:opendocument:xmlns:text:1.0"
    settings = (f'<styles xmlns:t="{ns}"><t:notes-configuration t:note-class="footnote" '
                't:start-numbering-at="page" t:start-value="4"/></styles>')
    lines = [f"Line{i:03}" for i in range(70)]
    for note, index in enumerate((15,16,40,61),1):
        lines[index] += (f'<t:span><t:note><t:note-citation>5</t:note-citation>'
                         f'<t:note-body><t:p>Body{note:02}</t:p></t:note-body></t:note></t:span>')
    story = '<t:line-break/>'.join(lines)
    xml = f'<root xmlns:t="{ns}"><body><t:p>{story}</t:p><t:p>Closing</t:p></body></root>'
    path = folder/"long-body.odt"
    for old,new,errors in [
        ("","",[]),
        ("Line069","Line068",["body_lines"]),
        ("Body03","Body02",["note_text"]),
        ('start-value="4"','start-value="0"',["numbering_settings"]),
        ("<t:line-break/>","",["paragraphs"]),
        ("Line011<t:line-break/>Line012","Line011Line012<t:line-break/>",["paragraphs"]),
        (lines[14]+"<t:line-break/>"+lines[15],
         lines[14]+lines[15][7:]+"<t:line-break/>Line015",["references"]),
    ]:
        with ZipFile(path,"w") as package:
            package.writestr("content.xml",xml.replace(old,new,1))
            package.writestr("styles.xml",settings.replace(old,new,1))
        result = inspect_odt(path,"long-body-lines",6)
        assert result["citations"] == ["5"]*4 and result["differences"] == errors, (old,result)


def check_print_passes(folder):
    from print_probes import evidence
    root = folder/"print-counts"
    root.mkdir()
    (root/"sample.docx").touch()
    def event(phase, status="exited", extra=""):
        return f'print_probe{{fixture="sample" phase="{phase}"}}: pdf_renderer: PDF browser {status} prepare_ms=0 {extra}'
    def finished(phase):
        return f'print_probe{{fixture="sample" phase="{phase}"}}: PDF render finished elapsed_ms=1234'
    def counts(*lines):
        (root/"syntra.log").write_text("\n".join((*lines, "test print_docx_probes ... ok")), encoding="utf8")
        return evidence(root)
    first = event("original")
    done = (finished("original"),finished("reopened"))
    saved = event("reopened")
    stop = event("original","stopped","restart=true")
    for row in (counts(stop, first, saved, *done), counts(first, saved, *done, stop)):
        assert row["elapsed_ms"]["sample"] == {"original":1234,"reopened":1234}
        assert row["attempts"]["sample"] == {"original":2,"reopened":1}
        assert row["passes"]["sample"] == {"original":1,"reopened":1}
    for lines in ((first,*done), (stop, saved,*done), (first,saved,done[0]), (first,saved,*done,done[1]),
                  (first, saved, event("original","stopped","restart=false"),*done)):
        try:
            counts(*lines)
        except AssertionError:
            continue
        raise AssertionError("Accepted incomplete browser log")


def check_merged_cells():
    from copy import deepcopy
    from merge_readback import check_cells

    words = [f"X{i:05}" for i in range(129)]
    words[93] += "!"
    refs = []
    for i, index in enumerate((1, 50, 88)):
        refs.append(dict(before=words[index][-1], after="", paragraphs=[f"Note{i}"]))
        words[index] += str(i+1)
    nested = {f"A{i+1}":[words[i]] for i in range(94)}
    outer = {f"B{i+1}":[f"Y{i:02}"] for i in range(95)}
    outer["A1"] = [deepcopy(nested), words[94]]
    body = dict(tree=[["body", " ".join(words[95:])]], changes=[])
    snapshot = dict(before=body, after=deepcopy(body),
                    notes=dict(tables=[nested, outer], footnotes=refs, endnotes=[]))
    for fault in (None, "lost row", "stale edit", "tail", "duplicate", "marker", "note", "body"):
        item = deepcopy(snapshot)
        inner, grid = item["notes"]["tables"]
        if fault == "lost row":
            del inner["A44"]
        elif fault == "stale edit":
            grid["A1"][0]["A94"] = ["X00093"]
        elif fault == "tail":
            grid["A1"].pop()
        elif fault == "duplicate":
            grid["B65"] = grid["B64"]
        elif fault == "marker":
            inner["A51"] = ["X00050"]
        elif fault == "note":
            item["notes"]["footnotes"].reverse()
        elif fault == "body":
            item["after"]["tree"].clear()
        try:
            check_cells(item, True, True, False, ["1", "2", "3"])
        except AssertionError:
            if not fault:
                raise
        else:
            assert not fault, fault


def check_column_table():
    from io import BytesIO
    from zipfile import ZipFile
    from lxml import etree as ET
    from probe_forced_layout import W, check_document, fixture
    from table_pages import replace_part

    cases = {"merged-head": ("duplicate row", "wrong width", "autofit", "missing edit",
                             "disabled header", "broken merge"),
             "span-left": ("new start on page two", "lost shared margins"), "span-right": ("wrong column",),
             "minimum-right": ("forced clipping",), "fixed-left": ("minimum height",), "fixed-right": ("short row",),
             "span-label": ("duplicate label",), "span-short": ("missing continuation",),
             "kept-flow": ("split paragraph", "missing edit"),
             "kept-head": ("disabled keep", "missing inner keep"), "kept-text": ("disabled keep",),
             "deep-head": ("moved tail",), "parallel": ("swapped cells", "lost row", "swallowed tail", "width split")}
    part = "word/document.xml"
    for case, faults in cases.items():
        data = fixture(case)
        check_document(case, data)
        with ZipFile(BytesIO(data)) as source:
            for fault in faults:
                root = ET.fromstring(source.read(part))
                table = root.find(".//"+W+"tbl")
                if fault == "duplicate row":
                    table.findall(W+"tr")[-1].find(".//"+W+"t").text = "X00092"
                elif fault == "wrong width":
                    table.find(".//"+W+"tblW").set(W+"w", "4800")
                elif fault == "autofit":
                    table.find(".//"+W+"tblLayout").set(W+"type", "autofit")
                elif fault == "split paragraph":
                    first = table.find(W+"tr/"+W+"tc/"+W+"p")
                    last = ET.SubElement(first.getparent(), W+"p")
                    last.append(first.findall(W+"r")[-1])
                elif fault in ("disabled keep", "missing inner keep"):
                    path = W+"tr/"+W+"trPr/"+W+"cantSplit"
                    if fault == "disabled keep":
                        table.find(path).set(W+"val", "off")
                    else:
                        keep = table.find(".//"+W+"tbl").find(path)
                        keep.getparent().remove(keep)
                elif fault == "disabled header":
                    table.findall(".//"+W+"tblHeader")[1].set(W+"val", "0")
                elif fault == "broken merge":
                    table.findall(".//"+W+"vMerge")[2].set(W+"val", "restart")
                elif fault in ("minimum height", "short row", "forced clipping"):
                    height = table.findall(W+"tr")[42].find(W+"trPr/"+W+"trHeight")
                    if fault == "short row":
                        height.set(W+"val", "300")
                    else:
                        height.set(W+"hRule", "exact" if fault == "forced clipping" else "atLeast")
                elif fault == "lost shared margins":
                    props = table.find(W+"tblPr")
                    props.remove(props.find(W+"tblCellMar"))
                elif fault == "new start on page two":
                    table.findall(W+"tr")[84].find(".//"+W+"vMerge").set(W+"val", "restart")
                elif fault == "wrong column":
                    first, second = table.findall(W+"tr")[42].findall(W+"tc")
                    props = first.find(W+"tcPr")
                    if props is None:
                        props = ET.SubElement(first, W+"tcPr")
                    props.append(second.find(".//"+W+"vMerge"))
                elif fault == "duplicate label":
                    continuation = table.findall(W+"tr")[42].findall(W+"tc")[1]
                    ET.SubElement(ET.SubElement(continuation.find(W+"p"), W+"r"), W+"t").text = "Y00"
                elif fault == "missing continuation":
                    merge = table.findall(W+"tr")[1].find(".//"+W+"vMerge")
                    merge.getparent().remove(merge)
                elif fault == "moved tail":
                    cell = table.find(W+"tr/"+W+"tc")
                    cell.find(W+"tbl").addprevious(cell.find(W+"p"))
                elif fault == "swapped cells":
                    row = table.find(W+"tr")
                    row.append(row.find(W+"tc"))
                elif fault in ("lost row", "swallowed tail"):
                    cell = table.findall(W+"tr/"+W+"tc")[1]
                    short = cell.find(W+"tbl")
                    last = short.findall(W+"tr")[-1]
                    if fault == "lost row":
                        short.remove(last)
                    else:
                        last.find(W+"tc").append(cell.find(W+"p"))
                        cell.append(ET.Element(W+"p"))
                elif fault == "width split":
                    for col in table.find(W+"tblGrid"):
                        col.set(W+"w", "660")
                try:
                    check_document(case, replace_part(source, part, root), edited=fault=="missing edit")
                except AssertionError:
                    continue
                raise AssertionError("Accepted column table with "+fault)
    return sum(map(len, cases.values()))


@contextmanager
def corrupt_docx(folder, probe, case, fault, part="word/document.xml"):
    from zipfile import ZipFile
    from lxml import etree as ET
    from table_pages import replace_part

    path = folder/(case+".docx")
    path.write_bytes(probe.fixture(case))
    probe.check_package(path)
    with ZipFile(path) as source:
        root = ET.fromstring(source.read(part))
        yield root
        changed = replace_part(source, part, root)
    path.write_bytes(changed)
    try:
        probe.check_package(path)
    except AssertionError:
        return
    raise AssertionError(f"Accepted {probe.__name__} {case} with {fault}")


def check_continuous_inputs(folder):
    import probe_forced_layout as probe
    W = probe.W
    cases = {"flip": ("break", "widths", "separator", "gap", "boundary"),
             "equal-three": ("count", "space", "mode"), "equal-twice": ("turn", "fold"),
             "single-first": ("implicit",), "single-three": ("count", "remove", "rule")}
    for case, fault in ((case, fault) for case, faults in cases.items() for fault in faults):
        with corrupt_docx(folder, probe, case, fault) as root:
            first, last = root.iter(W+"sectPr")
            cols = last.find(W+"cols")
            if fault == "implicit":
                first.append(first.makeelement(W+"cols", {W+"num": "2"}))
            elif fault == "remove":
                last.remove(cols)
            elif fault == "rule":
                cols.set(W+"sep", "1")
            elif fault == "break":
                last.find(W+"type").set(W+"val", "nextColumn")
            elif fault == "widths":
                cols[0].set(W+"w", "1320")
                cols[1].set(W+"w", "2160")
            elif fault == "separator":
                cols.set(W+"sep", "0")
            elif fault == "gap":
                cols[0].set(W+"space", "200")
            elif fault == "count":
                cols.set(W+"num", "2")
            elif fault == "space":
                cols.set(W+"space", "600")
            elif fault == "mode":
                cols.set(W+"equalWidth", "0")
            elif fault == "turn":
                root.findall(".//"+W+"br")[1].set(W+"type", "page")
            elif fault == "fold":
                run = root.findall(".//"+W+"br")[1].getparent()
                paragraph = run.getparent()
                paragraph.getnext().insert(1, run)
                paragraph.getparent().remove(paragraph)
            else:
                paragraph = first.getparent().getparent()
                paragraph.getnext().find(W+"pPr").append(first)


def check_vertical_notes(folder):
    import probe_vertical_notes as probe
    from writer_pagination import W

    for case in probe.CASES:
        path = folder/(case+".docx")
        path.write_bytes(probe.fixture(case))
        probe.check_package(path)
        if case in ("auto","long"):
            continue
        plan = list(probe.sheets(case))
        assert [i for rows,_,_ in plan for i in rows] == list(range(54))
        assert [i for _,_,notes in plan for i in notes] == list(range(len(probe.marks(case))))
    assert list(probe.sheets("blank"))[1][1] == [178]
    assert list(probe.sheets("forced"))[0][0][6] == (244.4,167)
    assert list(probe.sheets("bottom"))[0][0][0] == (38.9,282)
    for case, fault in (("bottom","direction"), ("unequal","ratio"), ("forced","turn"),
                        ("lines","reference"), ("blank","restart"), ("three","gap")):
        with corrupt_docx(folder, probe, case, fault) as root:
            if fault=="direction":
                root.find(".//"+W+"textDirection").set(W+"val","tbRl")
            elif fault=="ratio":
                root.find(".//"+W+"col").set(W+"w","2300")
            elif fault=="turn":
                root.find(".//"+W+"br").set(W+"type","page")
            elif fault=="reference":
                a,b,*_ = root.iter(W+"footnoteReference")
                a.attrib[W+"id"],b.attrib[W+"id"] = b.get(W+"id"),a.get(W+"id")
            elif fault=="restart":
                root.find(".//"+W+"numRestart").set(W+"val","eachSect")
            else:
                root.find(".//"+W+"cols").set(W+"space","160")


def check_wrap_tracks(folder):
    import probe_wrap_tracks as probe
    from writer_pagination import W, WP

    for case in probe.CASES:
        path = folder/(case+".docx")
        path.write_bytes(probe.fixture(case))
        probe.check_package(path)
        assert len(list(probe.positions(case))) >= len(probe.labels(case))
    assert list(probe.positions("hole"))[51] == (202,126)
    assert list(probe.positions("bottom"))[47] == (129,66)
    assert list(probe.positions("span"))[51] == list(probe.positions("unequal"))[50] == (392,39)
    for case, fault in (("inside","binding"), ("outside","offset"), ("slant","edge"),
                        ("hole","side"), ("bottom","gap"), ("span","columns"),
                        ("unequal","ratio"), ("natural","break")):
        with corrupt_docx(folder, probe, case, fault) as root:
            anchor = root.find(".//"+WP+"anchor")
            if fault=="binding":
                anchor.find(WP+"positionH").set("relativeFrom","outsideMargin")
            elif fault=="offset":
                anchor.find(WP+"positionH/"+WP+"posOffset").text = "0"
            elif fault=="edge":
                anchor.find(".//"+WP+"lineTo").set("y","300")
            elif fault=="side":
                anchor.find(WP+"wrapThrough").set("wrapText","right")
            elif fault=="gap":
                anchor.set("distB","0")
            elif fault=="columns":
                root.find(".//"+W+"cols").set(W+"space","200")
            elif fault=="ratio":
                root.find(".//"+W+"col").set(W+"w","5000")
            else:
                root.find(".//"+W+"br").set(W+"type","page")


def check_wrap_collisions(folder):
    import probe_wrap_collisions as probe
    from writer_pagination import A, W, WP

    for case in probe.CASES:
        path = folder/(case+".docx")
        path.write_bytes(probe.fixture(case))
        probe.check_package(path)
        assert sum(map(len, probe.rows(case))) == 72
    assert list(map(len, probe.rows("double")[:6])) == [7]*6
    assert probe.rows("band")[3:6] == [[], [], []]
    assert len(probe.rows("through")[2]) == 7 and len(probe.rows("tight")[2]) == 4

    for case, fault in (("double","baked"), ("permitted","overlap"), ("background","layer"),
                        ("through","polygon"), ("band","crop"), ("sheets","break")):
        with corrupt_docx(folder, probe, case, fault) as root:
            first, second, *_ = root.iter(WP+"anchor")
            if fault == "baked":
                second.find(WP+"positionV/"+WP+"posOffset").text = str(55*12700)
            elif fault == "overlap":
                first.set("allowOverlap", "0")
            elif fault == "layer":
                first.set("behindDoc", "0")
            elif fault == "polygon":
                second.find(".//"+WP+"lineTo").set("y", "3600")
            elif fault == "crop":
                second.find(".//"+A+"srcRect").set("l", "0")
            else:
                br = root.find(".//"+W+"pageBreakBefore")
                br.getparent().remove(br)


def check_continued_columns(folder):
    import probe_column_continuations as probe
    from writer_pagination import W

    for case, groups in probe.CASES.items():
        sections = probe.layout.section_grids(case)
        offset = 0
        for page in groups:
            for track in page:
                section = next(s for s in sections if s["end"] > offset)
                offset += sum(track)
                assert len(track) == len(section["widths"]) and offset <= section["end"]
        assert offset == sections[-1]["end"]
        path = folder/(case+".docx")
        path.write_bytes(probe.fixture(case))
        probe.check_package(path)
    for fault in ("missing", "duplicate", "order", "owner"):
        with corrupt_docx(folder, probe, "flow", fault, "word/notes/footnote-entries.xml") as root:
            first, last = [next(t.getparent().getparent() for t in root.iter(W+"t") if t.text == label)
                           for label in ("N000", "N064")]
            if fault == "missing":
                last.getparent().remove(last)
            elif fault == "duplicate":
                last.find(".//"+W+"t").text = "N063"
            elif fault == "order":
                first.addprevious(last)
            else:
                note = next(t for t in root.iter(W+"t") if t.text == "Note1")
                note.getparent().getparent().addnext(last)


def check_single_band():
    import pymupdf
    import probe_column_lines as lines

    with pymupdf.open() as pdf:
        page = pdf.new_page()
        # The neighbouring two-column sections end at line 10 and resume at 25.
        for top, end in ((36,196), (436,596)):
            page.draw_rect((112,top,112.75,end), color=None, fill=(0,0,0))
        lines.check_rule((194,), page, 25, [], 10)
        page.draw_rect((112,196,112.75,436), color=None, fill=(0,0,0))
        try:
            lines.check_rule((194,), page, 25, [], 10)
        except AssertionError as error:
            assert str(error) == "divider in single column"
        else:
            raise AssertionError("Accepted a divider across a single column")


def check_row_group_inputs(folder):
    from lxml import etree as ET
    import probe_row_groups as probe
    W = probe.W
    for case, fault in (("merge", "column"), ("pair", "keep"), ("free", "height"), ("kept", "anchor"),
                        ("chain", "keepNext"), ("paragraph", "br"), ("paragraph-wrap", "anchor")):
        with corrupt_docx(folder, probe, case, fault) as root:
            rows = root.findall(".//"+W+"tr")
            if fault == "column":
                for row in rows:
                    left, right = row.findall(W+"tc")
                    right.insert(0, left.find(W+"tcPr"))
            elif fault in ("keepNext", "br"):
                prop = rows[0].findall(".//"+W+fault)[5]
                prop.getparent().remove(prop)
            elif fault == "keep":
                rows[1].insert(0, rows[0].find(W+"trPr"))
            elif fault == "height":
                props = ET.Element(W+"trPr")
                rows[0].insert(0, props)
                ET.SubElement(props, W+"trHeight", {W+"hRule":"exact", W+"val":"320"})
            else:
                mark = root.findall(".//"+W+"footnoteReference")[1]
                rows[0].find(".//"+W+"r").append(mark)


def check_large_notes(folder):
    import probe_large_notes as probe
    W = probe.W
    for case, fault in (("boundary", "height"), ("beyond", "last"), ("grid", "moved"), ("continued", "anchor")):
        with corrupt_docx(folder, probe, case, fault) as root:
            if fault == "height":
                root.find(".//"+W+"pgSz").set(W+"h", "31681")
            elif fault == "last":
                root.find(W+"body").remove(root.findall(".//"+W+"p")[-1])
            elif fault == "moved":
                # Move a paragraph across a cell boundary without changing
                # the text order, line count, note references or row count.
                a,b = root.findall(".//"+W+"tc")[-2:]
                a.append(b.find(W+"p"))
            else:
                mark = root.findall(".//"+W+"footnoteReference")[-1]
                root.findall(".//"+W+"p")[6799].find(W+"r").append(mark)


def check_nested_merges(folder):
    from io import BytesIO
    from zipfile import ZipFile
    from xml.etree import ElementTree as ET
    import probe_nested_merges as probe
    W = probe.W
    for case in probe.CASES:
        with ZipFile(BytesIO(probe.fixture(case))) as archive:
            table = ET.fromstring(archive.read("word/document.xml")).find(".//"+W+"tbl")
        words = []
        for para in table.iter(W+"p"):
            word = "".join(n.text if n.tag == W+"t" else "\x02" if n.tag == W+"footnoteReference"
                           else "\x0b" if n.tag == W+"br" else "" for n in para.iter())
            if word:
                words.append(word)
        assert words == probe.word_range(case), case
    for case, fault in (("tall","fill"), ("fit","merge"), ("repeat","header"), ("tight","note"),
                        ("text","paragraph"), ("paragraph","wrap"), ("pair","swap"),
                        ("triple","third"), ("wide","end"), ("owners","transfer")):
        with corrupt_docx(folder, probe, case, fault) as root:
            _, inner = root.iter(W+"tbl")
            rows = inner.findall(W+"tr")
            if fault == "swap":
                rows[0].append(rows[0].find(W+"tc"))
            elif fault == "third":
                cell = rows[0].findall(W+"tc")[2]
                cell.remove(cell.findall(W+"p")[17])
            elif fault == "end":
                parent = inner.getparent()
                parent.remove(parent.find(W+"p"))
            elif fault == "transfer":
                a,b = rows[0].findall(W+"tc")
                a.findall(W+"p")[30].find(W+"r").append(b.find(".//"+W+"footnoteReference"))
            elif fault == "paragraph":
                # Join two paragraphs without changing any text or notes.
                a,b = rows[0].findall(".//"+W+"p")[20:22]
                a.append(b.find(W+"r"))
                b.getparent().remove(b)
            elif fault == "wrap":
                # Keep the count of breaks but change the line they precede.
                br = rows[0].findall(".//"+W+"br")[20]
                rows[0].find(".//"+W+"r").append(br)
            elif fault == "fill":
                fill = rows[16].find(".//"+W+"shd")
                fill.getparent().remove(fill)
            elif fault == "merge":
                rows[4].find(".//"+W+"vMerge").set(W+"val", "restart")
            elif fault == "header":
                rows[0].remove(rows[0].find(W+"trPr"))
            else:
                mark = rows[-1].find(".//"+W+"footnoteReference")
                rows[-2].find(".//"+W+"r").append(mark)


def check_pagination_inputs(folder):
    manifest = folder / "pagination.json"
    cases = Path(__file__).with_name("writer-pagination.json")
    hashes = {cases.name: digest(cases)}
    for stem in json.loads(cases.read_bytes()):
        doc = folder / (stem + ".docx")
        doc.write_bytes(stem.encode())
        hashes[doc.name] = digest(doc)

    def reject(expected):
        try:
            require_writer_inputs(folder)
        except ValueError as error:
            assert expected in str(error), error
        else:
            raise AssertionError("Accepted incomplete pagination inputs")

    reject("--phase files")
    manifest.write_text('{"result":"incomplete"}', encoding="utf8")
    reject("--phase files")
    manifest.write_text(json.dumps({"sha256": hashes}), encoding="utf8")
    require_writer_inputs(folder)
    moved = folder / "moved-notes.docx"
    moved.write_bytes((folder / "page-notes.docx").read_bytes())
    reject(moved.name)
    moved.unlink()
    reject(moved.name)


def check_first_difference(folder):
    from copy import deepcopy
    from writer_downloads import ObservedDocument
    from writer_review import compare
    expected = dict(tree=[["body", "A"], ["B1", "South"]], comments={"Span": ["Alex", "South"]},
                    changes=[["Insert", "Blair", "!", [2025, 3, 4, 5, 6, 7]]])
    source = folder/"sample.docx"
    output = folder/"comparison.json"
    for path, field, wrong in [
        (["tree", 1, 1], "text", "North"), (["changes", 0, 1], "author", "Alex"),
        (["changes", 0, 3, 4], "date", 5), (["comments", "Span", 1], "anchor", "North"),
        (["changes", 0], None, None), (["comments", "Span"], None, None),
    ]:
        actual = deepcopy(expected)
        row = actual
        for index in path[:-1]:
            row = row[index]
        if wrong is None:
            original = row.pop(path[-1])
        else:
            original = row[path[-1]]
            row[path[-1]] = wrong
        doc = Mock()
        doc.close.side_effect = RuntimeError("close after mismatch")
        try:
            with ObservedDocument(output, source, lambda _:doc, action="Accept") as (_, step):
                compare(expected, actual, file=source.name, action="Accept", stage="repeat-open", step=step)
        except AssertionError as error:
            detail = error.args[0]
            assert detail["expected"] == original and detail["path"] == path
            assert detail["actual"] == (wrong if wrong is not None else {"missing": True})
            assert detail.get("field") == field
            if path[0] == "tree":
                assert detail["block"] == "B1"
        else:
            raise AssertionError(f"Accepted a difference at {path}")
        evidence = json.loads(output.read_bytes())
        assert evidence["result"] == "failed" and "close after mismatch" in evidence["cleanup_error"]
        assert evidence["position"]["location"]["path"] == path
        assert evidence["position"]["stage"] == "repeat-open"


def check_saved_review(source):
    """Change only one UNO leaf. Leave real checked DOCX files and reports intact."""
    sys.path.insert(0, str(SCRIPTS.parents[1]/"crates/export/tests"))
    from writer_cases import verify_file, verify_observations
    from boundary_cases import verify
    read = Path.read_bytes
    with TemporaryDirectory() as target:
        scratch = Path(target)
        for family, case, action, change, field, file in [
            ("writer", ["mixed"], "Individual", ["changes", 1, 1], "author", "lo-mixed-Individual.docx"),
            ("writer", ["saved"], "Accept", ["tree", 2, 1], "text", "lo-saved-Accept.docx"),
            ("boundaries", ["boundaries", "source"], "Reject", ["comments", "Across cells", 1],
             "anchor", "lo-boundaries-source-Reject.docx"),
        ]:
            report = source/f"{family}-evidence.json"
            data = json.loads(read(report))
            node = data["cases"]
            for key in case:
                node = node[key]
            node = node["outcomes"][action]
            for key in change[:-1]:
                node = node[key]
            expected = node[change[-1]]
            node[change[-1]] = "wrong"
            validate = verify_observations if family == "writer" else verify
            with patch.object(Path, "read_bytes", lambda p: json.dumps(data).encode() if p == report else read(p)):
                try:
                    verify_file(scratch, family, lambda _: validate(source))
                except AssertionError:
                    pass
                else:
                    raise AssertionError(f"Accepted altered {family} {field}")
            failure = json.loads((scratch/f"{family}-comparison.json").read_bytes())
            detail = failure["difference"]
            assert failure["result"] == "failed" and detail["file"] == file
            assert detail["action"] == action and detail["stage"] == "reopen"
            assert detail["path"] == change and detail["field"] == field
            assert detail["expected"] == expected and detail["actual"] == "wrong"
    print("Verified first differences in three real Writer readbacks")


def check_trace_cleanup(local):
    import runpy
    trace = runpy.run_path(str(SCRIPTS/"trace-table-print.py"))["trace"]
    source = local/"print-source.docx"
    source.write_bytes(b"sample")
    doc = Mock()

    def verify(*args, observe):
        observe(lambda *a, **kw: doc, Mock(), None, "test")

    cleanup = RuntimeError("close failed")
    doc.close.side_effect = cleanup
    for index, first in enumerate((RuntimeError("print failed"), None)):
        folder = local/f"trace-{index}"
        doc.storeToURL.side_effect = first
        if first is None:
            doc.storeToURL.side_effect = lambda *_: (folder/"print-source.pdf").write_bytes(b"output")
        with patch.object(runpy, "run_path", return_value={"verify":verify}):
            try:
                trace("soffice", folder, [source], paginate=False)
            except RuntimeError as exc:
                assert exc is (first or cleanup)
            else:
                raise AssertionError("Lost print or cleanup error")
        result = json.loads((folder/"steps.json").read_bytes())
        assert result["result"] == "incomplete"
        assert [e["stage"] for e in result["events"][-3:]] == [
            "failed" if first else "written", "close", "close_failed"]


def check_print_comparison(local):
    import pymupdf
    from print_probes import compare_prints

    def make(name, *, text="Row04", x=36, fill=False, longer=False):
        path = local/(name+".pdf")
        with pymupdf.open() as pdf:
            page = pdf.new_page()
            if fill:
                page.draw_rect((16, 16, 24, 24), fill=(0, 0, 1))
            page.insert_text((x, 50), text)
            if longer:
                pdf.new_page()
            pdf.save(path)
        return path

    ref = make("reference")
    assert compare_prints(ref, make("same"))["changes"] == {}
    assert compare_prints(ref, make("moved", x=40))["changes"] == dict(glyphs=[1], pixels=[1])
    assert compare_prints(ref, make("background", fill=True))["changes"] == dict(pixels=[1])
    assert compare_prints(ref, make("wrong", text="Row05"))["changes"] == dict(words=[1], glyphs=[1], pixels=[1])
    assert compare_prints(ref, make("longer", longer=True))["changes"] == dict(pages=[2])


def check_locale_archive(local):
    import note_locales
    import pymupdf

    from browser_inputs import body
    name = "citations-faroese.docx"
    for count in (0, 2):
        try:
            body([{"name": name, "body": ""}] * count, name)
        except ValueError as error:
            assert name in str(error) and str(count) in str(error)
        else:
            raise AssertionError(f"accepted {count} copies of {name}")

    # Stand in for Playwright and soffice only. Exercise the actual PDF parser,
    # six-marker comparison, persisted observations and independent replay.
    report = local / "report.json"
    report.write_bytes(b"{}")
    archive = local / "locales"

    def downloads(source, root, verify):
        docs = {root / f"{engine}-citations-portuguese.docx": "portuguese"
                for engine in ("chromium", "firefox")}
        if not verify:
            for path in docs:
                path.write_bytes(b"document")
        return docs

    def convert(soffice, output, docs, locale):
        output.mkdir()
        for path in docs:
            first = "Quarto" if locale == "pt-PT" else "Fourth"
            # Both downloads diverge from the expected locale. Only one
            # disagrees with its own first note and with the other browser.
            body = first if path.name.startswith("firefox") else "Quarto"
            with pymupdf.open() as pdf:
                pdf.new_page().insert_text((20, 20), (
                    f"Heading EditHere! {first} After Cell Dezasseis Middle Quinto Tail Closing\n"
                    f"Dezasseis LastNote {body} FirstNote Quinto SecondNote"
                ), fontsize=10)
                pdf.save(output / path.with_suffix(".pdf").name)

    def sdk(dotnet, folder, paths):
        return [dict(name=p.name, sha256=digest(p), sdk="3.5.1.0", strict=False,
                     checks={key: [] for key in note_locales.schema.TARGETS}) for p in paths]

    args = ["note_locales.py", "soffice", str(report), str(archive), "--locales", "pt-PT", "en-US"]
    with patch.object(note_locales, "downloads", downloads), patch.object(sys, "argv", args):
        with patch.object(note_locales.schema, "sdk", sdk), \
             patch.object(note_locales, "convert_group", convert), \
             patch("subprocess.check_output", return_value=b"LibreOffice test"):
            note_locales.main()
        log = archive / "observations.jsonl"
        good, same, different, consistent = map(json.loads, log.read_bytes().splitlines())
        assert good["result"] == same["result"] == "matched"
        assert different["result"] == consistent["result"] == "diverged"
        assert different["references"][0] == "Fourth" and different["bodies"][0] == "Quarto"
        assert note_locales.compare_labels([("portuguese", row) for row in (good, same)]) == dict(
            reference_body={}, between_browsers={})
        assert note_locales.compare_labels([("portuguese", row) for row in (different, consistent)]) == dict(
            reference_body={different["file"]: [1]}, between_browsers={"portuguese": [1]})
        from copy import deepcopy
        baseline = note_locales.check_archive(archive, report, ["pt-PT", "en-US"])
        current = deepcopy(baseline)
        current["version"] = "LibreOffice next"
        comparison = note_locales.compare_versions(baseline, current)
        assert comparison["baseline_diverged"] == 2 and comparison["changed"] == []
        slot = "en-US", different["file"]
        current["rows"][slot]["bodies"] = tuple(consistent["bodies"])
        # Both runs still diverge from the expected locale.
        assert note_locales.compare_versions(baseline, current)["changed"] == [slot]
        for fault in ("version", "locales", "extra", "missing", "changed input"):
            altered = deepcopy(current)
            if fault == "version":
                altered["version"] = baseline["version"]
            elif fault == "locales":
                altered["locales"] = ["pt-PT"]
            elif fault == "extra":
                altered["rows"]["en-US", "extra.docx"] = altered["rows"][slot]
            elif fault == "missing":
                del altered["rows"][slot]
            else:
                altered["rows"][slot]["input_sha256"] = "other"
            try:
                note_locales.compare_versions(baseline, altered)
            except AssertionError:
                continue
            raise AssertionError("accepted invalid reader comparison: " + fault)
        sample = good["file"]
        pdf = Path(sample).with_suffix(".pdf")
        args.append("--verify")
        note_locales.main()
        schema = archive / "schema.json"
        bad = json.loads(schema.read_bytes())
        bad[0]["checks"]["Office2016"].append({"id": "Sch_AttributeValueDataTypeDetailed"})
        for path, data in (
            (schema, json.dumps(bad).encode()),
            (log, log.read_bytes().replace(b"diverged", b"matched")),
            (archive / "pt-PT" / pdf, (archive / "en-US" / pdf).read_bytes()),
            (archive / sample, b"other"),
            (report, b"other report"),
            (archive / "manifest.json", b'{"version":"LibreOffice test"}'),
        ):
            original = path.read_bytes()
            path.write_bytes(data)
            try:
                note_locales.main()
            except AssertionError:
                pass
            else:
                raise AssertionError(f"accepted altered {path}")
            finally:
                path.write_bytes(original)
    print("Verified six note positions, five invalid comparisons and six locale archive corruptions")


def check_note_labels():
    sys.path.insert(0, str(SCRIPTS.parents[1]/"crates/export/tests"))
    from writer_citations import MARKERS, check_markers, marker_text

    labels = MARKERS["vietnamese"]
    sample = ("EditHere! 첫째 After Cell Hai mươi tư Middle Thứ nhì Tail\n"
              "Hai mươi tư LastNote 첫째 FirstNote Thứ nhì SecondNote")
    check_markers(sample, labels)
    for before, after in [("mươi tư", "mươitư"), ("Thứ nhì", "Thứnhì"), ("Thứ nhì", "Thứ hai"),
                          ("첫째", "1"), ("Hai mươi tư", "Hai mươi bốn")]:
        try:
            check_markers(sample.replace(before, after, 1), labels)
        except AssertionError:
            continue
        raise AssertionError((before, after))
    from browser_inputs import CITATION_VARIANTS
    assert set(CITATION_VARIANTS) == set(MARKERS)
    for case, before, after in (("serbian","Други","Drugi"), ("swedish","2:a","2:e"),
                                ("azerbaijani","2'inci","2inci"), ("hindi","65,535","65535"),
                                ("albanian","I njëzetenjëtë","I njëzet e parë"),
                                ("icelandic","Tvö hundruð og sjö","Tvö hundrað og sjó"),
                                ("icelandic","Tuttugasti og fyrsti","Tuttugu og fyrsti"),
                                ("sami","duháhat","duhát"),
                                ("sami","vuosttaš","okta"),
                                ("irish","tríocha is aonú","aonú is tríocha"),
                                ("irish","t-aonú","chéad"),
                                ("irish","Twentieth","Twen tieth"),
                                ("welsh","1,023ydd","1,023."),
                                ("welsh","Dau ddeg unfed","Dau deg cyntaf"),
                                ("faroese","Einogtjúgundi","Ein og tjúgundi"),
                                ("faroese","Hundrandi og annar","Hundrað og annar"),
                                ("bosnian","Dvije hiljade","Dve hiljada"),
                                ("bosnian-cyrillic","Двјестоти","Dvjestoti"),
                                ("czech","Pátý","5"), ("bengali","২য়","2nd"),
                                ("georgian","მეათე","მეოცე"),
                                ("latvian","Divsimt trešais","Divsimttrīs"),
                                ("nynorsk","To tusen og andre","To tusen andre"),
                                ("estonian","Kahekümne kolmas","Kahekümnekolmas"),
                                ("armenian","Իններորդ","Ինըերորդ"),
                                ("persian","سی\u200cام","سیام")):
        labels = MARKERS[case]
        first,end,second = labels
        sample = (f"EditHere! {first} After Cell {end} Middle {second} Tail\n"
                  f"{end} LastNote {first} FirstNote {second} SecondNote")
        check_markers(sample,labels)
        try:
            check_markers(sample.replace(before,after,1),labels)
        except AssertionError:
            continue
        raise AssertionError((case,before,after))
    # PDF paint order can put the Persian reference after its Latin suffix.
    # Keep the marker whole and place it between its actual neighbours.
    runs = [dict(page=1, bbox=(x, y), text=text) for x,y,text in [
        (72, 84, "EditHere!"), (128, 84, "After"), (118, 83, "دوم"),
        (77, 96, "Cell"), (112, 96, "Middle"), (156, 96, "Tail"),
        (96, 95, "سی\u200cام"), (144, 95, "سوم"),
        (72, 141, "سی\u200cام"), (90, 153, "LastNote"),
        (73, 725, "دوم"), (86, 737, "FirstNote"),
        (73, 756, "سوم"), (88, 755, "SecondNote")]]
    labels = MARKERS["persian"]
    check_markers(marker_text(runs), labels)
    for change in (dict(text="ام\u200cسی"), dict(bbox=(155,95)), dict(page=2)):
        changed = [*runs]
        changed[6] = dict(runs[6], **change)
        try:
            check_markers(marker_text(changed), labels)
        except AssertionError:
            continue
        raise AssertionError(change)
    # These Georgian and soft-hyphen spans have different font ascents
    # but the same origin. A missing or displaced marker is still an error.
    georgian = [dict(page=1, bbox=(x, y), text=text) for x,y,text in [
        (96, 93.6, "Ოცდა"), (123, 95.2, "\u00ad"), (123, 93.6, "მეათე")]]
    expected = MARKERS["georgian"][1]
    assert marker_text(georgian) == expected
    first, hyphen, last = georgian
    for broken in ([first,last], [first,last,hyphen], [first,dict(hyphen,bbox=(124,95.2)),last]):
        assert marker_text(broken) != expected
    print("Verified mixed-language note markers and 23 incorrect labels or positions")


if __name__=="__main__":
    if len(sys.argv) > 1:
        check_saved_review(Path(sys.argv[1]))
    with TemporaryDirectory() as name:
        folder = Path(name)
        local = folder/"isolated"
        local.mkdir()
        check_note_labels()
        check_trace_cleanup(local)
        check_inline_print(local)
        check_print_comparison(local)
        check_locale_archive(local)
        check_covered_rows()
        check_float_readback(local)
        check_column_readback(local)
        check_merged_cells()
        column_failures = check_column_table()
        check_long_body_readback(local)
        check_print_passes(local)
        check_continuous_inputs(local)
        check_continued_columns(local)
        check_wrap_collisions(local)
        check_wrap_tracks(local)
        check_vertical_notes(local)
        check_single_band()
        check_row_group_inputs(local)
        check_large_notes(local)
        check_nested_merges(local)
        check_pagination_inputs(local)
        for fault in (None,"open","paragraph","portion","notes","print","close"):
            check(folder, local, fault)
        check_nested_failure(folder, local)
        check_first_difference(folder)
        for stage in ("open", "save", "close"):
            check_review_failure(folder, stage)
    print(f"Verified six long paragraph, five column, three section field and five floating-picture readback differences, five table geometry differences, {column_failures} column table failures, fourteen continuous DOCX failures, six wrap collision, eight wrap track and six vertical footnote input failures, four continued footnote failures and a spurious single-column divider, seven UNO merge failures, seven row group, ten nested table, four large document and four pagination input failures, Writer readback, ten recorded failures and six review mismatches")
