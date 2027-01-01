"""Paragraph order, redline ownership and physical comment endpoints for D04."""
from datetime import datetime
from io import BytesIO
import json
from xml.etree import ElementTree as ET
from zipfile import ZipFile
from pathlib import Path
from writer_cases import TOOL, INSPECTOR, compare, digest, verify_file

W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
DATE = datetime.fromisoformat("2025-03-04T05:06:07+00:00")
TEXT = "Alpha Beta Gamma North East South West Parent Child Sibling Next Leaf Last End".split()
TYPES = ["body"]*3 + ["A1"]*2 + ["B1"]*2 + ["list 0","list 1","list 1","list 0","list 1","list 0","body"]
BREAKS = {0:"del", 1:"ins", 3:"del", 5:"ins", 7:"del", 9:"ins"}
COMMENTS = {
    "Across paragraphs": ("Alex", 0, 2, 1, 2),
    "Across cells": ("Blair", 3, 2, 5, 3),
    "Two levels": ("Chen", 9, 3, 10, 2),
    "Child range": ("Alex", 8, 3, 8, 4),
}


FAMILIES = ("boundaries", "transitions", "edges")
MODES = ("saved", "partial", "accepted", "rejected")


def inputs(family):
    return [f"review-{family}.docx", *[f"{family}-{mode}.docx" for mode in MODES]]


def expected(family, mode, missing=False, control=False):
    assert mode in ("source", "control", *MODES)
    if family == "boundaries":
        texts, kinds, marks, notes = TEXT, TYPES, BREAKS, COMMENTS
        joins = {"partial": {7}, "accepted": {0, 3, 7}, "rejected": {9} if missing else {1, 5, 9}}.get(mode, set())
        omitted = {1, 5} if missing else set()
    elif family == "transitions":
        assert not missing
        texts = "Intro First Second Child Tail Lead Solo Middle Last After End".split()
        kinds = ["body","list 0","list 0","list 1","body","body","list 0","body","list 0","body","body"]
        marks = {0:"del", 3:"ins", 5:"ins", 8:"del"}
        notes = {"Opening":("Alex",0,2,1,2), "Child to tail":("Blair",3,2,4,2),
                 "One item":("Chen",5,2,6,2), "Closing":("Alex",8,2,9,2)}
        joins = {"partial":{0}, "accepted":{0,8}, "rejected":{3,5}}.get(mode, set())
        omitted = set()
    else:
        assert family == "edges"
        texts = "Before East West After End".split()
        kinds = ["body","A1","B1","body","body"]
        marks = {0:"del", 1:"del", 2:"ins", 3:"ins"}
        notes = {"Into table":("Chen",0,2,1,2), "Out of table":("Alex",2,2,4,2)}
        # Only the mark after the table can join two paragraphs.
        joins = {3} if mode == "rejected" else set()
        omitted = {0} if mode == "partial" else set()
        if missing:
            omitted.update((0, 1, 2))
            del notes["Out of table"]

    paragraphs, locations, breaks = [], [], []
    for i, (kind, text) in enumerate(zip(kinds, texts, strict=True)):
        if i-1 not in joins:
            paragraphs.append([kind, ""])
        locations.append((len(paragraphs)-1, len(paragraphs[-1][1])))
        paragraphs[-1][1] += text
        if i in marks and mode not in ("accepted","rejected") and i not in joins and i not in omitted:
            breaks.append([len(paragraphs)-1, marks[i]])
    def point(index, offset):
        p, prefix = locations[index]
        return [p, prefix + offset]

    ranges = {} if control else {
        name: [author, point(a, x), point(b, y)] for name, (author, a, x, b, y) in notes.items()
    }
    return paragraphs, breaks, ranges


def stamp(element):
    value = element.get(W+"date")
    assert value and datetime.fromisoformat(value.replace("Z","+00:00")) == DATE


