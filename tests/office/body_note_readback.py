"""Compare body and footnote order in saved ODT and printed PDF for long paragraphs, columns and floating pictures."""
import argparse
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from lxml import etree as ET

from table_pages import check_sdk, convert, digest, replace_part, sdk
import writer_long_body
from writer_column_notes import JOINS, column_body
from writer_pagination import (COLUMN_CASES, FLOAT_CASES, PAGINATION_CASES, WP,
                               column_docx, consumer_pagination, float_docx, long_body_docx)


def column_layout(root, body, case, first):
    expected = column_body(first,case)
    observed = []
    bindings = []
    counters = {}
    ends = JOINS.get(case, ())
    # The note body is a child of the anchor paragraph. Exclude all its
    # paragraphs when reading the main story, preserving the actual order.
    for p in body.iter("{*}p"):
        if next(p.iterancestors("{*}note-body"),None) is not None:
            continue
        label = "".join(p.xpath('.//text()[not(ancestor::*[local-name()="note"])]'))
        if ends and "/" in label:
            label, *values = label.split("/")
            unhandled = [node for node in p.iter("{*}fieldmark-start")
                         if any(value.endswith(".UNHANDLED") for value in node.attrib.values())]
            codes = [value for mark in unhandled for param in mark.iter("{*}param")
                     for key,value in param.attrib.items() if key.endswith("}value") and value=="SECTIONPAGES"]
            counters[label] = dict(values=values, unsupported=codes,
                                   page=len(list(p.iter("{*}page-number"))),
                                   total=len(list(p.iter("{*}page-count"))))
        if label:
            observed.append(label)
        if p.find(".//{*}note-body") is not None:
            bindings.append(label)
    cols, = root.iter("{*}columns")
    weights = [int(c.get("{urn:oasis:names:tc:opendocument:xmlns:style:1.0}rel-width").rstrip("*"))
               for c in cols.findall("{*}column")]
    # ODT adds half a gutter to either side of the unequal page tracks.
    ratios = {"column-note-unequal":[140,220], "column-note-three":[1,1,1]}.get(case.replace("-next",""),[1,1])
    differences = []
    if ends:
        if set(counters) != {*ends,"Across00","Closing"} or any(
                c["page"]!=1 or c["total"]!=1 or len(c["values"])!=3 for c in counters.values()):
            differences.append("counter_fields")
        if any(c["unsupported"] for c in counters.values()):
            differences.append("unsupported_section_pages")
    if observed != expected:
        differences.append("body_lines")
    if bindings != ["FirstAnchor","SecondAnchor","LastAnchor"]:
        differences.append("references")
    if len(weights) != len(ratios) or any(abs(w/sum(weights)-r/sum(ratios)) > .001
                                          for w,r in zip(weights,ratios)):
        differences.append("columns")
    return dict(body=observed, bindings=bindings, weights=weights, differences=differences, counters=counters)


def long_body_layout(body, styles, case, first):
    expected, anchors, notes = writer_long_body.expected(case,first)
    ns = "{urn:oasis:names:tc:opendocument:xmlns:text:1.0}"
    config, = [node for node in styles.iter(ns+"notes-configuration") if node.get(ns+"note-class")=="footnote"]
    settings = [config.get(ns+key) for key in ("start-value","start-numbering-at")]
    citations, definitions = [], []
    for note in list(body.iter(ns+"note")):
        citations.append(note.findtext(ns+"note-citation"))
        definitions.append(["".join(p.itertext()) for p in note.find(ns+"note-body").iter(ns+"p")])
        # Preserve the exact position of each reference even inside a styled span.
        note.clear(keep_tail=True)
        note.text = "#"
    paragraphs = list(body.iter(ns+"p"))
    for br in body.iter(ns+"line-break"):
        br.text = "|"
    story = "".join("".join(p.itertext()) for p in paragraphs)
    tokens = re.findall(r"Lead[0-9]{2}|(?:Word|Line)[0-9]{3}|Closing|#",story.replace("|",""))
    refs = [tokens[i-1] if i else None for i,word in enumerate(tokens) if word=="#"]
    breaks = story.count("|")
    positions = re.findall(r"(Line[0-9]{3})\|",story.replace("#",""))
    differences = []
    if (len(paragraphs)!=8-first or breaks!=(69 if case.endswith("-lines") else 0)
            or positions!=[f"Line{i:03}" for i in range(breaks)]):
        differences.append("paragraphs")
    if "".join(story.replace("|","").split())!="".join(tokens) or [t for t in tokens if t!="#"]!=expected:
        differences.append("body_lines")
    if refs!=anchors:
        differences.append("references")
    if definitions!=notes:
        differences.append("note_text")
    if settings!=["4","page"]:
        differences.append("numbering_settings")
    return dict(differences=differences, paragraphs=len(paragraphs), breaks=breaks,
                references=refs, notes=definitions, settings=settings, citations=citations)


