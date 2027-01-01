"""Compare nested table rows and repeated header notes in LibreOffice PDF output."""
from concurrent.futures import ThreadPoolExecutor
from copy import copy
from io import BytesIO
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from lxml import etree as ET
import pymupdf
from repacked_pages import FIXTURES, convert, digest

sys.path.insert(0, str(FIXTURES.parent))
from writer_pagination import (W, PARALLEL, PAGINATION_CASES, HEADER_LINES, header_body, heading_docx, header_source,
                               header_docx, header_contents, read_note_parts)
from schema.verify import sdk, check_sdk
import writer_parallel


ITEMS = [f"Item{i:02}" for i in range(17)]


def variants(data):
    ids = heading_docx(data, 10)
    yield "control", data
    with ZipFile(BytesIO(data)) as source:
        for name in ("split", "auto", "once", "flat", "short", "no-picture"):
            part = "word/footnotes.xml" if name == "short" else "word/document.xml"
            root = ET.fromstring(source.read(part))
            if name == "short":
                note, = [n for n in root.findall(W+"footnote") if n.get(W+"id") == ids[0]]
                for p in note.findall(W+"p")[1:]:
                    note.remove(p)
            else:
                table, inner = root.iter(W+"tbl")
                head, row, *_ = table.findall(W+"tr")
                if name == "flat":
                    cell = inner.getparent()
                    i = cell.index(inner)
                    cell.remove(inner)
                    cell[i:i] = list(inner.iter(W+"p"))
                else:
                    target, tag = {"split": (row, "cantSplit"), "auto": (table, "cantSplit"),
                                   "once": (head, "tblHeader"), "no-picture": (row, "drawing")}[name]
                    nodes = target.findall(".//"+W+tag) if name == "auto" else [target.find(".//"+W+tag)]
                    for node in nodes:
                        node.getparent().remove(node)
                assert [n.text for n in root.iter(W+"t") if (n.text or "").startswith("Item")] == ITEMS
            yield name, replace_part(source, part, root)


def replace_part(source, part, root):
    result = BytesIO()
    with ZipFile(result, "w") as out:
        for path in source.namelist():
            out.writestr(copy(source.getinfo(path)), ET.tostring(root) if path == part else source.read(path))
    return result.getvalue()


def nested_variants(data, nesting, first):
    ids = header_docx(data, first, nesting=nesting)
    yield "control", data
    with ZipFile(BytesIO(data)) as source:
        for name in ("once", "narrow", "short"):
            if name == "short":
                part, = [s for s in source.namelist() if s.endswith(("footnotes.xml","footnote-entries.xml"))]
                root = ET.fromstring(source.read(part))
                note, = [n for n in root.findall(W+"footnote") if n.get(W+"id") == ids[0]]
                for para in note.findall(W+"p")[1:]:
                    note.remove(para)
            else:
                part = "word/document.xml"
                root = ET.fromstring(source.read(part))
                if name == "once":
                    for mark in list(root.iter(W+"tblHeader")):
                        mark.getparent().remove(mark)
                else:
                    # Leave space for the two cell margins in the outer table.
                    inner = root.findall(".//"+W+"tc/"+W+"tbl")
                    assert len(inner) == 2
                    for grid in inner:
                        col, = grid.findall(W+"tblGrid/"+W+"gridCol")
                        col.set(W+"w", "6400")
                        for width in grid.findall(W+"tblPr/"+W+"tblW"):
                            width.set(W+"w", "6400")
            changed = replace_part(source, part, root)
            _, refs, notes = read_note_parts(changed, 4)
            assert refs == ids and notes[ids[0]] == (HEADER_LINES[:1] if name == "short" else HEADER_LINES)
            if name != "short":
                header_docx(changed, first, repeat_headers=name != "once", nesting=nesting)
            yield name, changed


