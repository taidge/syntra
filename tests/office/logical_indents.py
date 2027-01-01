"""Recompute logical paragraph geometry from browser boxes, HTML, DOCX and PDF."""
from copy import deepcopy
from hashlib import sha256
from io import BytesIO

from zipfile import ZipFile, ZipInfo
from pathlib import Path
from tempfile import TemporaryDirectory
import json
import subprocess
import sys
from lxml import html
import pymupdf

from browser_inputs import BROWSERS, FIXTURES
from repacked_pages import convert, digest, labels

TEXT = ["BaseL", "BaseR", "LeadL", "LeadREdit", "TailR", "TailL", "Zero", "First"]
RTL = {1, 3, 4, 6, 7}
RIGHT = {1, 3, 5, 6, 7}
# Physical left and right margins for both writing directions.
MARGINS = [("0pt", "0pt"), ("0pt", "0pt"), ("2.5em", "12pt"), ("12pt", "2.5em"),
           ("1.25em", "18pt"), ("18pt", "1.25em"), ("-0.5em", "0em"), ("1em", "3em")]


def dom(rows, edited):
    assert [row["text"] for row in rows] == (TEXT if edited else [s.removesuffix("Edit") for s in TEXT])
    left, right = rows[0]["left"], rows[1]["right"]
    assert right > left
    for i, row in enumerate(rows):
        em = row["em"]
        assert 4 < em < 100
        assert row["dir"] == ("rtl" if i in RTL else "ltr")
        assert row["align"] == ("right" if i in RIGHT else "left")
        a, b = (float(s[:-2]) * (em if s.endswith("em") else 4/3) for s in MARGINS[i])
        assert abs(row["left"]-left-a) < .3 and abs(right-row["right"]-b) < .3, row
        assert row["last"] > row["first"]
        edge = right-row["last"] if i in RIGHT else row["first"]-left
        expected = (b if i in RIGHT else a) - (.75*em if i == 7 else 0)
        assert abs(edge-expected) < 1, row


def pdf(data, *, native=False, edited=True):
    with pymupdf.open(stream=data, filetype="pdf") as file:
        assert len(file) == 1
        spans = [s for b in file[0].get_text("dict")["blocks"] for line in b.get("lines", [])
                 for s in line["spans"] if s["text"].strip()]
        assert [s["text"].strip() for s in spans] == ([s.removesuffix("Edit") for s in TEXT] if not edited else TEXT)
        left, right = spans[0]["bbox"][0], spans[1]["bbox"][2]
        assert right > left
        offsets = []
        for i, s in enumerate(spans):
            edge = right-s["bbox"][2] if i in RIGHT else s["bbox"][0]-left
            expected = s["size"] * [0, 0, 2.5, 2.5, 1.25, 1.25, 0, 2.25][i]
            if not native:
                assert abs(edge-expected) < 1, (s["text"], edge, expected)
            offsets.append(round(edge, 2))
        return offsets


def native_inputs(office):
    # Independent one-field changes isolate precedence and hanging behavior.
    source = (FIXTURES / "strict-logical.docx").read_bytes()
    yield "base", source
    yield "edited", (office/"strict-logical-edited.docx").read_bytes()
    for label, before, after in (
        ("no-fixed", b' w:start="900"', b''),
        ("no-zero", b' w:startChars="0"', b''),
        ("one-char", b'w:startChars="0"', b'w:startChars="100"'),
        ("no-hanging", b' w:hangingChars="75"', b''),
        ("fixed-hanging", b'w:hangingChars="75"', b'w:hanging="150"'),
    ):
        buf = BytesIO()
        with ZipFile(BytesIO(source)) as src, ZipFile(buf, "w") as dest:
            for name in src.namelist():
                data = src.read(name)
                if name == "word/document.xml":
                    assert data.count(before) == 1
                    data = data.replace(before, after)
                item = ZipInfo(name)
                item.create_system = 0
                dest.writestr(item, data)
        yield label, buf.getvalue()


def observations(office):
    folder = office/"logical-native"
    results = {}
    for label, source in native_inputs(office):
        assert (folder/(label+".docx")).read_bytes() == source
        data = (folder/(label+".pdf")).read_bytes()
        offsets = pdf(data, native=True, edited=label == "edited")
        results[label] = dict(input_sha256=sha256(source).hexdigest(), pdf_sha256=sha256(data).hexdigest(),
                              offsets_pt=offsets)
    baseline = results["base"]["offsets_pt"]
    for label, row in results.items():
        row["change_pt"] = [round(x-y, 2) for x,y in zip(row["offsets_pt"], baseline, strict=True)]
        if label not in ("base", "edited"):
            changed = 7 if "hanging" in label else 6
            assert all(abs(x) < 1 for i,x in enumerate(row["change_pt"]) if i != changed), label
    return results


