"""Separate LibreOffice's saved cell and note associations from its printed output."""
import argparse
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from lxml import etree as ET
from table_pages import (PAGINATION_CASES, W, check_sdk, convert, convert_parallel,
                         digest, measure_nested, nested_differences, parallel_variants, read_note_parts,
                         replace_part, sdk, writer_parallel)


def perturb(data):
    # Both transformations preserve the mapping from each paragraph to its
    # note body. Change only definition order or only reference/definition IDs.
    _, ids, definitions = read_note_parts(data, 3)
    yield "control", data
    with ZipFile(BytesIO(data)) as package:
        part, = [k for k in package.namelist() if k.endswith(("/footnotes.xml","/footnote-entries.xml"))]
        foot = ET.fromstring(package.read(part))
        nodes = {n.get(W+"id"):n for n in foot.findall(W+"footnote") if n.get(W+"id") in definitions}
        for key in ids if list(nodes)!=ids else reversed(ids):
            foot.append(nodes[key])
        yield "order", replace_part(package,part,foot)

        # Cross dense/sparse labels with increasing/permuted reference order.
        # Keep the permutation fixed when only the size of the gaps changes.
        dense = ["1","2","3"]
        sparse = ["7","13","21"]
        rank = [sparse.index(k) for k in ids] if ids!=dense else [2,1,0]
        for kind,values in (("dense",dense),("sparse",sparse)):
            for suffix,new in (("ascending",values),("permuted",[values[i] for i in rank])):
                if ids==new:
                    continue
                names = dict(zip(ids,new,strict=True))
                changed = data
                for name,tag in (("word/document.xml","footnoteReference"),(part,"footnote")):
                    root = ET.fromstring(package.read(name))
                    for node in root.iter(W+tag):
                        key = node.get(W+"id")
                        if key in names:
                            node.set(W+"id",names[key])
                    with ZipFile(BytesIO(changed)) as current:
                        changed = replace_part(current,name,root)
                yield kind+"-"+suffix, changed


# Re-run the layouts that exceeded the per-file PDF deadline.
PRINT = {"parallel-reverse": ("once",),
         "parallel-multi-cross-covered-reverse": ("inner-once","once")}


def cases(folder, manifest):
    for stem,first in PAGINATION_CASES.items():
        if not stem.startswith("parallel"):
            continue
        source = folder/(stem+".docx")
        assert digest(source)==manifest[source.name]
        original = source.read_bytes()
        for variant,data in perturb(original):
            writer_parallel.source(read_note_parts(data,3),stem,first)
            yield stem,variant,data,False
        if stem in PRINT:
            inputs = dict(parallel_variants(original,stem,first))
            for mode in PRINT[stem]:
                for variant,data in perturb(inputs[mode]):
                    writer_parallel.source(read_note_parts(data,3),stem,first,repeat=mode)
                    yield stem,mode+"-"+variant,data,True


def header_text(document):
    expected = []
    for table in document.iter(W+"tbl"):
        headers = []
        for row in table.findall(W+"tr"):
            repeat = row.find(W+"trPr/"+W+"tblHeader")
            if repeat is None or repeat.get(W+"val","1") not in ("1","true","on"):
                break
            headers.append("".join(t.text or "" for t in row.iter(W+"t")))
        expected.append(headers)
    return expected


