"""Verify natural page breaks, mixed picture origins and footnote continuation after edits."""
from io import BytesIO
from functools import partial
from pathlib import Path
from zipfile import ZipFile
from xml.etree import ElementTree as ET
from writer_pictures import W, WP, A, R, LINKS
from urllib.parse import urljoin
import hashlib
import json
import os
import re
import subprocess
import sys

import pymupdf
import make_writer_anchors as anchors
import writer_anchors
import writer_folios
import writer_note_grid
import writer_column_notes
import writer_long_body
import writer_parallel
import make_writer_citations as citations


TEST = "writer_natural_pagination_and_mixed_anchors"
COMMAND = ["cargo","test","--locked","--workspace","--features","syntra-frontend/ssr",
           "--test","writer_pagination",TEST,"--","--ignored","--exact","--show-output"]
ROOT = Path(__file__).resolve().parents[3]


NOTES = (2, 11, 15, 26, 49, 54)


def note_paragraph(text, note_id=None):
    mark = f'<w:footnoteReference w:id="{note_id}"/>' if note_id is not None else ""
    return ('<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>'
            f'</w:pPr><w:r><w:t>{text}</w:t>{mark}</w:r></w:p>')


def note_section(columns=""):
    return ('<w:sectPr><w:footnotePr><w:numFmt w:val="decimal"/><w:numStart w:val="5"/>'
               '<w:numRestart w:val="eachPage"/></w:footnotePr><w:pgSz w:w="8640" w:h="7200"/>'
               '<w:pgMar w:top="720" w:right="720" w:bottom="800" w:left="720" w:header="0" w:footer="0" w:gutter="0"/>'
               f'{columns}</w:sectPr>')

def note_document(body, notes, *, section=note_section(), **options):
    xml = f'<w:document xmlns:w="{citations.W}"><w:body>{body}{section}</w:body></w:document>'
    return citations.package(xml, {"footnote": notes}, **options)


def note_source():
    body = "".join(note_paragraph(f"L{i:02}", i if i in NOTES else None) for i in range(58))
    return note_document(body, [(i, f"Body{i:02}") for i in NOTES])


FLOAT_CASES = ("continued-float","ledger-float","ledger-wrap","ledger-tall-wrap")


def floating_paragraph(label, reference, mode):
    paragraph = note_paragraph(label,reference)
    if not mode or reference not in (21,13):
        return paragraph
    # One image per long note. Use the same local relationship for both.
    ns = "http://schemas.openxmlformats.org/drawingml/2006/"
    picture = citations.drawing(True,"footnote")
    picture = picture.replace('id="2"',f'id="{reference}"').replace('l="30000" t="20000" r="20000" b="10000"',
        'l="20000" t="10000" r="30000" b="20000"')
    picture = picture.replace('distT="19050"', 'distT="0"').replace('distR="28575"','distR="76200"')
    picture = picture.replace('distB="38100"','distB="0"').replace('distL="9525"','distL="0"')
    picture = picture.replace("457200","0")
    if mode=="wrap" or (mode=="body" and reference==21):
        picture = picture.replace("1371600","0").replace("<wp:wrapNone/>",'<wp:wrapSquare wrapText="right"/>')
    elif reference==13:
        picture = picture.replace('relativeFrom="column"','relativeFrom="leftMargin"').replace(
            'relativeFrom="paragraph"','relativeFrom="page"').replace("1371600","38100")
        picture = picture.replace('relativeFrom="page"><wp:posOffset>0','relativeFrom="page"><wp:posOffset>114300')
    else:
        picture = picture.replace('cy="304800"', 'cy="152400"')
    run = (f'<w:r xmlns:r="{citations.R}" xmlns:wp="{ns}wordprocessingDrawing" xmlns:a="{ns}main" '
           f'xmlns:pic="{ns}picture">{picture}</w:r>')
    return paragraph.replace("<w:r>",run+"<w:r>",1)


COLUMN_CASES = ("column-note", "column-note-unequal", "column-note-break", "column-note-three", *writer_column_notes.JOINS)


def column_source(case):
    base = case.replace("-next","")
    columns = '<w:cols w:num="2" w:space="400" w:sep="1"/>'
    if base == "column-note-unequal":
        columns = ('<w:cols w:num="2" w:sep="1" w:equalWidth="0">'
                   '<w:col w:w="2600" w:space="400"/><w:col w:w="4200"/></w:cols>')
    if base == "column-note-three":
        columns = '<w:cols w:num="3" w:space="360" w:sep="1"/>'
    ends = writer_column_notes.JOINS.get(case, ())
    section = note_section(columns)
    fields = "".join(f'<w:r><w:t>/</w:t></w:r><w:fldSimple w:instr=" {code} ">'
                     '<w:r><w:t>999</w:t></w:r></w:fldSimple>'
                     for code in ("PAGE","SECTIONPAGES","NUMPAGES"))
    refs = {"FirstAnchor":21,"SecondAnchor":13,"LastAnchor":7}
    body = ""
    for label in writer_column_notes.column_body(0,base):
        if label == "Across00" and case == "column-note-break":
            body += '<w:p><w:r><w:br w:type="column"/></w:r></w:p>'
        line = note_paragraph(label, refs.get(label))
        if ends and label in (*ends,"Across00","Closing"):
            line = line.replace("</w:p>",fields+"</w:p>")
        if label in ends:
            line = line.replace("</w:pPr>",section+"</w:pPr>")
            start = (ends.index(label)+1)*10
            section = note_section(f'<w:pgNumType w:start="{start}"/>'+columns)
            section = section.replace("<w:pgSz",'<w:type w:val="nextColumn"/><w:pgSz')
        body += line
    return note_document(body, [
        (7,"ShortNote"), (13," ".join(f"Wrap{i:03}" for i in range(330))),
        (21,[f"Para{i:03}" for i in range(43)]),
    ], section=section)


def long_body_docx(data, first, case):
    breaks = (None,)*69 if case=="long-body-lines" else ()
    return writer_long_body.check_source(note_parts(data,4,breaks=breaks),case,first)


def column_docx(data, first, case):
    breaks = ("column",) if case == "column-note-break" else ()
    return writer_column_notes.check_docx(note_parts(data, breaks=breaks), first, case)


def continued_source(case="continued"):
    chain = case == "chain"
    # Reverse definition order to detect positional joins instead of ID lookups.
    before = "".join(note_paragraph(f"Before{i:02}") for i in range(6 if chain else 0, 16))
    mode = "body" if case=="continued-float" else None
    body = before + floating_paragraph("FirstAnchor",21,mode)
    if not chain:
        body += note_paragraph("Middle")
    body += floating_paragraph("SecondAnchor",13,mode)
    body += note_paragraph("LastAnchor", 7) + note_paragraph("Closing")
    return note_document(body, [
        (7, [f"Extra{i:03}" for i in range(33)] if chain else "ShortNote"),
        (13, " ".join(f"Wrap{i:03}" for i in range(330))),
        (21, [f"Para{i:03}" for i in range(45 if case == "crowded" else 43)]),
    ],body_badge=bool(mode))


TABLE_REFS = {3:21, 12:13, 26:7}


def table_source(*, tall=False, mode=None):
    body = "".join(note_paragraph(f"Intro{i:02}") for i in range(6))
    body += ('<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
             '<w:tblGrid><w:gridCol w:w="2500"/><w:gridCol w:w="4700"/></w:tblGrid>'
             '<w:tr><w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>'
             '<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>'+note_paragraph("Ledger")+'</w:tc></w:tr>')
    for i in range(36):
        if tall and i<32:
            merge = ('<w:vMerge w:val="restart"/><w:shd w:val="clear" w:fill="93C5FD"/>' if i==0 else '<w:vMerge/>')
        else:
            pair = 32 if tall else 3
            merge = {pair:'<w:vMerge w:val="restart"/>',pair+1:'<w:vMerge/>'}.get(i,"")
        left = "<w:p/>" if merge == '<w:vMerge/>' else note_paragraph(f"Key{i:02}")
        right = floating_paragraph(f"Row{i:02}", TABLE_REFS.get(i),mode)
        body += ('<w:tr><w:trPr><w:cantSplit/></w:trPr>'
                 f'<w:tc><w:tcPr>{merge}</w:tcPr>{left}</w:tc><w:tc>{right}</w:tc></w:tr>')
    body += "</w:tbl>" + note_paragraph("Closing")
    return note_document(body, [(7,"ShortNote"), (13, " ".join(f"Wrap{i:03}" for i in range(247))),
                                (21, [f"Para{i:03}" for i in range(36)])],body_badge=bool(mode))


def float_docx(data, first, case, *, outside=False):
    ids = (ledger_docx(data, first, tall="tall" in case) if case.startswith("ledger")
           else continued_docx(data, first))
    with ZipFile(BytesIO(data)) as doc:
        root = ET.fromstring(doc.read("word/document.xml"))
        rels = {r.get("Id"):r for r in ET.fromstring(doc.read("word/_rels/document.xml.rels"))}
        assert len(list(root.iter(W+"drawing"))) == 2
        parents = [p for p in root.iter(W+"p") if p.find(".//"+WP+"anchor") is not None]
        for i, (parent, ref) in enumerate(zip(parents, ids[:2], strict=True)):
            assert parent.find(".//"+W+"footnoteReference").get(W+"id") == ref
            anchor, = parent.iter(WP+"anchor")
            assert anchor.get("layoutInCell") == ("0" if outside and i == 1 else "1")
            assert anchor.get("simplePos") == "0" and anchor.get("behindDoc") == "0"
            margin = i == 1 and case.endswith("-float")
            overlay = i == 0 and case == "ledger-float"
            wrap = "wrapNone" if margin or overlay else "wrapSquare"
            assert anchor.find(WP+wrap) is not None
            if wrap == "wrapSquare":
                assert anchor.find(WP+wrap).get("wrapText") == "right" and anchor.get("distR") == "76200"
            for axis, origin, offset in (("H", "leftMargin" if margin else "column", 3 if margin else 108 if overlay else 0),
                                         ("V", "page" if margin else "paragraph", 9 if margin else 0)):
                pos = anchor.find(WP+"position"+axis)
                assert pos.get("relativeFrom") == origin and int(pos.findtext(WP+"posOffset")) == offset*12700
            size = anchor.find(WP+"extent")
            assert (size.get("cx"),size.get("cy")) == ("381000","152400" if overlay else "304800")
            crop = anchor.find(".//"+A+"srcRect")
            assert [int(crop.get(k)) for k in "ltrb"] == [20000,10000,30000,20000]
            rel = rels[anchor.find(".//"+A+"blip").get(R+"embed")]
            assert rel.get("Type") == citations.R+"/image" and rel.get("TargetMode","Internal") == "Internal"
            assert doc.read(urljoin("/word/document.xml",rel.get("Target")).lstrip("/")) == citations.bitmap(False)
    return ids


def float_layout(pdf, case, labels, refs, differences):
    # Check painted pixels too. PDF resources retain the uncropped image,
    # even when a clipping path or a later object hides it completely.
    images = [(p.number, pymupdf.Rect(im["bbox"])) for p in pdf for im in p.get_image_info()]
    if len(images) != 2:
        differences.append("wrong_picture_count")
        return []
    frames = []
    for i, (number, box) in enumerate(images):
        page = pdf[number]
        # Consumers may embed only the cropped pixels instead of clipping
        # the original resource. In both cases verify the same painted area.
        if abs(box.width-30) <= 1:
            x, y, width, height = box.x0, box.y0, box.width, box.height
        else:
            x = box.x0 + box.width * .2
            y = box.y0 + box.height * .1
            width, height = box.width * .5, box.height * .7
        frames.append(dict(page=number+1, rect=[round(v,2) for v in (x,y,width,height)]))
        if number != refs[i][0]:
            differences.append("wrong_picture_page")
            continue
        anchor, = page.search_for(labels[i])
        margin = i == 1 and case.endswith("-float")
        overlay = i == 0 and case == "ledger-float"
        left = 36 if case.startswith("continued") else 167
        if margin:
            placed = abs(x-3) < 1 and abs(y-9) < 1
        else:
            placed = (abs(x-left-(108 if overlay else 0)) < 2 and -2 < anchor.y0-y < 5
                      and abs(anchor.x0-left-(0 if overlay else 36)) < 2)
        if not placed or abs(width-30) > 1 or abs(height-(12 if overlay else 24)) > 1:
            differences.append("wrong_picture_position")
        frame = pymupdf.Rect(x,y,x+width,y+height)
        if any(frame.intersects(w[:4]) for w in page.get_text("words")):
            differences.append("overlapping_picture")
        pix = page.get_pixmap(annots=False)
        for dx, dy, color in ((3,2,(240,40,40)), (26,2,(0,180,60)),
                              (3,height-3,(0,80,240)), (26,height-3,(240,200,0))):
            point = round(x+dx), round(y+dy)
            if point not in page.rect or max(abs(a-b) for a,b in zip(pix.pixel(*point),color)) > 12:
                differences.append("hidden_picture")
                break
    return frames


def float_controls(data, case, frames, ids):
    if case == "continued-float":
        # The old layout placed a full-width rule through the last
        # three points of the floating image. Text extraction still passed.
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            frame = frames[0]
            _, y, _, height = frame["rect"]
            page = pdf[frame["page"]-1]
            line = y + height - 1
            page.draw_line((36,line),(396,line),width=.5)
            damaged = pdf.tobytes()
        try:
            check_continuation(damaged,0,ids,case=case)
        except AssertionError as error:
            assert str(error) == "picture crosses separator"
        else:
            raise AssertionError("Missed a separator through a floating image")
        yield "picture-crosses-separator"
    for i, frame in enumerate(frames):
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            x,y,_,_ = frame["rect"]
            page = pdf[frame["page"]-1]
            page.draw_rect((x,y,x+6,y+5),color=None,fill=(1,1,1))
            damaged = pdf.tobytes()
        result = consumer_pagination(damaged,case)
        assert result["differences"] == ["hidden_picture"] and result["result"] == "different"
        yield f"{case}-hidden-picture-{i+1}"