def parallel_variants(data, stem, first):
    parts = read_note_parts(data, 3)
    writer_parallel.source(parts, stem, first)
    yield "control", data
    part = "word/document.xml"
    with ZipFile(BytesIO(data)) as source:
        for variant, selection in (("outer-once", slice(1)), ("inner-once", slice(1,None)), ("once", slice(None))):
            root = ET.fromstring(source.read(part))
            tables = list(root.iter(W+"tbl"))
            fixed = "minimum" in stem and "vertical" in stem
            if fixed:
                assert tables.pop().find(W+"tr/"+W+"trPr/"+W+"tblHeader") is None
            assert len(tables) == (5 if "multi" in stem else 2 if "text" in stem else 3)
            for table in tables[selection]:
                mark = table.find(W+"tr/"+W+"trPr/"+W+"tblHeader")
                mark.getparent().remove(mark)
            changed = replace_part(source, part, root)
            altered = read_note_parts(changed, 3)
            assert altered[1:] == parts[1:]
            writer_parallel.source(altered,stem,first,repeat=variant)
            yield variant, changed


def vertical_labels(doc, stem):
    # Account for the third column separately. A visible Seal alone
    # does not prove that the other visible line or the edge label survived.
    direction = [0,-1 if "reverse" in stem else 1]
    expected = {"Axis":direction,"Tag":direction}
    if "minimum" in stem:
        expected.update(Seal=[1,0],Cap=[1,0],Edge=direction)
    seen = {}
    for page in doc:
        for block in page.get_text("dict")["blocks"]:
            for line in block.get("lines",[]):
                for span in line["spans"]:
                    label = span["text"].strip()
                    if label in expected or label in ("Hidden","Cut"):
                        seen.setdefault(label,[]).append([page.number+1,list(line["dir"])])
    errors = [k for k in expected if [v[1] for v in seen.get(k,[])]!=[expected[k]]]
    errors.extend(k for k in ("Hidden","Cut") if k in seen)
    return dict(labels=seen, label_errors=errors)


def measure_nested(path, first, short):
    # Each perturbation may change page breaks. Account independently for
    # every missing row and every note paragraph, including a whole lost note.
    with pymupdf.open(path.with_suffix(".pdf")) as pdf:
        pages = ["".join(page.get_text(sort=True).split()) for page in pdf]
        labels = vertical_labels(pdf,path.stem) if "vertical" in path.stem else {}
    text = "".join(pages)
    if path.stem.startswith("parallel"):
        groups = list(writer_parallel.ROWS.values())
        if "multi" in path.stem:
            groups.append(["Stamp","Pause","EndGrid"] if "merge" in path.stem else ["Pause","EndGrid"])
        rows = re.findall(r"[AB]\d{2}|Stamp|Pause|EndGrid", text)
        notes = re.findall(r"(?:Gold|Blue)\d{3}|ShortNote", text)
        series = list(writer_parallel.NOTES.values())
        assert re.findall(r"Lead\d{2}|Closing", text) == [*(f"Lead{i:02}" for i in range(first,12)),"Closing"]
    else:
        groups = [header_body(first)]
        rows = re.findall(r"Preface\d{2}|Entry\d{2}|Between|Value\d{2}|Closing", text)
        notes = re.findall(r"Line\d{3}|MidNote|GroupNote|ValueNote", text)
        series = [HEADER_LINES[:1] if short else HEADER_LINES,["MidNote"],["GroupNote"],["ValueNote"]]
    # Compare the story in each cell separately. Different row heights can
    # change the interleaving without changing either cell's reading order.
    assert set(rows) <= {w for group in groups for w in group}, path
    assert set(notes) <= {w for group in series for w in group}, path
    missing, duplicates, row_order = writer_parallel.compare_series(rows, groups)
    lost, repeated, note_order = writer_parallel.compare_series(notes, series)
    starts = [note[0] for note in series]
    placement = {}
    if path.stem.startswith("parallel"):
        def start(token):
            return next((n for n,page in enumerate(pages,1) if token in page),None)
        placement = {ref:[start(ref),start(note[0])] for ref,note in writer_parallel.NOTES.items()}
    return dict(docx=digest(path), pdf=digest(path.with_suffix(".pdf")), pages=len(pages),
                **labels, placement=placement, missing_rows=missing, duplicate_rows=duplicates,
                missing_notes=lost, duplicate_notes=repeated, row_order_changed=row_order,
                note_paragraph_order_changed=note_order,
                order=[v for v in notes if v in starts],expected_order=starts)


