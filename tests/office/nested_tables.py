"""Verify nested Writer tables independently in the editor, DOCX and printed pages."""
from collections import Counter
from copy import deepcopy
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

from browser_inputs import BROWSERS
from writer_readback import SCRIPTS, digest, readback

TABLES = {"X": (12, 3900), "A": (33, 1700), "C": (24, 1450), "B": (20, 1700)}
NESTED = {("X", 4): "AB", ("A", 9): "C"}
W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"


def source():
    import writer_folios
    return writer_folios.source("folio-tables")


def sha(raw):
    return sha256(raw).hexdigest()


def title(name, edited):
    return name + "00" + ("!" if edited and name == "C" else "")


def document(raw):
    with ZipFile(BytesIO(raw)) as archive:
        body = ET.fromstring(archive.read("word/document.xml")).find(W+"body")
    assert [e.tag for e in body] == [W+t for t in ("tbl", "p", "sectPr")]
    assert body.find(".//"+W+"br") is None
    assert len(list(body.iter(W+"tbl"))) == 4

    def text(node):
        return "".join(t.text or "" for t in node.iter(W+"t"))

    def fields(node):
        return [f.attrib[W+"instr"].strip() for f in node.iter(W+"fldSimple")]

    def grid(table, name):
        count, width = TABLES[name]
        assert [int(c.attrib[W+"w"]) for c in table.find(W+"tblGrid")] == [width]*2
        rows = table.findall(W+"tr")
        assert len(rows) == count
        for i, row in enumerate(rows):
            headers = row.findall(W+"trPr/"+W+"tblHeader")
            assert [h.get(W+"val", "1") for h in headers] == (["1"] if i < 2 else [])
            cells = row.findall(W+"tc")
            nested = NESTED.get((name, i))
            assert len(cells) == (1 if nested == "C" else 2)
            for j, cell in enumerate(cells):
                span = cell.find(W+"tcPr/"+W+"gridSpan")
                assert (int(span.attrib[W+"val"]) if span is not None else 1) == 2 // len(cells)
                merges = cell.findall(W+"tcPr/"+W+"vMerge")
                expected = ["restart" if not i else "continue"] if not j and i < 3 else []
                assert [m.get(W+"val", "continue") for m in merges] == expected
                if nested:
                    child = nested[j]
                    blocks = list(cell)[1:]
                    assert [b.tag for b in blocks] == [W+"p", W+"tbl", W+"p"]
                    assert [text(blocks[k]) for k in (0, 2)] == ["Start"+child, "End"+child]
                    grid(blocks[1], child)
                else:
                    key = f"{name}{i:02}"
                    label = title(name, True) if not i else "" if i < 3 else key
                    value = name+"Head"+str(i) if i < 2 else key+"="
                    assert text(cell) == (value if j else label), (name, i, j, text(cell))
                    assert fields(cell) == (["PAGE"] if j and i >= 2 else [])
    grid(body[0], "X")
    assert text(body[1]) == "Total=" and fields(body[1]) == ["NUMPAGES"]
    assert fields(body) == ["PAGE"]*79 + ["NUMPAGES"]


def editor(sample, edited):
    assert sample["issues"] == [] and sample["key"] == title("C", edited)
    rows, copies, count = sample["rows"], sample["copies"], sample["count"]
    assert rows.keys() == copies.keys() == TABLES.keys()
    assert rows["X"][0] == 1 and rows["X"][-1] <= count <= rows["X"][-1]+1
    for name, (size, _) in TABLES.items():
        pages = rows[name]
        assert len(pages) == size and pages[0] == pages[1] == pages[2] < pages[-1]
        assert copies[name] == list(range(pages[0]+1, pages[-1]+1))
        previous = 1
        for i, page in enumerate(pages):
            children = NESTED.get((name, i))
            if children:
                assert page == 0
                for child in children:
                    assert previous <= rows[child][0] < rows[child][-1] <= pages[i+1]
            else:
                assert type(page) is int and previous <= page <= count
                previous = page
    assert rows["B"][-1] < rows["A"][-1]


def printed(raw, edited, *, libreoffice=False):
    # Reconstruct table ranges from row markers, never from the headers under test.
    with pymupdf.open(stream=raw, filetype="pdf") as pdf:
        pages = []
        for page in pdf:
            assert abs(page.rect.width-480) <= 1 and abs(page.rect.height-360) <= 1
            words = page.get_text("words")
            pix = page.get_pixmap(colorspace=pymupdf.csGRAY)
            samples = pix.samples_mv
            for x0, y0, x1, y1, word, *_ in words:
                assert 0 <= x0 < x1 <= page.rect.width
                if word.startswith("Top"):
                    assert 0 < y0 < y1 < 60
                elif word.startswith("Bottom"):
                    assert 300 < y0 < y1 < page.rect.height
                else:
                    assert 59 <= y0 < y1 <= 301, (page.number+1, word, y0, y1)
                left, right = int(x0)+1, int(x1)
                ink = sum(pixel < 150 for y in range(int(y0)+1, int(y1))
                          for pixel in samples[y*pix.stride+left:y*pix.stride+right])
                assert ink >= len(word)*2, (page.number+1, "hidden", word)
            pages.append(Counter(w[4] for w in words))
    count = len(pages)
    expected = [Counter([f"Top{i}", f"Bottom{i}"]) for i in range(1, count+1)]
    expected[-1][f"Total={count}"] += 1

    def locate(word):
        matches = [i for i, words in enumerate(pages, 1) if word in words]
        assert len(matches) == 1, (word, matches)
        expected[matches[0]-1][word] += 1
        return matches[0]

    missing, ranges, rows = {}, {}, {}
    for name, (size, _) in TABLES.items():
        positions = {}
        for i in range(2, size):
            if (name, i) in NESTED:
                continue
            key = f"{name}{i:02}"
            if i > 2:
                page = locate(key)
            else:
                matches = [n for n, words in enumerate(pages, 1) if key+"="+str(n) in words]
                assert len(matches) == 1, (key, matches)
                page = matches[0]
            expected[page-1][key+"="+str(page)] += 1
            positions[i] = page
        assert list(positions.values()) == sorted(positions.values())
        rows[name] = positions
        first, last = positions[2], positions[size-1]
        assert first < last
        ranges[name] = [first, last]
        for n in range(first, last+1):
            labels = [title(name, edited), name+"Head0", name+"Head1"]
            if libreoffice and name in ("A", "C") and n > first and not any(k in pages[n-1] for k in labels):
                missing.setdefault(name, []).append(n)
            else:
                expected[n-1].update(labels)
    for (parent, i), children in NESTED.items():
        for child in children:
            first, last = ranges[child]
            assert rows[parent][i-1] <= locate("Start"+child) <= first
            assert last <= locate("End"+child) <= rows[parent][i+1]
    for n, (want, got) in enumerate(zip(expected, pages), 1):
        assert got == want and sum(got.values()) > 2, (n, want-got, got-want)
    return dict(sha256=sha(raw), pages=count, ranges=ranges, missing_headers=missing)