def float_source(case):
    if case=="continued-float":
        return continued_source(case)
    return table_source(tall="tall" in case,mode=case.split("-")[-1])


def note_grid_source(*, leading=6, tail=True, crossing=False, tall=False):
    body = "".join(note_paragraph(f"Intro{i:02}") for i in range(leading))
    body += note_paragraph("Anchor", 1)
    body += "".join(note_paragraph(f"After{i:02}", 2 if i==3 else None) for i in range(9))
    grid = ('<w:tbl><w:tblPr><w:tblW w:w="7000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>'
            '<w:tblGrid><w:gridCol w:w="2800"/><w:gridCol w:w="4200"/></w:tblGrid>')
    header = '<w:tr><w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>'
    continuation = '<w:vMerge/>'
    if crossing:
        # Summary spans both header rows and the first two data rows.
        grid += (header+'<w:tc><w:tcPr><w:vMerge w:val="restart"/><w:shd w:val="clear" w:fill="93C5FD"/>'
                 '</w:tcPr>'+note_paragraph("Summary")+'</w:tc><w:tc>'+note_paragraph("Ledger")+'</w:tc></w:tr>')
        grid += (header+'<w:tc><w:tcPr>'+continuation+'</w:tcPr><w:p/></w:tc>'
                 '<w:tc>'+note_paragraph("Amount")+'</w:tc></w:tr>')
    else:
        grid += header+'<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>'+note_paragraph("Summary")+'</w:tc></w:tr>'
    for i in range(34):
        # At the two first-page boundaries the available space fits just
        # the first row of a merge. Both rows must move together.
        if tall:
            merge = continuation if i else '<w:vMerge w:val="restart"/><w:shd w:val="clear" w:fill="93C5FD"/>'
        elif i in (9,17):
            merge = '<w:vMerge w:val="restart"/>'
        elif i in (10,18) or (crossing and i < 2):
            merge = continuation
        else:
            merge = ""
        left = note_paragraph(f"Key{i:02}") if merge != continuation else "<w:p/>"
        right = note_paragraph(f"Data{i:02}")
        if i in (4,15,32):
            page = '<w:fldSimple w:instr=" PAGE "><w:r><w:t>STALE</w:t></w:r></w:fldSimple>'
            right = right.replace("</w:p>", '<w:r><w:t xml:space="preserve"> P </w:t></w:r>'+page+"</w:p>")
        if i in (4,28):
            right += ('<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3900"/></w:tblGrid><w:tr><w:tc>'+
                      note_paragraph(f"Inner{i:02}")+'</w:tc></w:tr></w:tbl>'+note_paragraph(f"Tail{i:02}"))
        grid += ('<w:tr><w:trPr><w:cantSplit/></w:trPr>'
                 f'<w:tc><w:tcPr>{merge}</w:tcPr>{left}</w:tc><w:tc>{right}</w:tc></w:tr>')
    grid += '</w:tbl>' + (note_paragraph("Balance") if tail else "")
    return note_document(body, [(1,"Detail"), (2,"ShortNote")], blocks={1:grid})


def mixed_source():
    def props(width, height, top, bottom, start):
        orientation = ' w:orient="landscape"' if width > height else ""
        return (f'<w:sectPr><w:footnotePr><w:numFmt w:val="decimal"/><w:numStart w:val="{start}"/>'
                f'<w:numRestart w:val="eachPage"/></w:footnotePr><w:type w:val="nextPage"/>'
                f'<w:pgSz w:w="{width*20}" w:h="{height*20}"{orientation}/>'
                f'<w:pgMar w:top="{top*20}" w:right="720" w:bottom="{bottom*20}" w:left="720" '
                'w:header="0" w:footer="0" w:gutter="0"/></w:sectPr>')

    def section(name, count, ids, layout, last=False):
        text = "".join(note_paragraph(f"{name}{i:02}", ids.get(i)) for i in range(count))
        if last:
            return text + layout
        before, after = text.rsplit("<w:pPr>",1)
        return before + "<w:pPr><w:keepNext/>" + after.replace("</w:pPr>", layout+"</w:pPr>")

    body = section("Tall", 24, {12:3, 21:5}, props(360,432,36,36,3))
    body += section("Wide", 24, {8:7, 15:9, 19:11}, props(432,306,24,30,5))
    body += section("Last", 10, {1:13, 7:15}, props(360,450,42,36,7), last=True)
    xml = f'<w:document xmlns:w="{citations.W}"><w:body>{body}</w:body></w:document>'
    return citations.package(xml, {"footnote": [
        (3,[f"First{i:03}" for i in range(39)]), (5,"TallNote"),
        (7,[f"Second{i:03}" for i in range(31)]), (9,"WideNote"), (11,"AfterNote"),
        (13,"LastNote"), (15,"CloseNote")]})


def header_source(ids=(21,8,13,7), *, reverse=False, repeat_headers=True, nesting=None):
    def row(text, mark=None, repeat=False):
        header = "<w:tblHeader/>" if repeat and repeat_headers else ""
        return ('<w:tr><w:trPr><w:cantSplit/>' + header + '</w:trPr><w:tc>'
                + note_paragraph(text, mark) + '</w:tc></w:tr>')

    def table(rows):
        return ('<w:tbl><w:tblPr><w:tblW w:w="7000" w:type="dxa"/></w:tblPr>'
                '<w:tblGrid><w:gridCol w:w="7000"/></w:tblGrid>' + rows + "</w:tbl>")

    def wrapped(rows, outer=""):
        # The paragraph following a nested table terminates the outer cell.
        return table(outer + "<w:tr><w:tc>" + table(rows) + "<w:p/></w:tc></w:tr>")

    body = "".join(note_paragraph(f"Preface{i:02}") for i in range(15))
    region = row("Region", ids[0], True)
    entries = row("Quarter", None, True) + "".join(row(f"Entry{i:02}") for i in range(31))
    values = row("Group", ids[2], True) + "".join(row(f"Value{i:02}", ids[3] if i == 19 else None) for i in range(33))
    if nesting == "layered":
        body += wrapped(entries, region)
    else:
        body += (wrapped if nesting else table)(region + entries)
    body += note_paragraph("Between", ids[1])
    body += (wrapped if nesting else table)(values)
    body += note_paragraph("Closing")
    notes = list(zip(ids, ([f"Line{i:03}" for i in range(35)], "MidNote", "GroupNote", "ValueNote"), strict=True))
    return note_document(body, notes[::-1] if reverse else notes)


# A continuous section with identical paper and note settings must not
# change the occupied lines, reference destinations or footer numbering.
SHARED = {
    "page-notes-shared": (note_source, ("L11", "L15", "L49")),
    "ledger-shared": (table_source, ("Intro05",)),
    "ledger-tall-shared": (partial(table_source, tall=True), ("Intro05",)),
    "header-shared": (header_source, ("Preface14", "Between")),
    "continued-shared": (continued_source, ("FirstAnchor",)),
}


def shared_source(name):
    source, ends = SHARED[name]
    out = BytesIO()
    with ZipFile(BytesIO(source())) as src, ZipFile(out, "w") as dst:
        for item in src.infolist():
            data = src.read(item)
            if item.filename == "word/document.xml":
                xml = data.decode()
                boundary = xml[xml.index("<w:sectPr>"):xml.index("</w:sectPr>")+len("</w:sectPr>")]
                # w:type comes after w:footnotePr, before w:pgSz.
                next_section = boundary.replace("<w:pgSz", '<w:type w:val="continuous"/><w:pgSz')
                xml = xml.replace(boundary, next_section)
                for label in ends:
                    pos = xml.rindex("</w:pPr>", 0, xml.index("<w:t>"+label+"</w:t>"))
                    xml = xml[:pos]+boundary+xml[pos:]
                    boundary = next_section
                data = xml.encode()
            dst.writestr(item, data)
    return out.getvalue()


def check_shared_sections(data, name):
    with ZipFile(BytesIO(data)) as src:
        root = ET.fromstring(src.read("word/document.xml"))
    boundaries = [p for p in root.findall(W+"body/"+W+"p") if p.find(W+"pPr/"+W+"sectPr") is not None]
    assert tuple("".join(t.text or "" for t in p.iter(W+"t")) for p in boundaries) == SHARED[name][1]
    sections = list(root.iter(W+"sectPr"))
    assert len(sections) == len(boundaries)+1
    for section in sections[1:]:
        assert section.find(W+"type").get(W+"val") == "continuous"
    for section in sections:
        assert [n.get(W+"val") for n in section.find(W+"footnotePr")] == ["decimal","5","eachPage"]
        size, margin = section.find(W+"pgSz"), section.find(W+"pgMar")
        assert [int(size.get(W+k)) for k in ("w","h")] == [8640,7200]
        assert [int(margin.get(W+k)) for k in ("top","right","bottom","left")] == [720,720,800,720]


def parallel_source(stem):
    def table(widths, rows, *, outer=False):
        cols = "".join(f'<w:gridCol w:w="{w}"/>' for w in widths)
        # Use visible rules for the geometry probes. The minimum-height
        # cases need ruled inner rows to leave a short final fragment.
        rules = ""
        if minimum or (outer and merged):
            rules = "<w:tblBorders>" + "".join(
                f'<w:{edge} w:val="single" w:sz="6" w:color="9CA3AF"/>'
                for edge in ("top","bottom","insideH")) + "</w:tblBorders>"
        return (f'<w:tbl><w:tblPr>{rules}<w:tblLayout w:type="fixed"/></w:tblPr>'
                f'<w:tblGrid>{cols}</w:tblGrid>{rows}</w:tbl>')

    def content(text, note=None, *, tall=False):
        paragraph = note_paragraph(text, note)
        if text in writer_parallel.FIELDS:
            marker = ('<w:r><w:t xml:space="preserve"> P </w:t></w:r>'
                      '<w:fldSimple w:instr=" PAGE "><w:r><w:t>STALE</w:t></w:r></w:fldSimple>')
            paragraph = paragraph.replace("</w:p>", marker+"</w:p>")
        if tall:
            paragraph = paragraph.replace('w:line="320"', 'w:line="640"')
        return paragraph

    def row(text, note=None, *, repeat=False, tall=False):
        props = "<w:tblHeader/>" if repeat else ""
        paragraph = content(text,note,tall=tall)
        return f'<w:tr><w:trPr><w:cantSplit/>{props}</w:trPr><w:tc>{paragraph}</w:tc></w:tr>'

    def merge(label=""):
        kind = ' w:val="restart"' if label else ""
        return f'<w:tc><w:tcPr><w:vMerge{kind}/></w:tcPr>{note_paragraph(label)}</w:tc>'

    multi = "multi" in stem
    cross = "cross" in stem
    merged = "merge" in stem
    covered = "covered" in stem
    vertical = "vertical" in stem
    minimum = "minimum" in stem
    heads = ["West","East"]
    if "reverse" in stem:
        heads.reverse()
    widths = [4000 if h=="West" else 2800 for h in heads]
    def full(text, count):
        return (f'<w:tc><w:tcPr><w:gridSpan w:val="{count}"/></w:tcPr>'
                +note_paragraph(text)+"</w:tc>")

    top = '<w:tr><w:trPr><w:tblHeader/></w:trPr>'+full("Overview",3 if merged or vertical else 2)
    top += (merge("Side") if cross else "") + "</w:tr>"
    def cover(header, heights, *, wide=False, extra=False):
        # A continuation is a physical grid slot but owns no text.
        extra = merge() if extra else ""
        span = '<w:gridSpan w:val="2"/>' if wide else ""
        if span:
            header = header.replace(span,span+'<w:vMerge w:val="restart"/>',1)
        else:
            header = header.replace("<w:tc>","<w:tc><w:tcPr><w:vMerge w:val=\"restart\"/></w:tcPr>",1)
        for h in heights:
            header += (f'<w:tr><w:trPr><w:trHeight w:val="{h}" w:hRule="exact"/></w:trPr>'
                       f'<w:tc><w:tcPr>{span}<w:vMerge/></w:tcPr><w:p/></w:tc>{extra}</w:tr>')
        return header

    if covered:
        top = cover(top,[240,160],wide=True,extra=cross)

    def vertical_cell(*names):
        direction = "btLr" if "reverse" in stem else "tbRl"
        return (f'<w:tc><w:tcPr><w:textDirection w:val="{direction}"/></w:tcPr>'
                +"".join(content(v) for v in names)+"</w:tc>")

    def frame(second):
        cells = []
        for h,w in zip(heads,widths[:2],strict=True):
            title = writer_parallel.LATER[h] if second else h
            labels = writer_parallel.row_names(stem,title)
            if "text" in stem and h=="East":
                paragraphs = "".join(content(v,13 if v=="B06" else None,tall=True) for v in labels)
                cells.append("<w:tc>"+paragraphs+"</w:tc>")
                continue
            header = row(title, 21 if title=="West" else None, repeat=True)
            records = [row(v, {"A31":7,"B06":13}.get(v), tall=h=="East") for v in labels]
            cols = [w-300]
            if cross and second and h=="West":
                cols = [w-1200,900]
                header = header.replace("</w:tr>",merge("Key")+"</w:tr>")
                records[0] = records[0].replace("</w:tr>",merge()+"</w:tr>")
                for i in range(1,len(records)):
                    records[i] = records[i].replace("<w:tc>",'<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>')
            if covered and h=="West":
                header = cover(header,[480],extra=len(cols)>1)
            start = '<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>' if merged and not second else ""
            cells.append("<w:tc>"+start+table(cols, header+"".join(records))+"<w:p/></w:tc>")
        props = '<w:trPr><w:trHeight w:val="2240" w:hRule="atLeast"/></w:trPr>' if minimum else ""
        if vertical:
            cells.append(vertical_cell("Axis","Tag"))
        if merged:
            cells.append(merge("" if second else "Stamp"))
        if cross:
            if second:
                props = '<w:trPr><w:gridAfter w:val="1"/></w:trPr>'
            else:
                cells.append(merge())
        return "<w:tr>"+props+"".join(cells)+"</w:tr>"

    if cross or merged or vertical:
        widths.append(1150 if merged or vertical else 900)
    rows = top + frame(False)
    if minimum and vertical:
        # Two lines fit in a fixed row. Its remaining lines must stay clipped.
        seal = table([6200],row("Seal")+row("Cap")+row("Cut")+row("Hidden"))
        rows += ('<w:tr><w:trPr><w:trHeight w:val="720" w:hRule="exact"/></w:trPr>'
                 '<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>'+seal+'<w:p/></w:tc>'
                 +vertical_cell("Edge")+"</w:tr>")
    if merged:
        rows += "<w:tr>"+merge()*3+"</w:tr>"
    if multi:
        rows += "<w:tr>"+full("Pause",2)+(merge() if cross or merged else "")+"</w:tr>"+frame(True)
        rows += "<w:tr>"+full("EndGrid",len(widths))+"</w:tr>"
    body = "".join(note_paragraph(f"Lead{i:02}") for i in range(12))
    body += table(widths, rows, outer=True) + note_paragraph("Closing")
    return note_document(body, [(7,"ShortNote"), (13,[f"Blue{i:03}" for i in range(31)]),
                                (21,[f"Gold{i:03}" for i in range(35)])])