def nested_differences(result):
    checks = ("missing_rows","duplicate_rows","missing_notes","duplicate_notes",
              "row_order_changed","note_paragraph_order_changed")
    defects = [k for k in checks if result[k]]
    if result.get("label_errors"):
        defects.append("label_errors")
    if any(a is None or a!=b for a,b in result["placement"].values()):
        defects.append("detached_notes")
    if result["order"] != result["expected_order"]:
        defects.append("order")
    return defects


def measure(path):
    pdf = path.with_suffix(".pdf")
    with pymupdf.open(pdf) as doc:
        pages = ["".join(page.get_text(sort=True).split()) for page in doc]
    text = "".join(pages)
    items = re.findall(r"Item\d{2}", text)
    assert items in (ITEMS, []), (path,items)
    assert all(text.count(label) == 1 for label in ("Chapter","Detail","Inner","Note000","Summary","Closing","ShortNote"))
    assert text.count("EndRow") <= 1
    missing = [word for word in ["EndRow", *ITEMS] if word not in text]
    return dict(docx=digest(path), pdf=digest(pdf), pages=len(pages), missing=missing,
                positions={word:[i+1 for i,t in enumerate(pages) if word in t]
                           for word in ("Detail","Record","Inner","Note000","Summary","Closing")})


def header_variants():
    yield "control", header_source()
    yield "reverse", header_source(reverse=True)
    yield "ascending", header_source((7,8,13,21))
    yield "ascending-reverse", header_source((7,8,13,21), reverse=True)
    yield "dense", header_source((1,2,3,4))
    yield "once", header_source(repeat_headers=False)


def convert_parallel(soffice, work, output, files):
    # One runaway PDF exporter must not hold up the other inputs. Every
    # worker has its own process tree, user profile and bounded deadline.
    def run(path):
        with TemporaryDirectory(dir=work) as profile:
            try:
                staging = Path(profile)
                convert(soffice, staging, staging, [path], timeout=60)
                pdf = staging/path.with_suffix(".pdf").name
                pdf.replace(output/pdf.name)
            except subprocess.TimeoutExpired as error:
                return dict(docx=digest(path), timeout=error.timeout, process=error.snapshot)

    failures = {}
    with ThreadPoolExecutor(max_workers=4) as pool:
        for path, failure in zip(files, pool.map(run, files), strict=True):
            if failure:
                failures[path.name] = failure
                (output/"timeouts.json").write_text(json.dumps(failures,indent=2),encoding="utf8")
    return failures


def lead_sweep(folder, inputs):
    # Change the space preceding the table without going through a save.
    # The normal edited fixture has the same six paragraphs removed, but
    # also serializes the whole package and its PAGE fields again.
    stem = "parallel-reverse"
    for removed in (0,6):
        name = stem + ("-edited" if removed else "")
        doc = folder/(name+".docx")
        assert digest(doc)==inputs[doc.name]
        data = dict(parallel_variants(doc.read_bytes(),name,removed))["once"]
        if removed:
            yield stem,"resaved",data,removed
            continue
        yield stem,"lead0",data,0
        part = "word/document.xml"
        with ZipFile(BytesIO(data)) as source:
            root = ET.fromstring(source.read(part))
            body = root.find(W+"body")
            notes = read_note_parts(data,3)[1:]
            for i in range(6):
                assert body[0].tag==W+"p" and body[0].find(".//"+W+"t").text==f"Lead{i:02}"
                body.remove(body[0])
                changed = replace_part(source,part,root)
                assert read_note_parts(changed,3)[1:]==notes
                yield stem,f"lead{i+1}",changed,i+1