def docx_geometry(document):
    # Coordinates are zero-based physical grid slots, not indexes into
    # the owning cells. DOCX stores a horizontal span as one cell.
    merges, covered, heights, minima, writing = [], [], [], [], []
    for t,table in enumerate(document.iter(W+"tbl")):
        active = {}
        for r,row in enumerate(table.findall(W+"tr")):
            height = row.find(W+"trPr/"+W+"trHeight")
            if height is not None:
                target = heights if height.get(W+"hRule")=="exact" else minima
                target.append([t,r,int(height.get(W+"val"))])
            col = 0
            continuing = {}
            for cell in row.findall(W+"tc"):
                direction = cell.find(W+"tcPr/"+W+"textDirection")
                if direction is not None:
                    writing.append([t,r,col,{"tbRl":"tb-rl","btLr":"bt-lr"}[direction.get(W+"val")]])
                span = cell.find(W+"tcPr/"+W+"gridSpan")
                width = int(span.get(W+"val")) if span is not None else 1
                merge = cell.find(W+"tcPr/"+W+"vMerge")
                resume = merge is not None and merge.get(W+"val","continue")=="continue"
                if resume:
                    owner = active[col]
                    assert owner[3]==width
                    owner[4] += 1
                elif merge is not None or width>1:
                    owner = [t,r,col,width,1]
                    merges.append(owner)
                if merge is not None:
                    continuing[col] = owner
                covered.extend([t,r,x] for x in range(col+int(not resume),col+width))
                col += width
            active = continuing
    return dict(merges=merges, covered=covered, exact_twips=heights,
                minimum_twips=minima, writing=writing)


TABLE = "{urn:oasis:names:tc:opendocument:xmlns:table:1.0}"
STYLE = "{urn:oasis:names:tc:opendocument:xmlns:style:1.0}"


def odt_geometry(root):
    # ODT stores both span dimensions on the owner, and a distinct
    # covered-table-cell for each other slot in the rectangle.
    merges, covered, heights, minima, writing = [], [], [], [], []
    units = {"cm":1440/2.54, "mm":1440/25.4, "in":1440, "pt":20}
    styles = {}
    for props in root.iter(STYLE+"table-row-properties"):
        for key,target in (("row-height",heights),("min-row-height",minima)):
            if value := props.get(STYLE+key):
                styles[props.getparent().get(STYLE+"name")] = target,round(float(value[:-2])*units[value[-2:]])
    # LibreOffice writes bottom-up into loext:writing-mode and top-down
    # into style:writing-mode. Resolve the style on the actual cell.
    directions = {}
    for props in root.iter(STYLE+"table-cell-properties"):
        for key,value in props.attrib.items():
            if key.endswith("}writing-mode"):
                directions[props.getparent().get(STYLE+"name")] = value
    for t,table in enumerate(root.iter(TABLE+"table")):
        rows = table.findall(TABLE+"table-header-rows/"+TABLE+"table-row") + table.findall(TABLE+"table-row")
        for r,row in enumerate(rows):
            style = row.get(TABLE+"style-name")
            if style in styles:
                target,twips = styles[style]
                target.append([t,r,twips])
            col = 0
            for cell in row:
                count = int(cell.get(TABLE+"number-columns-repeated","1"))
                direction = directions.get(cell.get(TABLE+"style-name"))
                if direction:
                    writing.extend([t,r,x,direction] for x in range(col,col+count))
                if cell.tag==TABLE+"covered-table-cell":
                    covered.extend([t,r,x] for x in range(col,col+count))
                else:
                    width = int(cell.get(TABLE+"number-columns-spanned","1"))
                    height = int(cell.get(TABLE+"number-rows-spanned","1"))
                    if width>1 or height>1:
                        merges.append([t,r,col,width,height])
                col += count
    return dict(merges=merges, covered=covered, exact_twips=heights,
                minimum_twips=minima, writing=writing)


def cell_labels(paragraphs):
    # Clipping a fixed row changes the PDF, never the editable story.
    names = {"Axis","Tag","Edge","Seal","Cap","Cut","Hidden"}
    return [s for s in paragraphs if s in names]