def heading_source():
    def heading(text, level, note=None):
        return note_paragraph(text, note).replace("<w:pPr>", f'<w:pPr><w:pStyle w:val="Heading{level}"/><w:keepNext/>').replace(
            'w:line="320"', 'w:line="540"')

    def row(content, header=False):
        props = "<w:tblHeader/>" if header else ""
        return f"<w:tr><w:trPr><w:cantSplit/>{props}</w:trPr><w:tc>{content}</w:tc></w:tr>"

    def table(rows):
        return ('<w:tbl><w:tblPr><w:tblW w:w="7000" w:type="dxa"/></w:tblPr>'
                '<w:tblGrid><w:gridCol w:w="7000"/></w:tblGrid>' + rows + "</w:tbl>")

    body = "".join(note_paragraph(f"Lead{i:02}") for i in range(14))
    body += heading("Chapter",1) + heading("Detail",2)
    ns = "http://schemas.openxmlformats.org/drawingml/2006/"
    badge = (f'<w:p xmlns:r="{citations.R}" xmlns:wp="{ns}wordprocessingDrawing" xmlns:a="{ns}main" '
             f'xmlns:pic="{ns}picture"><w:r><w:t>Plate</w:t>{citations.drawing(False, "footnote")}</w:r></w:p>')
    inner = table(row(note_paragraph("Part")) + row(note_paragraph("Inner", 21)))
    rows = row(note_paragraph("Record"), True) + row(badge + inner + note_paragraph("EndRow"))
    rows += "".join(row(note_paragraph(f"Item{i:02}")) for i in range(17))
    body += table(rows) + heading("Summary",2,7) + note_paragraph("Closing")
    return note_document(body, [(7,"ShortNote"), (21,[f"Note{i:03}" for i in range(33)])],body_badge=True)


def stress_source(wrapped=False):
    body = "".join(note_paragraph(f"Ref{i:02}", i) for i in range(1, 11)) + note_paragraph("Fin")
    notes = [(i, [f"N{i:02}L{j:02}" for j in range(28)]) for i in range(1, 11)]
    if wrapped:
        notes = [(i, " ".join(f"N{i:02}L{j:03}" for j in range(203))) for i in range(1, 11)]
    return note_document(body, notes)


def check_stress(data, wrapped=False):
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        starts, rows, shared = [], [], []
        for page in pdf:
            words = page.get_text("words", sort=True)
            assert words and all(34 <= w[1] < w[3] <= 322 for w in words)
            lines = [w for w in words if w[4].startswith("N")]
            assert lines
            for a,b in zip(lines, lines[1:]):
                if wrapped and abs(a[1]-b[1]) < 1:
                    assert a[2] < b[0]
                else:
                    assert b[1]-a[1] > 9
            rows.extend(w[4] for w in lines)
            text = "".join(page.get_text(sort=True).split())
            links = page.get_links()
            if text.startswith("Ref"):
                i = len(starts) + 1
                starts.append(page.number+1)
                ref, = page.search_for(f"Ref{i:02}")
                first_word = f"N{i:02}L000" if wrapped else f"N{i:02}L00"
                initial, = page.search_for(first_word)
                assert ref.y1 < lines[0][1] <= initial.y0
                assert text.startswith(f"Ref{i:02}5") and "5" + first_word in text
                link, = links
                assert link.get("nameddest") == f"writer-footnote-{i}" and link["page"] == page.number
                assert link["from"].intersects(ref + (0,0,8,0))
                if lines[0][4] != first_word:
                    assert lines[0][4].startswith(f"N{i-1:02}L")
                    shared.append(page.number+1)
            else:
                assert not links
            if page.number+1 == len(pdf):
                assert text.startswith("Fin") and lines[-1][3] >= 312
            else:
                assert lines[-1][3] >= 296, (page.number, lines[-1])
        count, width = (203,3) if wrapped else (28,2)
        assert rows == [f"N{i:02}L{j:0{width}}" for i in range(1,11) for j in range(count)]
        assert len(starts) == 10 and len(shared) >= 7
        return dict(pages=len(pdf), starts=starts, shared=shared, tokens=len(rows))


def footnote_parts(data):
    # The relationship selects the part even when a plain save renames it.
    with ZipFile(BytesIO(data)) as z:
        rels = ET.fromstring(z.read("word/_rels/document.xml.rels"))
        link, = [r for r in rels if r.get("Type") == R[1:-1]+"/footnotes"]
        assert link.get("TargetMode", "Internal") == "Internal"
        path = urljoin("/word/document.xml", link.attrib["Target"])
        assert path.startswith("/") and not path.startswith("//")
        notes = ET.fromstring(z.read(path[1:]))
        assert notes.tag == W+"footnotes"
        return ET.fromstring(z.read("word/document.xml")), notes


def footnote_target_control(data):
    # Leave the original part in place. Guessing the path by filename or
    # document revision would silently read it and accept the broken link.
    changed = BytesIO()
    with ZipFile(BytesIO(data)) as source, ZipFile(changed, "w") as target:
        for name in source.namelist():
            content = source.read(name)
            if name == "word/_rels/document.xml.rels":
                assert b'notes/footnote-entries.xml' in content
                content = content.replace(b'notes/footnote-entries.xml', b'document.xml')
            target.writestr(name, content)
    try:
        footnote_parts(changed.getvalue())
    except AssertionError:
        return "wrong-footnote-part"
    raise AssertionError("Accepted the document body as a footnote part")


def note_parts(data, count=3, *, breaks=()):
    document, ids, definitions = read_note_parts(data, count)
    assert tuple(br.get(W+"type") for br in document.iter(W+"br")) == breaks
    assert [v.get(W+"val") for v in document.find(".//"+W+"footnotePr")] == ["decimal","5","eachPage"]
    return document, ids, definitions


def read_note_parts(data, count):
    document, foot = footnote_parts(data)
    ids = [n.get(W+"id") for n in document.iter(W+"footnoteReference")]
    assert len(set(ids)) == len(ids) == count
    definitions = {note.get(W+"id"): ["".join(t.text or "" for t in p.iter(W+"t"))
                                      for p in note.findall(W+"p")]
                   for note in foot.findall(W+"footnote") if note.get(W+"type", "normal") == "normal"}
    assert set(ids) == definitions.keys()
    return document, ids, definitions


MIXED_PAGES = [(360,432,36,36,3), (432,306,24,30,5), (360,450,42,36,7)]
MIXED_NOTES = {"Tall12":[f"First{i:03}" for i in range(39)], "Tall21":["TallNote"],
               "Wide08":[f"Second{i:03}" for i in range(31)], "Wide15":["WideNote"],
               "Wide19":["AfterNote"], "Last01":["LastNote"], "Last07":["CloseNote"]}


def mixed_body(first):
    return {f"{name}{i:02}":section for section,(name,start,count) in enumerate(
        (("Tall",first,24), ("Wide",0,24), ("Last",0,10))) for i in range(start,count)}


def mixed_docx(data, first):
    doc, ids, definitions = read_note_parts(data, len(MIXED_NOTES))
    assert [definitions[i] for i in ids] == list(MIXED_NOTES.values())
    boundaries, breaks, anchors = [], [], []
    for para, text in zip(doc.iter(W+"p"), mixed_body(first), strict=True):
        assert "".join(t.text or "" for t in para.iter(W+"t")) == text
        props = para.find(W+"pPr")
        if props.find(W+"sectPr") is not None:
            assert props.find(W+"keepNext") is not None
            boundaries.append(text)
        if para.find(".//"+W+"footnoteReference") is not None:
            anchors.append(text)
        for br in para.iter(W+"br"):
            assert br.get(W+"type") == "page" and list(para.iter()).index(br) < list(para.iter()).index(next(para.iter(W+"t")))
            breaks.append(text)
    assert boundaries == ["Tall23","Wide23"] and anchors == list(MIXED_NOTES)
    assert breaks == (["Wide17"] if first else []) and not list(doc.iter(W+"pageBreakBefore"))
    for sec, (width,height,top,bottom,start) in zip(doc.iter(W+"sectPr"),MIXED_PAGES,strict=True):
        size, margin = sec.find(W+"pgSz"), sec.find(W+"pgMar")
        assert [int(size.get(W+k)) for k in ("w","h")] == [width*20,height*20]
        assert size.get(W+"orient","portrait") == ("landscape" if width>height else "portrait")
        assert [int(margin.get(W+k)) for k in ("top","bottom","left","right")] == [top*20,bottom*20,720,720]
        assert sec.find(W+"type").get(W+"val") == "nextPage"
        assert [n.get(W+"val") for n in sec.find(W+"footnotePr")] == ["decimal",str(start),"eachPage"]
    return ids


def same_page_spacing(page, names, ids, texts):
    # PDF XYZ coordinates increase upward. Comparing distances cancels
    # the print margin, which can change between sections.
    upper, lower = (names["writer-footnote-"+i]["to"][1] for i in ids)
    top, bottom = (page.search_for(text)[0].y0 for text in texts)
    assert bottom > top and abs(upper-lower-(bottom-top)) < 2, "same-page destination spacing"


def duplicate_destination(pdf, source, target):
    # Preserve both annotation names and their target page.
    xref = int(pdf.xref_get_key(pdf.pdf_catalog(), "Dests")[1].split()[0])
    kind, dest = pdf.xref_get_key(xref, "writer-footnote-"+source)
    assert kind == "array"
    pdf.xref_set_key(xref, "writer-footnote-"+target, dest)


def mixed_contents(pdf, first, *, libreoffice=False, ids=None):
    body = mixed_body(first)
    notes = {word:body[key] for key,words in MIXED_NOTES.items() for word in words}
    keys = {words[0]:key for key,words in MIXED_NOTES.items()}
    pattern = re.compile(r"(?:Tall|Wide|Last)\d{2}|(?:First|Second)\d{3}|(?:Tall|Wide|After|Last|Close)Note|\d")
    refs, starts, positions, sizes = {}, {}, {}, []
    body_order, note_order, wrong = [], [], []
    for page in pdf:
        p = page.number+1
        text = "".join(page.get_text(sort=True).split())
        words = pattern.findall(text)
        assert words and "".join(words) == text, "empty or corrupt section page"
        section, = {body.get(w,notes.get(w)) for w in words if not w.isdecimal()}
        width, height, top, bottom, start = MIXED_PAGES[section]
        assert abs(page.rect.width-width) < 1 and abs(page.rect.height-height) < 1, "wrong section geometry"
        sizes.append([width,height])
        numbers, labels = set(), []
        for i, word in enumerate(words):
            if word.isdecimal():
                continue
            positions[word] = p
            (body_order if word in body else note_order).append(word)
            if word in MIXED_NOTES:
                assert i+1 < len(words) and words[i+1].isdecimal()
                numbers.add(i+1)
                n = int(words[i+1])
                refs[word] = [p,n]
                if n != start+len(labels):
                    wrong.append(word)
                labels.append(word)
            elif word in keys:
                assert i and i-1 not in numbers and words[i-1].isdecimal()
                numbers.add(i-1)
                starts[keys[word]] = [p,int(words[i-1])]
        assert numbers == {i for i,w in enumerate(words) if w.isdecimal()}
        if ids is not None:
            assert len(page.get_links()) == len(labels)
            image = page.get_pixmap(colorspace=pymupdf.csGRAY, annots=False)
            for x,y,x1,y1,word,*_ in page.get_text("words"):
                assert 34 <= x < x1 <= width-34 and top-2 <= y < y1 <= height-bottom+2, (p,word)
                assert any(min(image.samples_mv[j*image.stride+int(x):j*image.stride+int(x1)]) < 150
                           for j in range(int(y)+1,int(y1))), (p,word)
        for label in labels:
            key = MIXED_NOTES[label][0]
            ref, = page.search_for(label)
            assert positions.get(key) == p, "detached section footnote"
            dest, = page.search_for(key)
            assert ref.y1 < dest.y0
            if ids is not None or libreoffice:
                links = [link for link in page.get_links() if link["from"].intersects(ref+(0,0,7,0))]
                assert len(links) == 1 and links[0]["page"] == p-1, "wrong section link"
                if ids is not None:
                    assert links[0].get("nameddest") == "writer-footnote-"+ids[list(MIXED_NOTES).index(label)], "wrong section link"
                else:
                    assert links[0]["to"] in dest + (-4,-6,0,4)
    assert body_order == list(body) and note_order == list(notes)
    assert refs == starts and list(refs) == list(MIXED_NOTES)
    assert positions["Tall23"]+1 == positions["Wide00"] and positions["Wide23"]+1 == positions["Last00"]
    if first:
        assert positions["Wide16"]+1 == positions["Wide17"], "missing manual break"
    fragments = {}
    for name in ("Tall12","Wide08"):
        pages = sorted({positions[word] for word in MIXED_NOTES[name]})
        assert len(pages) > 1 and pages == list(range(pages[0], pages[-1]+1))
        fragments[name] = pages
    if ids is not None:
        assert positions["Tall13"] == positions["Tall12"]+1 == fragments["Tall12"][-1], "stranded note line"
        assert positions["Wide17"] == positions["Wide16"]+bool(first)
        assert len(pdf) == 8 and refs == {
            "Tall12":[1,3], "Tall21":[3,3], "Wide08":[4,5], "Wide15":[6,5],
            "Wide19":[7,5] if first else [6,6], "Last01":[8,7], "Last07":[8,8],
        }
        assert fragments == {"Tall12":[1,2], "Wide08":[4,5]}
        names = pdf.resolve_names()
        assert set(names) == {"writer-footnote-"+i for i in ids}
        same_page_spacing(pdf[7], names, ids[5:], ("LastNote","CloseNote"))
        if not first:
            same_page_spacing(pdf[5], names, ids[3:5], ("WideNote","AfterNote"))
    return dict(pages=len(pdf), sizes=sizes, references=refs, starts=starts, fragments=fragments,
                mismatched_numbers=wrong, differences=["different_start"] if wrong else [],
                result="different" if wrong else "matched")