def table_cases(folder, inputs):
    doc = folder/"heading-edited.docx"
    assert digest(doc) == inputs[doc.name]
    assert digest(folder/"header.docx") == inputs["header.docx"]
    assert (folder/"header.docx").read_bytes() == header_source()
    for group, cases in (("heading", variants(doc.read_bytes())), ("header", header_variants())):
        for name, data in cases:
            yield group,name,data,None
    for base in ("header-nested","header-layered",*PARALLEL):
        for stem in (base,base+"-edited"):
            first = PAGINATION_CASES[stem]
            src = folder/(stem+".docx")
            assert digest(src) == inputs[src.name]
            cases = (parallel_variants(src.read_bytes(), stem, first) if base.startswith("parallel")
                     else nested_variants(src.read_bytes(), base.removeprefix("header-"), first))
            for variant, data in cases:
                yield stem,variant,data,first


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("folder", type=Path)
    parser.add_argument("--dotnet", default="dotnet")
    parser.add_argument("--require-match", action="store_true")
    parser.add_argument("--lead-sweep", action="store_true",
                        help="Only vary the leading paragraphs of parallel-reverse with both headers disabled")
    args = parser.parse_args()
    folder = args.folder.resolve()
    inputs = json.loads((folder/"pagination.json").read_bytes())["sha256"]
    output = folder/("table-leads" if args.lead_sweep else "table-pages")
    output.mkdir()
    version = subprocess.check_output([args.soffice,"--version"],timeout=30).decode().strip()
    assert version.startswith("LibreOffice ")
    files, nested = [], {}
    samples = lead_sweep if args.lead_sweep else table_cases
    for stem,variant,data,first in samples(folder,inputs):
        path = output/(stem+"-"+variant+".docx")
        path.write_bytes(data)
        files.append(path)
        if first is not None:
            nested[path] = (stem,variant,first)
    with TemporaryDirectory(dir=folder.parent) as tmp:
        checks = sdk(args.dotnet, Path(tmp), files)
        for row in checks:
            assert not check_sdk(row) and not row["strict"], row
        parallel = [p for p in files if p.stem.startswith("parallel")]
        if other := [p for p in files if p not in parallel]:
            convert(args.soffice, Path(tmp), output, other)
        failures = convert_parallel(args.soffice, Path(tmp), output, parallel)

    headings, headers, grids = {}, {}, {}
    for path in files:
        if path.name in failures:
            continue
        if path in nested:
            stem, variant, first = nested[path]
            grids.setdefault(stem, {})[variant] = measure_nested(path, first, variant=="short")
            continue
        group, name = path.stem.split("-", 1)
        if group == "heading":
            headings[name] = measure(path)
        else:
            repeat = name != "once"
            ids = header_docx(path.read_bytes(), 0, repeat_headers=repeat)
            with pymupdf.open(path.with_suffix(".pdf")) as pdf:
                headers[name] = dict(ids=ids, docx=digest(path), pdf=digest(path.with_suffix(".pdf")),
                                     **header_contents(pdf, 0, libreoffice=True, repeat_headers=repeat))
    losses = {k:v["missing"] for k,v in headings.items() if v["missing"]}
    errors = {k:v["differences"] for k,v in headers.items() if v["differences"]}
    for stem, group in grids.items():
        for variant, result in group.items():
            if defects := nested_differences(result):
                errors[stem+"-"+variant] = defects
    report = dict(version=version, sdk=checks, heading=headings, header=headers, nested=grids,
                  differences=errors, timeouts=failures, result="incomplete" if failures else "different" if losses or errors else "matched")
    (output/"comparison.json").write_text(json.dumps(report,indent=2),encoding="utf8")
    print("Missing table text", losses)
    print("Header note and nested table differences", errors)
    if failures:
        print("Timed out", list(failures))
        raise SystemExit(2)
    if args.require_match and (losses or errors):
        raise SystemExit(1)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Table comparisons require assertions")
    main()