def read_odt(path):
    with ZipFile(path) as package:
        root = ET.fromstring(package.read("content.xml"))
    def text(node):
        return "".join(node.itertext())
    bindings = {}
    for note in list(root.iter("{*}note")):
        paragraph = next(note.iterancestors("{*}p"))
        body = [text(p) for p in note.findall("{*}note-body/{*}p")]
        note.getparent().remove(note)
        anchor = text(paragraph).strip()
        assert anchor in writer_parallel.NOTES and anchor not in bindings, (path,anchor)
        bindings[anchor] = body
    headers = []
    for table in root.iter("{*}table"):
        labels = [text(row) for row in table.findall("{*}table-header-rows/{*}table-row")]
        headers.append(labels)
    rows = [m.group() for node in root.iter("{*}p") if (m:=re.match(r"[AB]\d{2}",text(node)))]
    missing,duplicates,reordered = writer_parallel.compare_series(rows,writer_parallel.ROWS.values())
    field_rows = sorted(text(next(node.iterancestors("{*}p")))[:3] for node in root.iter("{*}page-number"))
    labels = cell_labels(text(node) for node in root.iter("{*}p"))
    return dict(odt=digest(path), **odt_geometry(root), labels=labels, headers=headers, bindings=bindings, missing_rows=missing,
                duplicate_rows=duplicates, reordered_rows=reordered, page_fields=field_rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("soffice")
    parser.add_argument("folder",type=Path)
    parser.add_argument("--dotnet",default="dotnet")
    parser.add_argument("--require-match",action="store_true")
    args = parser.parse_args()
    folder = args.folder.resolve()
    manifest = json.loads((folder/"pagination.json").read_bytes())["sha256"]
    out = folder/"parallel-readback"
    out.mkdir()
    report = dict(result="incomplete", version=subprocess.check_output(
        [args.soffice,"--version"],timeout=30).decode().strip(), observations={})
    assert report["version"].startswith("LibreOffice ")
    record = out/"comparison.json"
    def save():
        record.write_text(json.dumps(report,indent=2),encoding="utf8")
    save()
    files = {}
    for stem,variant,data,print_case in cases(folder,manifest):
        path = out/(stem+"-"+variant+".docx")
        path.write_bytes(data)
        files[path]=print_case
    assert files and sum(files.values())==5*sum(map(len,PRINT.values()))
    with TemporaryDirectory(dir=folder.parent) as tmp:
        report["sdk"]=sdk(args.dotnet,Path(tmp),list(files))
        assert all(not check_sdk(r) and not r["strict"] for r in report["sdk"])
        save()
        convert(args.soffice,Path(tmp),out,list(files),output_format="odt")
        for path in files:
            obs=read_odt(path.with_suffix(".odt"))
            document,refs,definitions=read_note_parts(path.read_bytes(),3)
            obs["reference_ids"]=refs
            obs["definition_ids"]=list(definitions)
            obs["matches_numeric_order"]=(list(obs["bindings"].values())==
                                          [definitions[i] for i in sorted(definitions,key=int)])
            labels = cell_labels(node.text for node in document.iter(W+"t"))
            expected=dict(**docx_geometry(document),labels=labels,headers=header_text(document),bindings=writer_parallel.NOTES,
                          missing_rows=[],duplicate_rows={},reordered_rows=False,page_fields=sorted(writer_parallel.FIELDS))
            obs["differences"]=[k for k,want in expected.items() if obs[k]!=want]
            report["observations"][path.stem]=obs
        save()
        prints=[p for p,selected in files.items() if selected]
        failures=convert_parallel(args.soffice,Path(tmp),out,prints)
        report["timeouts"]=failures
        for path in prints:
            if path.name not in failures:
                obs=report["observations"][path.stem]
                pdf=obs["print"]=measure_nested(path,0,False)
                obs["differences"].extend("print."+k for k in nested_differences(pdf))
    different=sum(bool(v["differences"]) for v in report["observations"].values())
    report["result"]="incomplete" if failures else "different" if different else "matched"
    save()
    print("ODT observations",len(files),"differing cases",different,"PDF timeouts",list(failures))
    if failures:
        raise SystemExit(2)
    if args.require_match and different:
        raise SystemExit(1)


if __name__=="__main__":
    if not __debug__:
        raise RuntimeError("Table comparisons require assertions")
    main()