def mixed_controls(data, ids):
    for fault, reason in (("wrong-section-size","wrong section geometry"),
                          ("blank-after-break","empty or corrupt section page"),
                          ("same-page-section-destination","same-page destination spacing"),
                          ("swapped-section-link","wrong section link")):
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            if fault == "blank-after-break":
                index = next(p.number for p in pdf if p.search_for("Wide17"))
                pdf.new_page(index, width=432, height=306)
            elif fault == "same-page-section-destination":
                duplicate_destination(pdf, ids[-2], ids[-1])
            elif fault == "wrong-section-size":
                page = next(p for p in pdf if p.search_for("Wide00"))
                page.set_mediabox(pymupdf.Rect(0,0,432,432))
            else:
                link, = [a for p in pdf for a in p.get_links() if a.get("nameddest") == "writer-footnote-"+ids[-1]]
                pdf.xref_set_key(link["xref"], "Dest", "/writer-footnote-"+ids[-2])
            damaged = pdf.tobytes()
        with pymupdf.open(stream=damaged, filetype="pdf") as pdf:
            try:
                mixed_contents(pdf, 6, ids=ids)
            except AssertionError as error:
                assert str(error) == reason, error
                yield fault
            else:
                raise AssertionError("Missed " + fault)


HEADER_REFS = {"Region":"Line000", "Between":"MidNote", "Group":"GroupNote", "Value19":"ValueNote"}
HEADER_LINES = [f"Line{i:03}" for i in range(35)]


def header_body(first):
    return [*(f"Preface{i:02}" for i in range(first,15)), *(f"Entry{i:02}" for i in range(31)),
            "Between", *(f"Value{i:02}" for i in range(33)), "Closing"]


def header_docx(data, first, *, repeat_headers=True, nesting=None):
    doc, ids, definitions = note_parts(data, 4)
    assert [definitions[i] for i in ids] == [HEADER_LINES, ["MidNote"], ["GroupNote"], ["ValueNote"]]
    assert ["".join(t.text or "" for t in p.iter(W+"t")) for p in doc.iter(W+"p")
            if p.find(".//"+W+"footnoteReference") is not None] == list(HEADER_REFS)
    tables = list(doc.iter(W+"tbl"))
    headings = [["Region","Quarter"],["Group"]]
    if nesting:
        outer, second = doc.findall(W+"body/"+W+"tbl")
        for frame in (outer, second):
            row = frame.findall(W+"tr")[-1]
            cell, = row.findall(W+"tc")
            assert cell.find(W+"tbl") is not None and cell[-1].tag == W+"p"
        headings = [["Region"],["Quarter"],[],["Group"]] if nesting == "layered" else [[],headings[0],[],headings[1]]
    for table, labels in zip(tables, headings, strict=True):
        for i, row in enumerate(table.findall(W+"tr")):
            if i < len(labels):
                assert "".join(t.text or "" for t in row.iter(W+"t")) == labels[i]
            repeat = row.find(W+"trPr/"+W+"tblHeader")
            enabled = repeat is not None and repeat.get(W+"val","true") in ("true","1","on")
            assert enabled == (repeat_headers and i < len(labels))
    texts = ["".join(t.text or "" for t in p.iter(W+"t")) for p in doc.iter(W+"p")]
    expected = header_body(first)
    for row, headings in (("Entry00",["Region","Quarter"]), ("Value00",["Group"])):
        i = expected.index(row)
        expected[i:i] = headings
    if nesting:
        for label in ("Between", "Closing"):
            expected.insert(expected.index(label), "")
    assert texts == expected
    return ids


def header_link(pdf, page, word, case, misplaced):
    # A box intersection also picks up a neighbouring row's annotation.
    # The link must begin at the trailing edge of the actual reference.
    box = page.search_for(word)[0]

    def links_at(source, label):
        return [a for a in source.get_links()
                if abs(a["from"].x0-box.x1) < 1
                and label.y0 < (a["from"].y0+a["from"].y1)/2 < label.y1]

    links = links_at(page, box)
    if links:
        assert len(links) == 1, (case, page.number+1, word, "duplicate links")
        return links[0]
    if case == "header-layered-edited" and word == "Region":
        return None
    # Older Writer prints a reference in its new location but leaves the
    # link over a specific earlier label. Verify both ends of that link.
    displaced = {
        ("header-edited", "Between"): (5, 5, "Entry30"),
        ("header-edited", "Group"): (5, 5, "Between"),
        ("header-edited", "Value19"): (6, 6, "Value18"),
        ("header-shared-edited", "Between"): (6, 5, "Entry21"),
    }
    assert (case, word) in displaced, (case, "header note link", page.number+1, word)
    expected, source, other = displaced[case, word]
    assert page.number+1 == expected, (case, word, page.number+1)
    earlier = pdf[source-1]
    labels = earlier.search_for(other)
    assert len(labels) == 1, (case, other, labels)
    matches = links_at(earlier, labels[0])
    assert len(matches) == 1 and matches[0]["page"] == source-1, (case, word, matches)
    misplaced[word] = dict(reference_page=expected, link_page=source, over=other)
    link = matches[0]
    if source != expected:
        # Both the forward link and its return link stayed on page 5.
        assert not earlier.search_for(HEADER_REFS[word])
        assert page.search_for(HEADER_REFS[word])
        assert any(a["page"] == source-1 and a["to"] in link["from"] + (-1,-1,1,1)
                   and link["to"] in a["from"] + (-1,-1,1,1) for a in earlier.get_links())
        return None
    return link


def header_contents(pdf, first, libreoffice, *, repeat_headers=True, case="header"):
    pattern = re.compile(r"Preface\d\d|Entry\d\d|Between|Value\d\d|Closing|Line\d{3}|MidNote|GroupNote|ValueNote|Region|Quarter|Group|\d")
    headings = {"Region":"Entry", "Quarter":"Entry", "Group":"Value"}
    headers = {name:[] for name in headings}
    rows = {"Entry":[], "Value":[]}
    refs, bodies, notes, starts, fragments, targets = {}, [], [], {}, [], {}
    misplaced = {}
    differences = set()
    for page in pdf:
        p = page.number+1
        text = "".join(page.get_text(sort=True).split())
        words = pattern.findall(text)
        assert words and "".join(words) == text
        numbers = set()
        for i, word in enumerate(words):
            if word.isdecimal():
                continue
            if word in headers:
                headers[word].append(p)
            elif word.startswith("Line") or word.endswith("Note"):
                notes.append(word)
                if word.startswith("Line") and p not in fragments:
                    fragments.append(p)
                if word in HEADER_REFS.values():
                    assert i and words[i-1].isdecimal() and i-1 not in numbers
                    numbers.add(i-1)
                    starts[word] = [p,int(words[i-1])]
                continue
            else:
                bodies.append(word)
                if word[:5] in rows and p not in rows[word[:5]]:
                    rows[word[:5]].append(p)
            if word in HEADER_REFS:
                mark = words[i+1:i+2]
                if not mark or not mark[0].isdecimal():
                    assert word in headers and word in refs
                    differences.add("missing_repeated_marker")
                    continue
                numbers.add(i+1)
                original = refs.setdefault(word, [p,int(mark[0])])
                if original[1] != int(mark[0]):
                    differences.add("renumbered_header")
                if libreoffice:
                    link = header_link(pdf, page, word, case, misplaced)
                    if word in misplaced:
                        differences.add("misplaced_link")
                    if link is None:
                        differences.add("missing_destination")
                        continue
                    dest = pdf[link["page"]]
                    matches = [name for name in HEADER_REFS.values()
                               if any(link["to"] in r + (-4,-6,0,-4) for r in dest.search_for(name))]
                    assert len(matches) == 1, (case, p, word, "destination", matches)
                    target = matches[0]
                    if word in misplaced:
                        assert target == HEADER_REFS[word], (case, word, target)
                    targets.setdefault(word, []).append(target)
                    if target != HEADER_REFS[word]:
                        differences.add("wrong_destination")
        assert numbers == {i for i,word in enumerate(words) if word.isdecimal()}
        for head, kind in headings.items():
            if p in headers[head] and p in rows[kind]:
                assert words.index(head) < next(i for i,v in enumerate(words) if v.startswith(kind) and v[-1].isdigit())
        if p in headers["Region"] and p in headers["Quarter"]:
            assert words.index("Region") < words.index("Quarter")
    for head, kind in headings.items():
        if headers[head] != (rows[kind] if repeat_headers else rows[kind][:1]):
            differences.add("different_headers")
    lost = missing_rows(case, bodies, libreoffice)
    if lost:
        differences.add("missing_table_rows")
    assert bodies == [w for w in header_body(first) if w not in lost], "table body " + case
    assert list(refs) == list(HEADER_REFS)
    if not fragments and libreoffice and case == "header-layered-edited":
        assert "missing_destination" in differences
    else:
        assert len(fragments) >= 2 and fragments == list(range(fragments[0], fragments[-1]+1))
    assert notes == [t for name in starts for t in (HEADER_LINES if name=="Line000" else [name])]
    missing = [n for n in HEADER_REFS.values() if n not in starts]
    if missing:
        differences.add("missing_footnote")
    if list(starts) != list(HEADER_REFS.values()):
        differences.add("different_order")
    anchors = [p for p,_ in refs.values()]
    for i, (word, (p,n)) in enumerate(refs.items()):
        if n != 5 + anchors[:i].count(p):
            differences.add("different_start")
        key = HEADER_REFS[word]
        if key in starts:
            if starts[key][0] != p:
                differences.add("different_note_page")
            if starts[key][1] != n:
                differences.add("different_note_label")
    return dict(pages=len(pdf), anchors=anchors, starts=[p for p,_ in starts.values()],
                expected_order=list(HEADER_REFS.values()), observed_order=list(starts),
                references=refs, notes=starts, missing=missing, headers=headers, fragments=fragments,
                **({"missing_rows":lost} if lost else {}),
                **({"misplaced_links":misplaced} if misplaced else {}),
                destinations=targets, differences=sorted(differences), result="different" if differences else "matched")


def header_controls(data, ids, first, *, case="header"):
    faults = ("wrong-header-destination","duplicate-header-link","hidden-header-number")
    for fault in (("same-page-header-destination",) if first else faults):
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            if not first:
                page = [p for p in pdf if p.search_for("Region")][1]
                link, = page.get_links()
            if fault == "same-page-header-destination":
                duplicate_destination(pdf, ids[1], ids[2])
            elif fault == "wrong-header-destination":
                pdf.xref_set_key(link["xref"], "Dest", "/writer-footnote-"+ids[1])
            elif fault == "duplicate-header-link":
                clone = pdf.get_new_xref()
                pdf.update_object(clone, pdf.xref_object(link["xref"]))
                pdf.xref_set_key(page.xref,"Annots", f'[{link["xref"]} 0 R {clone} 0 R]')
            else:
                page.draw_rect(link["from"] + (0,-1,1,2), color=None, fill=(1,1,1))
            damaged = pdf.tobytes()
        try:
            check_continuation(damaged, first, ids, case=case)
        except AssertionError as error:
            if first:
                assert str(error) == "same-page destination spacing", error
            yield fault if case == "header" else case+"-"+fault
        else:
            raise AssertionError("Missed " + fault)


def heading_docx(data, first):
    doc, ids, definitions = note_parts(data, 2)
    assert definitions[ids[0]] == [f"Note{i:03}" for i in range(33)]
    assert definitions[ids[1]] == ["ShortNote"]

    def text(node):
        return "".join(t.text or "" for t in node.iter(W+"t"))
    paragraphs = doc.findall(W+"body/"+W+"p")
    assert list(map(text,paragraphs)) == [*(f"Lead{i:02}" for i in range(first,14)), "Chapter","Detail","Summary","Closing"]
    for node, level in zip(paragraphs[-4:-1],(1,2,2),strict=True):
        props = node.find(W+"pPr")
        assert props.find(W+"pStyle").get(W+"val") == f"Heading{level}"
        keep = props.find(W+"keepNext")
        assert keep is not None and keep.get(W+"val","true") in ("1","true")
    assert paragraphs[-2].find(".//"+W+"footnoteReference").get(W+"id") == ids[1]
    outer, inner = doc.iter(W+"tbl")
    head, first_row, *items = outer.findall(W+"tr")
    assert head.find(".//"+W+"tblHeader") is not None and text(head) == "Record"
    assert text(first_row) == "PlatePartInnerEndRow"
    assert first_row.find(W+"tc/"+W+"tbl") is inner
    assert list(map(text,inner.findall(W+"tr"))) == ["Part","Inner"]
    assert inner.find(".//"+W+"footnoteReference").get(W+"id") == ids[0]
    assert list(map(text, items)) == [f"Item{i:02}" for i in range(17)]
    inline, = doc.iter(WP+"inline")
    assert inline.find(WP+"extent").attrib == {"cx":"381000","cy":"304800"}
    return ids