def inspect_odt(path, case, first=0):
    with ZipFile(path) as package:
        root = ET.fromstring(package.read("content.xml"))
        body = root.find("{*}body")
        if case in writer_long_body.CASES:
            styles = ET.fromstring(package.read("styles.xml"))
            return dict(sha256=digest(path),**long_body_layout(body,styles,case,first))
    order = []
    for note in body.iter("{*}note-body"):
        key, = re.findall("Para000|Wrap000|ShortNote", "".join(note.itertext()))
        order.append(key)
    differences = [] if order == ["Para000","Wrap000","ShortNote"] else ["note_order"]
    if case in COLUMN_CASES:
        layout = column_layout(root,body,case,first)
        layout["differences"].extend(differences)
        return dict(sha256=digest(path),order=order,**layout)
    rows = re.findall(r"Row\d{2}", "".join(body.itertext()))
    expected = [f"Row{i:02}" for i in range(36)] if case.startswith("ledger") else []

    def attr(element, name):
        prefix, key = name.split(":")
        ns = {"draw":"drawing", "svg":"svg-compatible"}.get(prefix, prefix)
        return element.get("{urn:oasis:names:tc:opendocument:xmlns:"+ns+":1.0}"+key)

    styles = {attr(s,"style:name"):s.find("{*}graphic-properties") for s in root.iter("{*}style")}
    frames = []
    for frame in body.iter("{*}frame"):
        props = styles[attr(frame,"draw:style-name")]
        frames.append(dict(horizontal=attr(props,"style:horizontal-rel"), vertical=attr(props,"style:vertical-rel"),
                           wrap=attr(props,"style:wrap"), x=attr(frame,"svg:x"), y=attr(frame,"svg:y")))
    if rows != expected:
        differences.append("rows")
    if len(frames) != 2:
        differences.append("picture_count")
    elif case.endswith("-float") and (frames[1]["vertical"],frames[1]["horizontal"]) != ("page","page-start-margin"):
        differences.append("picture_origin")
    elif [f["wrap"] for f in frames] != {
        "continued-float":["right","run-through"],
        "ledger-float":["run-through","run-through"],
    }.get(case, ["right","right"]):
        differences.append("picture_wrap")
    return dict(sha256=digest(path), order=order, rows=rows, frames=frames, differences=differences)


def outside_cell(data):
    with ZipFile(BytesIO(data)) as source:
        root = ET.fromstring(source.read("word/document.xml"))
        _, picture = root.iter(WP+"anchor")
        assert picture.get("layoutInCell") == "1"
        picture.set("layoutInCell","0")
        return replace_part(source, "word/document.xml", root)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("folder",type=Path)
    parser.add_argument("--dotnet",default="dotnet")
    parser.add_argument("--require-match",action="store_true")
    args = parser.parse_args()
    folder = args.folder.resolve()
    manifest = json.loads((folder/"pagination.json").read_bytes())["sha256"]
    out = folder/"body-note-readback"
    out.mkdir()
    version = subprocess.check_output([args.soffice,"--version"],timeout=30).decode().strip()
    assert version.startswith("LibreOffice ")
    record = out/"comparison.json"
    record.write_text('{"result":"incomplete"}', encoding="utf8")
    files = {}
    for case in (*FLOAT_CASES,*COLUMN_CASES,*writer_long_body.CASES):
        for stem in (case,case+"-edited"):
            source = folder/(stem+".docx")
            assert digest(source) == manifest[source.name]
            data = source.read_bytes()
            variants = {stem:data}
            if case == "ledger-float":
                variants[stem+"-outside"] = outside_cell(data)
            for name, raw in variants.items():
                if case in writer_long_body.CASES:
                    long_body_docx(raw,PAGINATION_CASES[stem],case)
                elif case in COLUMN_CASES:
                    column_docx(raw,PAGINATION_CASES[stem],case)
                else:
                    float_docx(raw,PAGINATION_CASES[stem],case,outside=name.endswith("-outside"))
                path = out/(name+".docx")
                path.write_bytes(raw)
                files[path] = stem
    with TemporaryDirectory(dir=folder.parent) as tmp:
        checks = sdk(args.dotnet,Path(tmp),list(files))
        assert all(not check_sdk(r) and not r["strict"] for r in checks)
        for fmt in ("odt","pdf"):
            convert(args.soffice,Path(tmp),out,list(files),output_format=fmt)
        reopened = out/"reopened"
        reopened.mkdir()
        inputs = [path.with_suffix(".odt") for path,stem in files.items()
                  if stem.removesuffix("-edited") in writer_long_body.CASES]
        convert(args.soffice,Path(tmp),reopened,inputs)
    observations = {}
    for path, stem in files.items():
        pdf = path.with_suffix(".pdf")
        layout = consumer_pagination(pdf,stem,libreoffice=True)
        odt = inspect_odt(path.with_suffix(".odt"),stem.removesuffix("-edited"),PAGINATION_CASES[stem])
        row = dict(docx=digest(path),odt=odt,pdf=dict(sha256=digest(pdf),**layout))
        if "citations" in odt:
            saved_pdf = reopened/pdf.name
            saved = consumer_pagination(saved_pdf,stem,libreoffice=True)
            row["reopened_pdf"] = dict(sha256=digest(saved_pdf),**saved)
            if odt["citations"]!=[str(n) for _,n in saved["anchors"]]:
                odt["differences"].append("citation_pdf_mismatch")
            if saved != layout:
                odt["differences"].append("changed_after_save")
        observations[path.stem] = row
        print(path.stem, odt["differences"], layout["differences"])
    different = any(row["odt"]["differences"] or row["pdf"]["differences"] for row in observations.values())
    report = dict(version=version,sdk=checks,observations=observations,result="different" if different else "matched")
    record.write_text(json.dumps(report,indent=2),encoding="utf8")
    if args.require_match and different:
        raise SystemExit(1)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Body and note comparisons require assertions")
    main()