def probe(soffice, office):
    folder = office/"logical-native"
    folder.mkdir()
    copies = []
    for label, source in native_inputs(office):
        path = folder/(label+".docx")
        path.write_bytes(source)
        copies.append(path)
    with TemporaryDirectory(dir=office.parent) as tmp:
        convert(soffice, Path(tmp), folder, copies)
    version = subprocess.check_output([soffice, "--version"], timeout=30).decode().strip()
    report = dict(version=version, script=digest(Path(__file__)), files=observations(office))
    (folder/"results.json").write_text(json.dumps(report, indent=2), encoding="utf8")
    for key, item in report["files"].items():
        print(key, item["offsets_pt"])


def verify(office, reports):
    import writer_logical
    browsers = {}
    for _, project, report, files in reports:
        browser = BROWSERS[project]
        assert browser not in browsers and report["browser"] == browser and report["browser_version"]
        assert files.keys() == {"strict-logical-edited.docx", "logical.html", "logical.pdf"}
        stages = report["stages"]
        assert stages.keys() == {"initial", "reopened", "html"}
        for phase, rows in stages.items():
            dom(rows, phase != "initial")
        paragraphs = html.fromstring(files["logical.html"]).xpath("//p")
        assert [p.text_content() for p in paragraphs] == TEXT
        for i, p in enumerate(paragraphs):
            left, right = MARGINS[i]
            start, end = (right, left) if i in RTL else (left, right)
            assert f"margin-block:0pt 0pt;margin-inline:{start} {end};" in p.get("style", ""), p.get("style")
        writer_logical.check(files["strict-logical-edited.docx"])
        browsers[browser] = dict(version=report["browser_version"], stages=stages, offsets_pt=pdf(files["logical.pdf"]),
                                 sha256={k:sha256(v).hexdigest() for k,v in files.items()})
    assert set(browsers) == set(BROWSERS.values())
    source = "strict-logical.docx"
    original, moved = [pdf((office/"repacked-pages"/(name+".pdf")).read_bytes(),native=True, edited=False) for name in labels(source)]
    native = json.loads((office/"logical-native/results.json").read_bytes())
    assert native["version"] == json.loads((office/"repacked-pages.json").read_bytes())["version"]
    assert native["script"] == digest(Path(__file__))
    assert native["files"] == observations(office)
    assert original == moved == native["files"]["base"]["offsets_pt"]
    return dict(browsers=browsers, libreoffice=native,
                source_sha256=sha256((FIXTURES/source).read_bytes()).hexdigest())


def controls(reports):
    shift = deepcopy(reports)
    shift[0][2]["stages"]["reopened"][3]["right"] += 4
    stale = deepcopy(reports)
    stale[0][2]["stages"]["html"] = stale[0][2]["stages"]["initial"]
    wrong = deepcopy(reports)
    data = wrong[0][3]["logical.html"]
    wrong[0][3]["logical.html"] = data.replace(b"2.5em", b"54pt")
    def change_docx(before, after):
        changed = deepcopy(reports)
        files = changed[0][3]
        filename = "strict-logical-edited.docx"
        altered = BytesIO()
        with ZipFile(BytesIO(files[filename])) as src, ZipFile(altered, "w") as dest:
            for part in src.namelist():
                data = src.read(part)
                if part == "word/document.xml":
                    assert before in data
                    data = data.replace(before, after, 1)
                dest.writestr(part, data)
        files[filename] = altered.getvalue()
        return verify, changed

    missing = deepcopy(reports)
    with pymupdf.open(stream=missing[0][3]["logical.pdf"], filetype="pdf") as doc:
        page = doc[0]
        box, = page.search_for("LeadREdit")
        page.add_redact_annot(box)
        page.apply_redactions()
        missing[0][3]["logical.pdf"] = doc.tobytes()
    return {"logical-character-side": change_docx(b'leftChars="250"', b'rightChars="250"'),
            "logical-zero-lost": change_docx(b' w:leftChars="0"', b''),
            "logical-spurious-reset": change_docx(b'<w:jc ', b'<w:ind w:left="0"/><w:jc '),
            "logical-pdf-omission": (verify, missing),
            "logical-end-swap": (verify, shift), "logical-stale-html": (verify, stale),
            "logical-distance": (verify, wrong)}


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Logical indent checks require assertions")
    probe(sys.argv[1], Path(sys.argv[2]).resolve(strict=True))