def ledger_key(i, tall):
    return i in (0,32,34,35) if tall else i != 4


def ledger_docx(data, first, *, tall=False):
    document, ids, definitions = note_parts(data)
    assert definitions[ids[0]] == [f"Para{i:03}" for i in range(36)]
    assert definitions[ids[1]] == [" ".join(f"Wrap{i:03}" for i in range(247))]
    assert definitions[ids[2]] == ["ShortNote"]
    def text(node):
        return "".join(t.text or "" for t in node.iter(W+"t"))
    assert list(map(text,document.findall(W+"body/"+W+"p"))) == [*(f"Intro{i:02}" for i in range(first,6)), "Closing"]
    table, = document.findall(W+"body/"+W+"tbl")
    head, *rows = table.findall(W+"tr")
    assert text(head) == "Ledger" and head.find(".//"+W+"tblHeader") is not None
    assert head.find(".//"+W+"gridSpan").get(W+"val") == "2" and len(rows) == 36
    for i, row in enumerate(rows):
        left, right = row.findall(W+"tc")
        assert text(left) == (f"Key{i:02}" if ledger_key(i,tall) else "") and text(right) == f"Row{i:02}"
        if tall and i == 0:
            assert left.find(".//"+W+"shd").get(W+"fill").upper() == "93C5FD"
        assert (right.find(".//"+W+"footnoteReference") is not None) == (i in (3,12,26))
        restart = i in (0,32) if tall else i == 3
        assert [m.get(W+"val","continue") for m in left.iter(W+"vMerge")] == (
            ["restart"] if restart else [] if ledger_key(i,tall) else ["continue"])
        assert row.find(".//"+W+"cantSplit") is not None
    return ids


def continued_docx(data, first):
    document, ids, definitions = note_parts(data)
    rows = document.findall(W+"body/"+W+"p")
    assert ["".join(t.text or "" for t in row.iter(W+"t")) for row in rows] == [
        *(f"Before{i:02}" for i in range(first, 16)), "FirstAnchor", "Middle", "SecondAnchor", "LastAnchor", "Closing"]
    assert definitions[ids[0]] == [f"Para{i:03}" for i in range(43)]
    assert definitions[ids[1]] == [" ".join(f"Wrap{i:03}" for i in range(330))]
    assert definitions[ids[2]] == ["ShortNote"]
    return ids


def check_continuation(data, first, ids, *, case="continued"):
    adjacent = case == "adjacent"
    chain = case == "chain"
    ledger = case.startswith("ledger")
    labels = ([f"Row{i:02}" for i in TABLE_REFS] if ledger else
              ["FirstAnchor", "SecondAnchor", "and" if adjacent else "LastAnchor"])
    keys = ["Para000", "Wrap000", "Extra000" if chain else "ShortNote"]
    header = case.startswith("header")
    if header:
        labels, keys = list(HEADER_REFS), list(HEADER_REFS.values())
    if case.startswith("heading"):
        labels, keys = ["Inner", "Summary"], ["Note000", "ShortNote"]
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        pages = ["".join(p.get_text(sort=True).split()) for p in pdf]
        content = continued_contents(pdf, first, case=case)
        assert content["result"] == "matched", (case, content["differences"])
        starts = content["starts"]
        assert starts[:2] == content["anchors"][:2]
        for frame in content.get("pictures", []):
            page = pdf[frame["page"]-1]
            _, y, _, height = frame["rect"]
            separators = [d["rect"] for d in page.get_drawings() if d["rect"].width > 350]
            assert separators
            assert all(y+height <= rule.y0 for rule in separators), "picture crosses separator"
        if adjacent:
            assert content["anchors"][1] == content["anchors"][2] < starts[2]
        else:
            assert starts == content["anchors"]
        anchors = []
        for page, text in zip(pdf, pages, strict=True):
            assert abs(page.rect.height-360) < 1 and abs(page.rect.width-432) < 1
            # Allow the font's ascender/descender to exceed the CSS line box.
            assert all(34 <= x0 < x1 <= 398 and 34 <= y0 < y1 <= 322
                       for x0, y0, x1, y1, *_ in page.get_text("words")), page.number
            # A white overlay leaves searchable text and valid destinations.
            # Rasterize once per page and check ink inside each word box.
            pixels = page.get_pixmap(colorspace=pymupdf.csGRAY, annots=False)
            ink = pixels.samples_mv
            for x0, y0, x1, y1, word, *_ in page.get_text("words"):
                if header or case.startswith("column-note") or re.search("Para|Wrap|Extra|Note|Anchor|Ledger|Row|Key|Chapter|Detail|Record|Item|Inner|Summary", word):
                    assert any(min(ink[y*pixels.stride + int(x0)+1:y*pixels.stride + int(x1)]) < 150
                               for y in range(int(y0)+1, int(y1))), (page.number, word)
            links = page.get_links()
            marks = [i for i, label in enumerate(labels) if label in text]
            assert len(links) == len(marks)
            for i in marks:
                target = "writer-footnote-" + ids[i]
                matches = [a for a in links if a.get("nameddest") == target]
                assert len(matches) == 1 and matches[0]["page"] == starts[i]-1
                ref = page.search_for(labels[i])
                if header:
                    # Exclude the matching prefix of GroupNote and check the
                    # marker itself, even if the rest of the word is visible.
                    ref = [r for r in ref if r.intersects(matches[0]["from"] + (-2,0,0,0))]
                    marker = matches[0]["from"]
                    assert min(page.get_pixmap(clip=marker, colorspace=pymupdf.csGRAY, annots=False).samples) < 150
                note = pdf[starts[i]-1].search_for(keys[i])
                assert len(ref) == len(note) == 1
                assert matches[0]["from"].intersects(ref[0] + (0,0,8,0))
                if starts[i] == page.number+1:
                    assert note[0].y0 > ref[0].y1
                anchors.append(page.number+1)
        if header:
            assert starts == ([1, 5, 5, 6] if first else [2, 5, 6, 7]), (case, starts)
            assert all(len(pages) >= 2 for pages in content["headers"].values())
            if case.startswith(("header-nested", "header-layered")):
                # With no implicit borders, Entry30 and the terminal cell
                # paragraph fit alongside Between and its note on page five.
                page = pdf[starts[1]-1]
                last, = page.search_for("Entry30")
                between, = page.search_for("Between")
                mid, = page.search_for("MidNote")
                assert abs(between.y0-last.y0-36) < 1, (case, "cell tail", last, between)
                assert between.y1 < mid.y0, (case, "footer overlap")
            content["links"] = anchors
            names = pdf.resolve_names()
            assert set(names) == {"writer-footnote-"+i for i in ids}
            content["destinations"] = {
                name:dict(page=dest["page"]+1, point=list(dest["to"]))
                for name,dest in names.items()
            }
            if starts[1] == starts[2]:
                same_page_spacing(pdf[starts[1]-1], names, ids[1:3], ('MidNote','GroupNote'))
            return content
        name = case.removesuffix("-edited")
        if name in COLUMN_CASES:
            return writer_column_notes.check_pages(pdf, content, name, first)
        if case.startswith("heading"):
            return check_heading_pages(pdf, content, first)
        if ledger:
            return check_ledger_pages(pdf, content, case.startswith("ledger-tall"))
        assert len(anchors) == 3 and anchors[0] == (1 if first else 2)
        parts = {key[:4]:pages for key,pages in content["fragments"].items()}
        shared = {}
        for tag, label in (("Para", "SecondAnchor" if chain else "Middle"), ("Wrap", "LastAnchor"),
                           ("Extr", "Closing")):
            if tag not in parts:
                continue
            last = parts[tag][-1]
            page = pdf[last-1]
            words = [w for w in page.get_text("words") if tag in w[4]]
            top, bottom = min(w[1] for w in words), max(w[3] for w in words)
            if tag == "Wrap" and not first and not page.search_for(label):
                # In the original, the earlier start can leave almost a full
                # page of wrapped text. A new line, separator and short note
                # need at least 16 + 6 + 15 points above it.
                assert top <= 36 + 16 + 6 + 15 + 3 and 312 <= bottom <= 322
                assert anchors[2] == last + 1
                following = pdf[last]
                final, = following.search_for(label)
                closing, = following.search_for("Closing")
                short, = following.search_for("ShortNote")
                assert 34 <= final.y0 <= 44 and final.y1 < closing.y0 < closing.y1 < short.y0
                assert 312 <= short.y1 <= 322
                continue
            body, = page.search_for(label)
            assert 34 <= body.y0 <= 44 and body.y1 < top, (tag, label, last)
            if tag == "Para" and case in ("crowded", "continued-float"):
                assert starts[1] == last + 1 and 312 <= bottom <= 322
            elif tag == "Para" or (tag == "Wrap" and chain):
                index = 1 if tag == "Para" else 2
                assert anchors[index] == starts[index] == last, "detached long note"
                ref, = page.search_for(labels[index])
                new, = page.search_for(keys[index])
                assert ref.y1 < top < bottom < new.y0, (last, ref, top, bottom, new)
                if label != labels[index]:
                    assert body.y1 < ref.y0
                # The remaining lines of this long note must fill the page.
                assert 300 <= max(w[3] for w in page.get_text("words")) <= 322
            elif tag == "Wrap":
                closing, = page.search_for("Closing")
                short, = page.search_for("ShortNote")
                assert body.y1 < closing.y0 and closing.y1 < top
                assert bottom < short.y0 and 312 <= short.y1 <= 322
            else:
                assert 312 <= bottom <= 322
            shared[label] = dict(page=last, body_top=round(body.y0,2),
                                 note_top=round(top,2), note_bottom=round(bottom,2))
        return dict(content, fragments=parts, shared=shared)


def check_heading_pages(pdf, content, first):
    assert content["anchors"][0] == (1 if first else 2)
    page = pdf[content["anchors"][0]-1]
    labels = ("Chapter","Detail","Record","Plate","Part","Inner","EndRow","Note000")
    boxes = [page.search_for(s)[0] for s in labels]
    assert all(a.y1 < b.y0 for a,b in zip(boxes,boxes[1:]))
    # The visible 30 x 24 pt crop follows the word Plate. The extracted
    # image stream also includes the cropped pixels, so check the raster.
    raster = page.get_pixmap()
    plate = boxes[3]
    for u,v,color in ((7,18,(240,40,40)), (22,18,(0,180,60)), (7,6,(0,80,240)), (22,6,(240,200,0))):
        pixel = raster.pixel(round(plate.x1+u),round(plate.y1-v))
        assert max(abs(a-b) for a,b in zip(pixel,color,strict=True)) < 10, pixel
    tail = content["fragments"]["Note000"][-1]
    resumed, = [p.number+1 for p in pdf if p.search_for("Item00")]
    # A nearly full continuation page cannot fit a header plus one row.
    # Use the measured note top because line pitch varies across platforms.
    top = min(w[1] for w in pdf[tail-1].get_text("words") if re.search(r"Note\d{3}",w[4]))
    assert resumed == tail + (top < 76), (resumed, tail, top)
    if resumed == tail:
        assert pdf[tail-1].search_for("Item00")[0].y1 < top
    last = pdf[content["anchors"][1]-1]
    # A missing HeadingN definition used to acquire different sizes and
    # weight after a save without moving any text to a different page.
    for sheet, title, size in ((page, "Chapter", 24), (page, "Detail", 20), (last, "Summary", 20)):
        spans = [span for block in sheet.get_text("dict")["blocks"] for line in block.get("lines", [])
                 for span in line["spans"] if span["text"] == title]
        assert len(spans) == 1, (title, spans)
        span = spans[0]
        assert abs(span["size"] - size) < 0.02 and not span["flags"] & pymupdf.TEXT_FONT_BOLD, span
    assert last.search_for("Summary")[0].y1 < last.search_for("Closing")[0].y0
    assert last.search_for("Closing")[0].y1 < last.search_for("ShortNote")[0].y0
    return dict(content, resumed=resumed)


def heading_controls(data, ids):
    for fault in ("orphan-heading", "covered-nested-picture"):
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            page = pdf[1]
            if fault == "orphan-heading":
                box, = page.search_for("Chapter")
                page.add_redact_annot(box + (0,3,0,-4))
                page.apply_redactions()
                pdf[0].insert_text((36,292), "Chapter", fontsize=20)
            else:
                box, = page.search_for("Plate")
                page.draw_rect((box.x1+1,box.y1-22,box.x1+29,box.y1), color=None, fill=(1,1,1))
            damaged = pdf.tobytes()
        try:
            check_continuation(damaged,0,ids,case="heading")
        except AssertionError:
            yield fault
        else:
            raise AssertionError("Missed " + fault)