def verify(reports):
    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        stages = report["stages"]
        assert set(stages) == {"original", "edited", "reloaded", "reopened"}
        assert stages["edited"] == stages["reloaded"] == stages["reopened"]
        editor(stages["original"], False)
        editor(stages["edited"], True)
        assert set(files) == {"tables-saved.docx", "tables-original.pdf", "tables-edited.pdf"}
        data = files["tables-saved.docx"]
        document(data)
        pdf = {stage: printed(files["tables-"+stage+".pdf"], stage == "edited")
               for stage in ("original", "edited")}
        browsers[browser] = dict(report, pdf=pdf, sha256=sha(data))
    assert set(browsers) == set(BROWSERS.values())
    return dict(source_sha256=sha(source()), browsers=browsers)


def collect(folder, reports, uno_python, soffice):
    files = {"original": source()}
    for _, project, _, attachments in reports:
        files[BROWSERS[project]+"-edited"] = attachments["tables-saved.docx"]
    observed = readback(folder, files, "breaks", uno_python, soffice)
    assert observed["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
    assert observed["cases"].keys() == {stem+"-Open" for stem in files}
    cases = {}
    for stem, data in files.items():
        name = stem+"-Open"
        case = observed["cases"][name]
        assert case["sha256"] == sha(data)
        pdf = (folder/(name+".pdf")).read_bytes()
        assert case["pdf_sha256"] == sha(pdf)
        edited = stem != "original"
        for stage in ("before", "after"):
            assert not case[stage]["changes"]
            cells = dict(case[stage]["tree"])
            assert cells["A1"] == "X00" and cells["B2"] == "XHead1"
            assert title("C", edited) in cells["A5"].split()
            assert "BHead0" in cells["B5"].split()
        cases[stem] = dict(docx_sha256=sha(data), **printed(pdf, edited, libreoffice=True))
    return dict(version=observed["version"], validator_sha256=digest(Path(__file__)), cases=cases,
                differences=[k for k,c in cases.items() if c["missing_headers"]])


def controls(reports):
    missing, shifted, stale, original, lost, merged, pdf = (deepcopy(reports) for _ in range(7))
    missing[0][2]["stages"]["original"]["copies"]["C"].pop()
    shifted[0][2]["stages"]["original"]["rows"]["B"][3] = 0
    stale[0][2]["stages"]["reopened"]["key"] = "C00"
    original[0][3]["tables-saved.docx"] = source()
    for bad, tag in ((lost, b"<w:tblHeader/>"), (merged, b"<w:vMerge/>")):
        files = bad[0][3]
        buf = BytesIO()
        with ZipFile(BytesIO(files["tables-saved.docx"])) as src, ZipFile(buf, "w") as out:
            for key in src.namelist():
                data = src.read(key)
                if key == "word/document.xml":
                    assert data.count(tag) == 8
                    parts = data.split(tag, 5)
                    data = tag.join(parts[:5]) + parts[5]
                out.writestr(key, data)
        files["tables-saved.docx"] = buf.getvalue()
    pdf[0][3]["tables-edited.pdf"] = pdf[0][3]["tables-original.pdf"]
    hidden = deepcopy(reports)
    files = hidden[0][3]
    with pymupdf.open(stream=files["tables-edited.pdf"], filetype="pdf") as doc:
        page = doc[1]
        [box] = page.search_for("XHead0")
        page.draw_rect(box, color=None, fill=(1, 1, 1))
        files["tables-edited.pdf"] = doc.tobytes()
    for label, bad in (("hidden", hidden), ("copy", missing), ("row", shifted), ("edit", stale), ("original", original),
                       ("header", lost), ("merge", merged), ("pdf", pdf), ("browser", reports[1:])):
        try:
            verify(bad)
        except AssertionError as exc:
            if label == "hidden":
                assert exc.args == ((2, "hidden", "XHead0"),), exc
            yield "nested-table-" + label
        else:
            raise AssertionError("Accepted invalid nested table evidence " + label)


if __name__ == "__main__":
    import argparse
    import json

    parser = argparse.ArgumentParser(description="Check a Word PDF of the nested tables fixture")
    parser.add_argument("sample", choices=["original.docx", "chromium-edited.docx", "firefox-edited.docx"])
    parser.add_argument("pdf", type=Path)
    args = parser.parse_args()
    print(json.dumps(printed(args.pdf.read_bytes(), args.sample != "original.docx")))