def check(data, name, *, missing=False, control=False):
    family, mode = Path(name).stem.split("-", 1)
    if family == "review":
        family, mode = mode, "source"
    tree, breaks, comments = expected(family, mode, missing, control)
    with ZipFile(BytesIO(data)) as z:
        body = ET.fromstring(z.read("word/document.xml")).find(W+"body")
        rels = ET.fromstring(z.read("word/_rels/document.xml.rels"))
        links = [r for r in rels if r.get("Type","").endswith("/comments")]
        assert len(links) == int(bool(comments))
        records = {}
        if comments:
            target = links[0].get("Target")
            assert target in ("feedback.xml", "comments.xml")
            for c in ET.fromstring(z.read("word/"+target)).findall(W+"comment"):
                key = c.get(W+"id")
                assert key and key not in records
                stamp(c)
                records[key] = ("".join(t.text or "" for t in c.iter(W+"t")), c.get(W+"author"))
    assert len(records) == len(comments)
    tables = body.findall(W+"tbl")
    if family == "transitions":
        assert not tables
        cells = {}
    else:
        assert len(tables) == 1
        rows = tables[0].findall(W+"tr")
        assert len(rows) == 1
        row = rows[0].findall(W+"tc")
        assert len(row) == 2 and all(s.get(W+"val") == "1" for s in tables[0].iter(W+"gridSpan"))
        cells = {p:cell for cell, tc in zip(["A1", "B1"], row) for p in tc.findall(W+"p")}
    observed, marks, ids, edges = [], [], set(), {}
    for i, p in enumerate(body.iter(W+"p")):
        level = p.find("./{*}pPr/{*}numPr/{*}ilvl")
        kind = cells.get(p, "body" if level is None else "list "+level.get(W+"val"))
        text = ""
        for elem in p.iter():
            tag = elem.tag.removeprefix(W)
            if tag == "t":
                text += elem.text or ""
            if tag in ("ins", "del"):
                assert elem in p.findall("./{*}pPr/{*}rPr/{*}"+tag)
                assert elem.get(W+"author") == "Alex"
                stamp(elem)
                key = elem.get(W+"id")
                assert key and key not in ids
                ids.add(key)
                marks.append([i, tag])
            if tag in ("commentRangeStart", "commentRangeEnd", "commentReference"):
                key = elem.get(W+"id")
                assert key in records
                edges.setdefault(key, []).append([tag, [i, len(text)]])
        observed.append([kind,text])
    assert observed == tree, (name, observed, tree)
    assert marks == breaks, (name, marks, breaks)
    assert edges.keys() == records.keys()
    assert {t for t, _ in records.values()} == comments.keys()
    for key, (title, author) in records.items():
        who, start, end = comments[title]
        assert author == who
        assert edges[key] == [["commentRangeStart",start],["commentRangeEnd",end],["commentReference",end]], (name,title,edges[key])
    return dict(tree=tree, changes=marks, comments=comments)


def uno(family, mode, missing, control):
    paragraphs, breaks, comments = expected(family, mode, missing, control)
    tree = []
    for k, text in paragraphs:
        if tree and k in ("A1", "B1") and tree[-1][0] == k:
            tree[-1][1] += "\n" + text
        else:
            tree.append([k, text])
    def span(start, end):
        i, a = start
        j, b = end
        return "\n".join(paragraphs[n][1][a if n==i else 0:b if n==j else None] for n in range(i, j+1))
    return dict(tree=tree, changes=[["Delete" if kind == "del" else "Insert","Alex","\n",[2025,3,4,5,6,7]]
                                   for _,kind in breaks], comments={k:[who,span(a,b)] for k,(who,a,b) in comments.items()})


def verify(folder):
    report = json.loads((folder/"boundaries-evidence.json").read_bytes())
    assert report["version"] and report["os"]
    for field, name in [("observer","writer_boundaries.py"), ("snapshot","writer_review.py"), ("driver","writer_downloads.py"),
                        ("runner","check-writer-revisions-lo.py")]:
        assert report[field+"_sha256"] == digest(INSPECTOR.with_name(name))
    assert report["cases"].keys() == set(FAMILIES)
    assert (folder/"boundaries-control.docx").read_bytes() == TOOL["boundaries"](comments=False)
    differences = {}
    for family, entries in report["cases"].items():
        source = f"review-{family}.docx"
        generator = {"boundaries": None, "transitions": "lists", "edges": "edges"}[family]
        generated = TOOL["boundaries"](transitions=generator)
        assert (folder/source).read_bytes() == (Path(__file__).parent/"fixtures"/source).read_bytes() == generated
        modes = {"source", *MODES}
        if family == "boundaries":
            modes.add("control")
        assert entries.keys() == modes
        for mode, case in entries.items():
            original = folder / (source if mode == "source" else f"{family}-{mode}.docx")
            assert digest(original) == case["sha256"]
            control = mode == "control"
            check(original.read_bytes(), original.name, control=control)
            standard = uno(family, mode, False, control)
            # Accept only the two previously measured LibreOffice loss patterns.
            alternative = not control and (family == "edges" or
                                           family == "boundaries" and mode in ("source", "saved", "partial"))
            missing = False
            if alternative and case["before"] != standard:
                reduced = uno(family, mode, True, False)
                missing = case["before"] == reduced
                if missing:
                    standard = reduced
            compare(standard, case["before"], file=original.name, action="Open", stage="open")
            if missing:
                if family == "boundaries":
                    differences[mode] = ["Beta", "South"]
                else:
                    edges = [] if mode in ("accepted","rejected") else ["East","West"]
                    if mode in ("source","saved"):
                        edges.insert(0,"Before")
                    report.setdefault("table_differences", {})[mode] = dict(
                        missing_marks=edges, missing_comments=["Out of table"])
            actions = {"Accept","Reject"} if mode in ("source","control","saved") else set()
            if mode == "source" and family != "edges":
                actions.add("Individual")
            assert case["outcomes"].keys() == actions
            for action, outcome in case["outcomes"].items():
                result = {"Accept":"accepted","Reject":"rejected","Individual":"partial"}[action]
                saved = folder / f"lo-{family}-{mode}-{action}.docx"
                compare(dict(uno(family,result,missing,control),sha256=digest(saved)), outcome,
                        file=saved.name, action=action, stage="reopen")
                check(saved.read_bytes(), f"{family}-{result}.docx", missing=missing, control=control)
    report["missing_inserted_separators"] = differences
    return report


if __name__ == "__main__":
    import sys
    result = verify_file(Path(sys.argv[1]), "boundaries", verify)
    print("LibreOffice missing inserted separators:", result["missing_inserted_separators"])
    print("LibreOffice table differences:", result.get("table_differences", {}))