def check_ledger_pages(pdf, content, tall):
    assert content["starts"][0] == 1
    rows = {}
    for page in pdf:
        words = page.get_text("words")
        body = [w for w in words if w[4].startswith(("Key","Row","Closing","Ledger"))]
        notes = [w for w in words if re.search(r"Para|Wrap|ShortNote", w[4])]
        if notes and body:
            assert max(w[3] for w in body) < min(w[1] for w in notes)
        if not page.search_for("Ledger"):
            continue
        top, = page.search_for("Ledger")
        if tall:
            pixels = page.get_pixmap()
        for word in words:
            if not word[4].startswith("Row"):
                continue
            i = int(word[4][3:5])
            assert top.y1 < word[1]
            if tall:
                rgb = pixels.pixel(103,int((word[1]+word[3])/2))
                color = (147,197,253) if i < 32 else (255,255,255)
                assert max(abs(x-y) for x,y in zip(rgb,color)) <= 3, (i,rgb)
            if ledger_key(i,tall):
                key, = page.search_for(f"Key{i:02}")
                assert abs(key.y0-word[1]) < 1 and key.x1 < word[0]
            rows[i] = page.number+1
    assert list(rows) == list(range(36))
    if tall:
        assert rows[3] < rows[4] and rows[32] == rows[33]
    else:
        assert rows[3] == rows[4]
    # On the last page of each long note the renderer needs the 36pt
    # margin, the repeated header, a body row and a 6pt separator. A
    # second row consumes another 16.5pt. A full tail may leave no room.
    for key, start in (("Para000", 4 if tall else 5), ("Wrap000", 13)):
        tail = content["fragments"][key][-1]
        top = min(w[1] for w in pdf[tail-1].get_text("words") if key[:4] in w[4])
        for i in range(start, 6 if tall and start == 4 else start+1):
            assert rows[i] == tail + (top < 76 + (i-start)*16.5), (key,tail,top,i,rows[i])
    assert content["starts"] == [rows[i] for i in (3,12,26)]
    assert pdf[-1].search_for("Closing")
    return dict(content, row_pages=list(rows.values()))


def ledger_controls(data, ids, *, tall=False):
    faults = (("lost-row-fill","extended-row-fill","repeated-row-owner") if tall else
              ("covered-table-header","covered-merged-cell","wrong-row-destination"))
    for fault in faults:
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            if tall:
                label = "Row32" if fault == "extended-row-fill" else "Row04"
                page, = [p for p in pdf if p.search_for(label)]
                row, = page.search_for(label)
                if fault == "repeated-row-owner":
                    page.insert_text((44,row.y1-2),"Key00")
                else:
                    color = (1,1,1) if fault == "lost-row-fill" else (.58,.77,.99)
                    page.draw_rect((94,row.y0,115,row.y1),color=None,fill=color)
            elif fault == "wrong-row-destination":
                link, = pdf[0].get_links()
                pdf.xref_set_key(link["xref"], "Dest", "/writer-footnote-"+ids[1])
            else:
                page = pdf[-1] if fault == "covered-table-header" else pdf[0]
                box, = page.search_for("Ledger" if page.number else "Key03")
                page.draw_rect(box, color=None, fill=(1,1,1))
            damaged = pdf.tobytes()
        try:
            check_continuation(damaged,0,ids,case="ledger-tall" if tall else "ledger")
        except AssertionError:
            yield fault
        else:
            raise AssertionError("Missed " + fault)


def continuation_controls(data, ids):
    for fault in ("lost-continuation", "duplicated-continuation", "hidden-continuation",
                  "wrong-continuation-destination", "shifted-body-above-tail"):
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            first = next(p.number for p in pdf if p.search_for("Wrap000"))
            if fault == "lost-continuation":
                pdf.delete_page(first+1)
            elif fault == "duplicated-continuation":
                pdf.copy_page(first+1, to=first)
            elif fault == "shifted-body-above-tail":
                page = next(p for p in pdf if p.search_for("Middle"))
                rect, = page.search_for("Middle")
                page.add_redact_annot(rect)
                page.apply_redactions()
                page.insert_text((rect.x0, rect.y1 + 10), "Middle", fontsize=11)
                assert page.search_for("Middle")
            elif fault == "hidden-continuation":
                page = next(p for p in pdf if p.search_for("Wrap329"))
                box, = page.search_for("Wrap329")
                page.draw_rect(box, color=None, fill=(1, 1, 1))
            else:
                page = pdf[first]
                link, = page.get_links()
                pdf.xref_set_key(link["xref"], "Dest", f"[{pdf.page_xref(first+1)} 0 R /Fit]")
            damaged = pdf.tobytes()
        try:
            check_continuation(damaged, 0, ids)
        except AssertionError:
            yield fault
        else:
            raise AssertionError("Missed " + fault)


def check_note_source(data, first):
    root, body = footnote_parts(data)
    assert not list(root.iter(W + "br"))
    paragraphs = root.findall(W+"body/"+W+"p")
    assert len(paragraphs) == 58-first
    rule = root.find(".//"+W+"footnotePr")
    assert [n.get(W+"val") for n in rule] == ["decimal", "5", "eachPage"]
    notes = {n.get(W+"id"): "".join(t.text for t in n.iter(W+"t"))
             for n in body.findall(W+"footnote") if n.get(W+"type", "normal") == "normal"}
    ids = {}
    for i, p in enumerate(paragraphs, first):
        assert "".join(t.text or "" for t in p.iter(W+"t")) == f"L{i:02}"
        refs = list(p.iter(W+"footnoteReference"))
        assert len(refs) == int(i in NOTES)
        if refs:
            key = ids[i] = refs[0].get(W+"id")
            assert notes.pop(key) == f"Body{i:02}"
    assert not notes
    return ids


def note_limits(first):
    # 284 pt of usable height. At 16 pt per row, 17 rows fit on an empty
    # page, 16 with one note, and 15 with two. Derive no ranges from the PDF.
    return [6, 21, 37, 53, 58] if first else [0, 15, 30, 47, 58]


def check_note_pdf(data, first, ids):
    limits = note_limits(first)
    pages = []
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        assert len(pdf) == len(limits)-1
        for page, start, end in zip(pdf, limits, limits[1:]):
            refs = {i: str(n) for n, i in enumerate((i for i in range(start, end) if i in NOTES), 5)}
            expected = "".join(f"L{i:02}" + refs.get(i, "") for i in range(start, end))
            expected += "".join(n + f"Body{i:02}" for i, n in refs.items())
            text = "".join(page.get_text(sort=True).split())
            assert text == expected, (page.number, text, expected)
            assert abs(page.rect.height-360) < 1 and abs(page.rect.width-432) < 1
            # Superscripts must not expand an exact-height line.
            origins = [page.search_for(f"L{i:02}")[0].y0 for i in range(start, end)]
            assert all(abs(y - origins[0] - 16*i) < 1.1 for i, y in enumerate(origins)), origins
            links = page.get_links()
            assert len(links) == len(refs)
            positions = []
            for i, label in refs.items():
                target = f"writer-footnote-{ids[i]}"
                matches = [a for a in links if a.get("nameddest") == target]
                assert len(matches) == 1 and matches[0].get("page") == page.number, links
                line, = page.search_for(f"L{i:02}")
                assert matches[0]["from"].intersects(line + (0, 0, 8, 0))
                note, = page.search_for(f"Body{i:02}")
                assert 39 < note.x0 < 55
                positions.append(dict(row=i, number=label, top=round(note.y0, 2), bottom=round(note.y1, 2)))
            if positions:
                last, = page.search_for(f"L{end-1:02}")
                assert last.y1 < positions[0]["top"]
                assert 313 < positions[-1]["bottom"] < 322
                assert all(a["bottom"] < b["top"] for a, b in zip(positions, positions[1:]))
            pages.append(dict(rows=[start, end-1], notes=positions))
    return pages


def writer_numbering(path, first_row):
    """Check every body and its reference, allowing the observed Writer restart at 1."""
    actual = []
    limits = note_limits(first_row)
    with pymupdf.open(path) as pdf:
        assert len(pdf) == len(limits) - 1
        for page, start, stop in zip(pdf, limits[:-1], limits[1:], strict=True):
            rows = [i for i in NOTES if start <= i < stop]
            text = "".join(page.get_text(sort=True).split())
            for first in (5, 1):
                labels = {i: str(n) for n, i in enumerate(rows, first)}
                content = "".join(f"L{i:02}" + labels.get(i, "") for i in range(start, stop))
                foot = "".join(labels[i] + f"Body{i:02}" for i in rows)
                if text == content + foot:
                    break
            else:
                raise AssertionError((path.name, page.number, text))
            for i in rows:
                rect, = page.search_for(f"Body{i:02}")
                assert 270 < rect.y0 and rect.y1 <= 322, (path.name, page.number, rect)
            if rows:
                actual.append(first)
    assert len(set(actual)) == 1, actual
    return dict(expected_start=5, observed_start=actual[0],
                result="matched" if actual[0] == 5 else "different_start")


def lost_row_control(data, stem):
    # An omission seen in a third-party PDF must still fail native acceptance.
    label = "Value20" if stem.startswith("header") else "Row27"
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        page, = [p for p in pdf if p.search_for(label)]
        rect, = page.search_for(label)
        page.add_redact_annot(rect + (1, 3, -1, -3))
        page.apply_redactions()
        damaged = pdf.tobytes()
    try:
        consumer_pagination(damaged, stem)
    except AssertionError as error:
        assert str(error) == "table body " + stem, error
        return "lost-row-" + stem
    raise AssertionError("Missed " + stem + " " + label)


def missing_rows(case, body, libreoffice):
    # Report precisely the omissions observed in LibreOffice PDF output.
    # Native Word and the Syntra renderer must retain every row.
    observed = {
        "ledger-tall-edited": ("Row04",),
        "ledger-tall-wrap": ("Row13",),
        "ledger-tall-wrap-edited": ("Row04",),
        "ledger-shared": ("Key27", "Row27"),
        "ledger-shared-edited": ("Row04", "Key13", "Row13"),
        "ledger-tall-shared": ("Row27",),
        "ledger-tall-shared-edited": ("Row04", "Row13"),
        "header-shared": ("Value20",),
        "header-shared-edited": ("Entry00",),
        "header-nested": tuple(f"Value{i:02}" for i in range(21,33)),
        "header-layered": tuple(f"Value{i:02}" for i in range(21,33)),
        "header-nested-edited": tuple(f"Entry{i:02}" for i in range(31)),
    }
    return [w for w in observed.get(case, ()) if w not in body] if libreoffice else []


def continued_contents(pdf, first, *, libreoffice=False, case="continued"):
    """Verify the two reading orders separately. Body text can share a page
    with the tail of a previously referenced note."""
    if case.startswith("header"):
        return header_contents(pdf, first, libreoffice, case=case)
    ledger = case.startswith("ledger")
    heading = case.startswith("heading")
    columns = case.removesuffix("-edited") in COLUMN_CASES
    headers = []
    if heading:
        labels = ["Inner","Summary"]
        expected = [f"Lead{i:02}" for i in range(first,14)] + ["Chapter","Detail","Plate","Part","Inner","EndRow"]
        expected.extend(f"Item{i:02}" for i in range(17))
        expected.extend(["Summary","Closing"])
        series = {"Note000":[f"Note{i:03}" for i in range(33)],"ShortNote":["ShortNote"]}
        pattern = re.compile(r"Lead\d{2}|Chapter|Detail|Record|Plate|Part|Inner|EndRow|Item\d{2}|Summary|Closing|Note\d{3}|ShortNote|\d")
    elif ledger:
        labels = [f"Row{i:02}" for i in TABLE_REFS]
        expected = [f"Intro{i:02}" for i in range(first,6)]
        for i in range(36):
            if ledger_key(i,case.startswith("ledger-tall")):
                expected.append(f"Key{i:02}")
            expected.append(f"Row{i:02}")
        expected.append("Closing")
        series = {"Para000":[f"Para{i:03}" for i in range(36)],
                  "Wrap000":[f"Wrap{i:03}" for i in range(247)], "ShortNote":["ShortNote"]}
        pattern = re.compile(r"Intro\d{2}|Ledger|Key\d{2}|Row\d{2}|Closing|Para\d{3}|Wrap\d{3}|ShortNote|\d")
    elif case in ("stress","wrapped"):
        count, width = (203,3) if case=="wrapped" else (28,2)
        labels = [f"Ref{i:02}" for i in range(1,11)]
        expected = labels + ["Fin"]
        series = {f"N{i:02}L{0:0{width}}": [f"N{i:02}L{j:0{width}}" for j in range(count)] for i in range(1,11)}
        pattern = re.compile(r"Ref\d{2}|Fin|N\d{2}L\d{" + str(width) + r"}|\d")
    else:
        chain = case == "chain"
        labels = ["FirstAnchor", "SecondAnchor", "and" if case=="adjacent" else "LastAnchor"]
        if columns:
            expected = writer_column_notes.column_body(first,case)
        else:
            expected = [f"Before{i:02}" for i in range(first,16)] + ["FirstAnchor"]
            if not chain:
                expected.append("Middle")
            expected.append("SecondAnchor")
            if case=="adjacent":
                expected.append("and")
            expected.extend(["LastAnchor","Closing"])
        series = {"Para000": [f"Para{i:03}" for i in range(45 if case=="crowded" else 43)],
                  "Wrap000": [f"Wrap{i:03}" for i in range(330)]}
        if chain:
            series["Extra000"] = [f"Extra{i:03}" for i in range(33)]
        else:
            series["ShortNote"] = ["ShortNote"]
        pattern = re.compile(r"FirstAnchor|SecondAnchor|LastAnchor|and|Middle(?:\d{2})?|Across\d{2}|After\d{2}|Closing|Before\d{2}|Para\d{3}|Wrap\d{3}|Extra\d{3}|ShortNote|\d")
    keys = list(series)
    body, notes, refs, starts = [], [], [], []
    name = case.removesuffix("-edited")
    joined = name in writer_column_notes.JOINS
    fields = {}
    clipped = {}
    for page in pdf:
        text = page.get_text(sort=not columns)
        if joined:
            text = writer_column_notes.extract_fields(text,page.number+1,fields)
        text = "".join(text.split())
        if libreoffice and case == "heading-edited" and "Inner1EdR1Note000" in text:
            lines = writer_note_grid.painted_lines(page, "EndRow")
            assert 0 < lines < 10, (case, "EndRow", lines)
            clipped["EndRow"] = dict(page=page.number+1, visible="EdR", ink_lines=lines)
            text = text.replace("Inner1EdR1Note000", "Inner11Note000", 1)
        tokens = pattern.findall(text)
        assert tokens and "".join(tokens) == text, (case, page.number, text[:100])
        assert sum(t.isdecimal() for t in tokens) == sum(t in labels or t in keys for t in tokens)
        for i, token in enumerate(tokens):
            if token.isdecimal():
                assert (i and tokens[i-1] in labels) or (i+1 < len(tokens) and tokens[i+1] in keys)
            elif token in ("Ledger", "Record"):
                headers.append(page.number+1)
            elif token in labels:
                assert i+1 < len(tokens) and tokens[i+1].isdecimal()
                refs.append((page.number, int(tokens[i+1])))
                body.append(token)
            elif token.startswith(("Para", "Wrap", "Extra", "ShortNote", "N")):
                if token in keys:
                    assert i and tokens[i-1].isdecimal()
                    starts.append((token, page.number, int(tokens[i-1])))
                notes.append((token, page.number))
            else:
                body.append(token)
    missing = missing_rows(case, body, libreoffice)
    if columns and libreoffice:
        observed = ["After00","After01"]
        if case == "column-note":
            observed.append("Closing")
        missing = [token for token in observed if token not in body]
    if heading and libreoffice and case == "heading-edited" and "EndRow" not in body:
        missing = ["EndRow", *(f"Item{i:02}" for i in range(17))]
    assert body == [word for word in expected if word not in missing], "table body " + case
    order = [key for key, _, _ in starts]
    assert sorted(order) == sorted(keys), order
    if libreoffice:
        # Permit only the observed source mismatch in the comparison.
        # The native Word command reports any permutation and fails it.
        reversed_cases = ("continued","chain","crowded","ledger","ledger-tall","heading",*FLOAT_CASES,*COLUMN_CASES)
        assert order == keys or (case.removesuffix("-shared") in reversed_cases and order == keys[::-1]), order
    assert [t for t, _ in notes] == [t for key in order for t in series[key]]
    start = refs[0][1]
    assert start in (1, 5)
    different_restart = (libreoffice and case == "ledger-tall-shared-edited"
                         and refs == [(0, 1), (2, 1), (5, 2)])
    for i, ((p, n), (key, dest, label)) in enumerate(zip(refs, starts, strict=True)):
        assert label == n
        if not joined and not different_restart:
            assert n == start + sum(prev == p for prev, _ in refs[:i]), (case, refs)
        assert dest >= p
        if libreoffice:
            # A continued footnote can postpone the next note past its
            # reference page. Follow the actual forward link to its text.
            anchor, = pdf[p].search_for(labels[i])
            note, = pdf[dest].search_for(key)
            links = [a for a in pdf[p].get_links() if a["from"].intersects(anchor + (0, 0, 6, 0))]
            assert len(links) == 1, (case, p+1, key, len(links))
            link = links[0]
            assert link["page"] == dest and link["to"] in note + (-3, -6, 0, 4)
    fragments = {}
    for key in keys:
        if key == "ShortNote":
            continue
        pages = sorted({p+1 for t,p in notes if t.startswith(key[:4])})
        # Three parallel note columns can hold all 43 paragraphs on
        # one physical sheet. Our own full-width rendering is checked below.
        minimum = 1 if case.startswith("column-note-three") and key == "Para000" else 2
        assert len(pages) >= minimum and pages == list(range(pages[0], pages[-1]+1))
        fragments[key] = pages
    differences = []
    if different_restart:
        differences.append("different_restart")
    if clipped:
        differences.append("clipped_table_text")
    if any(n != 5 + sum(prev==p for prev,_ in refs[:i]) for i,(p,n) in enumerate(refs)):
        differences.append("different_start")
    if order != keys:
        differences.append("different_order")
    if missing:
        differences.append("missing_body_lines" if columns else "missing_table_rows")
    if heading:
        for i, group in enumerate((("Chapter", "Detail", "Plate", "Part"), ("Closing",))):
            if not all(pdf[refs[i][0]].search_for(label) for label in group):
                differences.append("detached_" + labels[i].lower())
    if joined:
        sections = writer_column_notes.section_layout(pdf,name,first,fields,differences)
        sections["reference_numbers"] = [n for _,n in refs]
    frames = float_layout(pdf, name, labels, refs, differences) if name in FLOAT_CASES else None
    if case != "adjacent" and [p for p,_ in refs] != [p for _,p,_ in starts]:
        differences.append("delayed_footnote")
    if ledger or heading:
        rows = ("Plate","Item") if heading else ("Row",)
        if headers != [page.number+1 for page in pdf if any(page.search_for(s) for s in rows)]:
            differences.append("different_headers")
    return dict(expected_start=5, observed_start=start, expected_order=keys, observed_order=order,
                pages=len(pdf), anchors=[p+1 for p,_ in refs], starts=[p+1 for _,p,_ in starts],
                fragments=fragments, differences=differences, result="different" if differences else "matched",
                **({"reference_numbers":[n for _,n in refs]} if different_restart else {}),
                **({"clipped":clipped} if clipped else {}),
                **({"sections":sections} if joined else {}),
                **({"columns":writer_column_notes.observations(pdf,labels,starts)} if columns else {}),
                **({"pictures":frames} if frames is not None else {}),
                **({"headers":headers} if ledger or heading else {}),
                **({"missing":missing} if missing else {}))


CASE_FILE = ROOT/"tests/office/writer-pagination.json"
PAGINATION_CASES = json.loads(CASE_FILE.read_bytes())
PARALLEL = [stem for stem,n in PAGINATION_CASES.items() if stem.startswith("parallel") and not n]


def consumer_pagination(path, stem, *, libreoffice=False):
    first = PAGINATION_CASES[stem]
    if stem.startswith("parallel"):
        data = path if isinstance(path,bytes) else path.read_bytes()
        return writer_parallel.contents(data,stem,first,libreoffice=libreoffice)
    if stem.startswith("page-notes") or stem == "moved-notes":
        return writer_numbering(path, first)
    with (pymupdf.open(stream=path, filetype="pdf") if isinstance(path, bytes) else pymupdf.open(path)) as pdf:
        case = stem.removesuffix("-edited")
        if case in writer_long_body.CASES:
            return writer_long_body.contents(pdf,case,first)
        if case in writer_folios.FIELD_CASES:
            verify, _ = writer_folios.FIELD_CASES[case]
            return verify(pdf, bool(first), libreoffice=libreoffice)
        if stem in ("folios","folios-edited"):
            return writer_folios.contents(pdf, bool(first))
        if stem.startswith("note-grid"):
            return writer_note_grid.check_pages(pdf, stem, libreoffice=libreoffice)
        if stem.startswith("mixed"):
            return mixed_contents(pdf, first, libreoffice=libreoffice)
        result = continued_contents(pdf, first, libreoffice=libreoffice, case=stem)
        if case in COLUMN_CASES:
            writer_column_notes.consumer_columns(result,case)
        if libreoffice and stem.startswith("header") and "different_order" in result["differences"]:
            expected = ["ValueNote","MidNote","Line000"]
            if stem in ("header-shared","header-nested","header-layered"):
                expected.insert(2, "GroupNote")
            if stem == "header-layered-edited":
                assert result["observed_order"] == ["MidNote","GroupNote","ValueNote"]
            else:
                assert not first and result["observed_order"] == expected
        return result


def note_controls(data, ids):
    for fault in ("wrong-footnote-page", "shifted-footnotes", "continued-number"):
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            page = pdf[1]
            link = page.get_links()[0]
            if fault == "wrong-footnote-page":
                pdf.xref_set_key(link["xref"], "Dest", f"/writer-footnote-{ids[49]}")
            elif fault == "shifted-footnotes":
                # Translate ink and source links together. Text and targets
                # are unchanged, but the footer is now too far from the edge.
                stream, = page.get_contents()
                pdf.update_stream(stream, b"1 0 0 1 0 10 cm\n" + pdf.xref_stream(stream))
                for item in page.get_links():
                    rect = item["from"] * ~page.transformation_matrix
                    pdf.xref_set_key(item["xref"], "Rect", "[" + " ".join(map(str, rect + (0,10,0,10))) + "]")
            else:
                rect = link["from"]
                page.add_redact_annot(rect + (1, 1, -1, -1))
                page.apply_redactions()
                page.insert_text((rect.x0, rect.y1 - 2), "7", fontsize=9)
                assert page.search_for("7", clip=rect + (-1, -2, 1, 2))
            damaged = pdf.tobytes()
        try:
            check_note_pdf(damaged, 0, ids)
        except AssertionError:
            yield fault
        else:
            raise AssertionError("Missed " + fault)


def build():
    # 276 pt printable height, 17 complete 16 pt lines per page.
    rows = []
    for index in range(48):
        if 22 < index <= 36:
            continue
        indent = ""
        runs = f"<w:t>F{index:02}</w:t>"
        if index == 22:
            paragraph = anchors.base.drawing(True).replace("1371600", "2743200").replace("457200", "152400")
            # Both drawings are in the second fragment of a split paragraph.
            # The paragraph anchor must still use its first line.
            pictures = anchors.drawing("Simple", 1) + paragraph
            runs = "<w:br/>".join((pictures if i == 35 else "") + f"<w:t>F{i:02}</w:t>" for i in range(22,37))
        if index == 38:
            indent = '<w:ind w:left="400"/>'
            runs = anchors.drawing("Content", 3).replace('<a:hlinkClick r:id="linkFloating"/>', '') + runs
        rows.append(f'<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="320" w:lineRule="exact"/>{indent}</w:pPr>'
                    f'<w:r>{runs}</w:r></w:p>')
    data = BytesIO()
    with ZipFile(BytesIO(anchors.build())) as src, ZipFile(data, "w") as dest:
        for part in src.infolist():
            body = src.read(part)
            if part.filename == "word/document.xml":
                xml = body.decode()
                body = (xml[:xml.index("<w:body>")+8] + "".join(rows) + xml[xml.index("<w:sectPr>"):]).encode()
            dest.writestr(part, body)
    return data.getvalue()


def check_source(data, first):
    with ZipFile(BytesIO(data)) as package:
        root = ET.fromstring(package.read("word/document.xml"))
    assert not list(root.iter(W+"pageBreakBefore"))
    assert all(br.get(W+"type") != "page" for br in root.iter(W+"br"))
    paras = root.findall(W+"body/"+W+"p")
    assert len(paras) == 34-first
    assert [t.text for p in paras for t in p.iter(W+"t") if t.text] == [f"F{i:02}" for i in range(first,48)]
    split = paras[22-first]
    assert len(list(split.iter(W+"br"))) == 14
    contents = [t.text if t.tag == W+"t" else "anchor" for t in split.iter()
                if (t.tag == W+"t" and t.text) or t.tag == WP+"anchor"]
    assert contents[-5:] == ["F34","anchor","anchor","F35","F36"]
    assert len(list(root.iter(WP+"anchor"))) == 3
    page, paragraph = paras[22-first].iter(WP+"anchor")
    simple = page.find(WP+"simplePos")
    assert page.get("simplePos") in ("1","true") and [int(simple.get(k)) for k in "xy"] == [1219200,1143000]
    for axis, origin, offset in [("H","column",2743200),("V","paragraph",152400)]:
        pos = paragraph.find(WP+"position"+axis)
        assert pos.get("relativeFrom") == origin and int(pos.findtext(WP+"posOffset")) == offset
    aligned, = paras[24-first].iter(WP+"anchor")
    for axis, expected in [("H","right"),("V","bottom")]:
        pos = aligned.find(WP+"position"+axis)
        assert pos.get("relativeFrom") == "margin" and pos.findtext(WP+"align") == expected


def check_pdf(data, first):
    # No line locations are inferred from the PDF under test.
    frames = {}
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        assert len(doc) == 3, len(doc)
        for number, page in enumerate(doc):
            start = first + 17*number
            indices = range(start, min(start+17,48))
            assert [w[4] for w in page.get_text("words")] == [f"F{i:02}" for i in indices]
            links = sorted(page.get_links(), key=lambda link: link["from"].x0)
            expected = []
            if 22 in indices:
                expected = [("simple",96,90), ("paragraph",270,36+16*(22-start)+12)]
            assert len(links) == len(expected), (number,links)
            for link, (_,x,y) in zip(links,expected):
                assert link["uri"] == LINKS[1]
                assert all(abs(a-b)<1.1 for a,b in zip(link["from"], (x,y,x+75,y+84))), link
            if 38 in indices:
                expected.append(("margin",327,228))
            # Verify the cropped bitmap itself, including the frame with no link.
            pixels = page.get_pixmap()
            images = sorted(page.get_image_info(), key=lambda img: img["bbox"][0])
            assert len(images) == len(expected)
            for (label,x,y), image in zip(expected,images):
                # The bitmap covers 150 x 120 pt before cropping 30% left and 20% top.
                left, top, right, bottom = image["bbox"]
                assert abs(right-left-150)<1.1 and abs(bottom-top-120)<1.1
                assert abs(left+45-x)<1.1 and abs(top+24-y)<1.1
                for dx,dy,color in [(10,10,(0,180,60)),(60,10,(240,40,40)),(10,66,(240,200,0)),(60,66,(0,80,240)),
                                    (-3,20,(255,255,255)),(78,20,(255,255,255)),(30,-3,(255,255,255)),(30,87,(255,255,255))]:
                    actual = pixels.pixel(x+dx,y+dy)
                    assert max(abs(a-b) for a,b in zip(actual,color)) < 10, (label,x,y,dx,dy,actual)
                frames[label] = [number+1, round(left+45,2), round(top+24,2)]
    assert set(frames) == {"margin","paragraph","simple"}
    return frames


def verify(folder):
    raw = {name:(folder/name).read_bytes() for name in ("flow.docx","flow.pdf","reflow.docx","reflow.pdf","manual.pdf","adjacent.pdf")}
    raw[CASE_FILE.name] = CASE_FILE.read_bytes()
    assert raw["flow.docx"] == build()
    for stem in PAGINATION_CASES:
        for ext in (".docx",".pdf"):
            raw[stem+ext] = (folder/(stem+ext)).read_bytes()
    for name in SHARED:
        assert raw[name+".docx"] == shared_source(name)
        for suffix in (".docx", "-edited.docx"):
            check_shared_sections(raw[name+suffix], name)
    assert raw["page-notes.docx"] == note_source()
    assert raw["note-grid.docx"] == note_grid_source()
    assert raw["note-grid-cross.docx"] == note_grid_source(crossing=True)
    assert raw["note-grid-tall.docx"] == note_grid_source(tall=True)
    assert raw["note-grid-last.docx"] == note_grid_source(tail=False)
    assert raw["ledger.docx"] == table_source()
    assert raw["ledger-tall.docx"] == table_source(tall=True)
    assert raw["heading.docx"] == heading_source()
    assert raw["header.docx"] == header_source()
    for nesting in ("nested","layered"):
        assert raw[f"header-{nesting}.docx"] == header_source(nesting=nesting)
    assert raw["mixed.docx"] == mixed_source()
    for stem in PARALLEL:
        assert raw[stem+".docx"] == parallel_source(stem)
    for verifier in (writer_parallel,writer_note_grid,writer_column_notes,writer_long_body,writer_folios):
        module = Path(verifier.__file__)
        raw[module.name] = module.read_bytes()
    for case in writer_long_body.CASES:
        assert raw[case+".docx"] == writer_long_body.source(case,note_paragraph,note_document)
    for case in COLUMN_CASES:
        assert raw[case+".docx"] == column_source(case)
    for case in FLOAT_CASES:
        assert raw[case+".docx"] == float_source(case)
    for name in ("continued", "chain", "crowded"):
        assert raw[name+".docx"] == continued_source(name)
    for name in ("stress", "wrapped"):
        assert raw[name+".docx"] == stress_source(wrapped=name=="wrapped")
    raw["make_writer_citations.py"] = Path(citations.__file__).read_bytes()
    raw["make_writer_pictures.py"] = Path(__file__).with_name("make_writer_pictures.py").read_bytes()
    log = (folder/"pagination.log").read_bytes()
    assert log.decode("utf8").splitlines().count("test "+TEST+" ... ok") == 1
    raw.update({"pagination.log":log, "writer_pagination.py":Path(__file__).read_bytes(),
                "writer_pagination.rs":(ROOT/"crates/server/tests/writer_pagination.rs").read_bytes()})
    report = {"command":COMMAND, "pymupdf":pymupdf.VersionBind,
              "sha256": {name:hashlib.sha256(data).hexdigest() for name,data in raw.items()}}
    for name,first in (("flow",0),("reflow",12)):
        check_source(raw[name+".docx"],first)
        report[name] = check_pdf(raw[name+".pdf"],first)
    report["manual"] = writer_anchors.check_pdf(raw["manual.pdf"], edited=False)
    report["stress"] = check_stress(raw["stress.pdf"])
    report["wrapped"] = check_stress(raw["wrapped.pdf"], wrapped=True)
    report["controls"] = [footnote_target_control(raw["page-notes.docx"])]
    table_cases = {"ledger":(ledger_docx, ledger_controls),
                   "ledger-tall":(partial(ledger_docx,tall=True),partial(ledger_controls,tall=True)), "heading":(heading_docx, heading_controls),
                   "header":(header_docx, header_controls)}
    for nesting in ("nested","layered"):
        table_cases["header-"+nesting] = (partial(header_docx, nesting=nesting), header_controls)
    for stem, first in PAGINATION_CASES.items():
        if stem in ("chain","crowded","stress","wrapped"):
            continue
        if stem.startswith("long-body-"):
            case = stem.removesuffix("-edited")
            ids = long_body_docx(raw[stem+".docx"],first,case)
            data = raw[stem+".pdf"]
            with pymupdf.open(stream=data,filetype="pdf") as pdf:
                report[stem] = writer_long_body.contents(pdf,case,first,ids)
            if not first:
                report["controls"].extend(writer_long_body.controls(data,case,ids))
            continue
        if stem.startswith("parallel"):
            ids = writer_parallel.source(note_parts(raw[stem+".docx"]),stem,first)
            data = raw[stem+".pdf"]
            report[stem] = writer_parallel.contents(data,stem,first,ids=ids)
            if not first:
                report["controls"].extend(writer_parallel.controls(data,stem,first,ids))
            continue
        if stem.startswith("folio"):
            case = stem.removesuffix("-edited")
            data = raw[stem+".pdf"]
            if case in writer_folios.FIELD_CASES:
                writer_folios.check_fields(raw[stem+".docx"], bool(first), case)
                checks = writer_folios.field_controls(data, case)
            else:
                writer_folios.check_source(raw[stem+".docx"], bool(first))
                checks = writer_folios.controls(data)
            report[stem] = consumer_pagination(data, stem)
            if first:
                report["controls"].extend(checks)
                if case in writer_folios.INLINE_CONTROLS:
                    report["controls"].extend(writer_folios.inline_controls(raw[stem+".docx"], case))
            continue
        if stem.startswith("mixed"):
            ids = mixed_docx(raw[stem+".docx"], first)
            with pymupdf.open(stream=raw[stem+".pdf"], filetype="pdf") as pdf:
                report[stem] = mixed_contents(pdf, first, ids=ids)
                assert report[stem]["result"] == "matched"
            if first:
                report["controls"].extend(mixed_controls(raw[stem+".pdf"], ids))
            continue
        if stem.startswith("note-grid"):
            package = raw[stem+".docx"]
            writer_note_grid.check_docx(package, stem, *note_parts(package,count=2))
            data = raw[stem+".pdf"]
            with pymupdf.open(stream=data, filetype="pdf") as pdf:
                report[stem] = writer_note_grid.check_pages(pdf, stem, links=True)
            if stem in ("note-grid", "note-grid-cross", "note-grid-tall"):
                report["controls"].extend(writer_note_grid.controls(data, stem))
            continue
        case = stem.removesuffix("-edited")
        kind = case.removesuffix("-shared") if case in SHARED else case
        if case in COLUMN_CASES:
            ids = column_docx(raw[stem+".docx"], first, case)
            data = raw[stem+".pdf"]
            check = partial(check_continuation, first=first, ids=ids, case=stem)
            report[stem] = check(data)
            if not first:
                report["controls"].extend(writer_column_notes.controls(data,case,raw,check,consumer_pagination))
            continue
        if case in FLOAT_CASES:
            ids = float_docx(raw[stem+".docx"], first, case)
            data = raw[stem+".pdf"]
            report[stem] = check_continuation(data, first, ids, case=stem)
            if not first:
                report["controls"].extend(float_controls(data, case, report[stem]["pictures"], ids))
            continue
        if kind in table_cases:
            source, controls = table_cases[kind]
            ids = source(raw[stem+".docx"], first)
            data = raw[stem+".pdf"]
            report[stem] = check_continuation(data, first, ids, case=stem)
            if case in SHARED:
                if not first:
                    report["controls"].append(lost_row_control(data, stem))
                continue
            if kind.startswith("header"):
                report["controls"].extend(controls(data, ids, first, case=kind))
            elif not first:
                report["controls"].extend(controls(data, ids))
            continue
        if stem.startswith("continued"):
            source, check, controls = continued_docx, check_continuation, continuation_controls
        else:
            source, check, controls = check_note_source, check_note_pdf, note_controls
        ids = source(raw[stem+".docx"], first)
        report[stem] = check(raw[stem+".pdf"], first, ids)
        if stem == "continued":
            for case in ("chain","crowded"):
                report[case] = check_continuation(raw[case+".pdf"], PAGINATION_CASES[case], ids, case=case)
            # Remove only the extra lines from the crowded PDF. The text,
            # numbering, links and note order still agree with continued.docx,
            # but the second long note now starts one page too late.
            with pymupdf.open(stream=raw["crowded.pdf"], filetype="pdf") as pdf:
                for word in ("Para043", "Para044"):
                    page = next(p for p in pdf if p.search_for(word))
                    box, = page.search_for(word)
                    page.add_redact_annot(box + (0,3,0,-3))
                    page.apply_redactions()
                damaged = pdf.tobytes()
            try:
                check_continuation(damaged, 0, ids)
            except AssertionError as error:
                assert str(error) == "detached long note", error
                report["controls"].append("detached-long-note")
            else:
                raise AssertionError("Missed a redundant break between long notes")
            # Moving the last reference keeps the original note IDs. Its
            # destination is on a later page than the adjacent reference.
            data = raw["adjacent.pdf"]
            report["adjacent"] = check_continuation(data, 6, ids, case="adjacent")
            with pymupdf.open(stream=data, filetype="pdf") as pdf:
                link, = [a for page in pdf for a in page.get_links()
                         if a.get("nameddest") == "writer-footnote-"+ids[2]]
                pdf.xref_set_key(link["xref"], "Dest", "/writer-footnote-"+ids[1])
                damaged = pdf.tobytes()
            try:
                check_continuation(damaged, 6, ids, case="adjacent")
            except AssertionError:
                report["controls"].append("wrong-adjacent-destination")
            else:
                raise AssertionError("Missed a jump to the neighboring note")
        if not first and case not in SHARED:
            report["controls"].extend(controls(raw[stem+".pdf"], ids))
    for fault in ("wrong-origin", "missing-unlinked-picture", "measurement-link", "blank-trailing-page"):
        with pymupdf.open(stream=raw["flow.pdf"],filetype="pdf") as doc:
            page = doc[1]
            if fault == "wrong-origin":
                link = max(page.get_links(), key=lambda item:item["from"].x0)
                link["from"] = pymupdf.Rect(270,48,345,132)
                page.update_link(link)
            elif fault == "missing-unlinked-picture":
                doc[2].draw_rect((326,227,403,313), color=None, fill=(1,1,1))
            elif fault == "blank-trailing-page":
                doc.new_page(width=432,height=360)
            else:
                page.insert_link({"kind":pymupdf.LINK_URI, "from":pymupdf.Rect(10,10,11,11), "uri":"https://writer.invalid/0"})
            damaged = doc.tobytes()
        try:
            check_pdf(damaged,0)
        except AssertionError:
            report["controls"].append(fault)
        else:
            raise AssertionError("Missed " + fault)
    # Inserting a continuous section with identical settings must preserve layout.
    for name in SHARED:
        original = name.removesuffix("-shared")
        assert report[name] == report[original], name
        edited = name + "-edited"
        control = "moved-notes" if original == "page-notes" else original + "-edited"
        if PAGINATION_CASES[edited] == PAGINATION_CASES[control]:
            assert report[edited] == report[control], edited
    return report


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Pagination checks require assertions")
    if sys.argv[1] == "--fixture":
        sys.stdout.buffer.write(shared_source(sys.argv[2]))
        sys.exit(0)
    if sys.argv[1] == "--word":
        stem, filename = sys.argv[2:]
        result = consumer_pagination(Path(filename), stem)
        print(json.dumps(result))
        sys.exit(0 if result["result"] == "matched" else 1)
    folder = Path(sys.argv[1]).resolve()
    folder.mkdir(exist_ok=True,parents=True)
    output = folder/"pagination.json"
    output.write_text('{"result":"incomplete"}', encoding="utf8")
    for name in SHARED:
        (folder/(name+".docx")).write_bytes(shared_source(name))
    (folder/"flow.docx").write_bytes(build())
    (folder/"page-notes.docx").write_bytes(note_source())
    for case in ("folios", *writer_folios.FIELD_CASES):
        (folder/(case+".docx")).write_bytes(writer_folios.source(case))
    (folder/"mixed.docx").write_bytes(mixed_source())
    for stem in PARALLEL:
        (folder/(stem+".docx")).write_bytes(parallel_source(stem))
    (folder/"header.docx").write_bytes(header_source())
    for nesting in ("nested","layered"):
        (folder/f"header-{nesting}.docx").write_bytes(header_source(nesting=nesting))
    (folder/"heading.docx").write_bytes(heading_source())
    (folder/"note-grid.docx").write_bytes(note_grid_source())
    (folder/"note-grid-cross.docx").write_bytes(note_grid_source(crossing=True))
    (folder/"note-grid-tall.docx").write_bytes(note_grid_source(tall=True))
    (folder/"note-grid-last.docx").write_bytes(note_grid_source(tail=False))
    (folder/"ledger.docx").write_bytes(table_source())
    (folder/"ledger-tall.docx").write_bytes(table_source(tall=True))
    (folder/"stress.docx").write_bytes(stress_source())
    (folder/"wrapped.docx").write_bytes(stress_source(wrapped=True))
    for case in writer_long_body.CASES:
        (folder/(case+".docx")).write_bytes(writer_long_body.source(case,note_paragraph,note_document))
    for case in COLUMN_CASES:
        (folder/(case+".docx")).write_bytes(column_source(case))
    for case in FLOAT_CASES:
        (folder/(case+".docx")).write_bytes(float_source(case))
    for name in ("continued", "chain", "crowded"):
        (folder/(name+".docx")).write_bytes(continued_source(name))
    with (folder/"pagination.log").open("wb") as log:
        subprocess.run(COMMAND, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT, check=True,
                       env={**os.environ, "SYNTRA_OFFICE_OUTPUT":str(folder)})
    report = verify(folder)
    output.write_text(json.dumps(report,indent=2), encoding="utf8")
    print(report["flow"], report["reflow"], report["controls"])
