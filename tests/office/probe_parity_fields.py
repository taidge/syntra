"""D02. Separate physical, logical and section page counters around parity sheets."""
import argparse
from io import BytesIO
import json
from pathlib import Path
import posixpath
import subprocess
import sys
from typing import NamedTuple
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET
from zipfile import ZipFile

import pymupdf

import print_probes
from probe_list_tabs import pack, set_grid
from repacked_pages import FIXTURES, convert, digest
from schema.verify import check_sdk, sdk

sys.path.insert(0, str(FIXTURES.parent))
import writer_folios as folios


# break, omit page one, restart, blank sheet, physical total, next two labels
CASES = {
    "body": ("oddPage", False, False, 4, 6, ((7, "vii"), (8, "viii"))),
    "body-short": ("oddPage", True, False, None, 4, ((5, "v"), (6, "vi"))),
    "odd": ("oddPage", False, False, 4, 6, ((7, "vii"), (8, "viii"))),
    "odd-short": ("oddPage", True, False, None, 4, ((5, "v"), (6, "vi"))),
    "even": ("evenPage", False, False, None, 5, ((6, "vi"), (7, "vii"))),
    "even-short": ("evenPage", True, False, 3, 5, ((6, "vi"), (7, "vii"))),
    "odd-restart": ("oddPage", False, True, 4, 6, ((11, "xi"), (12, "xii"))),
}


class TabPlan(NamedTuple):
    grid: int = 0
    leader: str | None = None
    rtl: bool = False


TABS = {
    "running-leader": TabPlan(leader="dot"),
    "running-mid": TabPlan(leader="middleDot"),
    "running-hyphen": TabPlan(leader="hyphen"),
    "running-thin": TabPlan(leader="underscore"),
    "running-heavy": TabPlan(leader="heavy"),
    "running-rtl": TabPlan(rtl=True),
    "running-grid64": TabPlan(grid=64),
    "running-grid72": TabPlan(grid=72),
}
NAMES = (*CASES, *TABS)


def tab_source(plan):
    grid, leader, rtl = plan
    with ZipFile(BytesIO(source("body-short"))) as package:
        parts = {name: package.read(name) for name in package.namelist()}
    w = "{"+folios.W+"}"
    root = ET.fromstring(parts["word/Head.xml"])
    props = root.find(f"{w}p/{w}pPr")
    stops = props.find(w+"tabs")
    stops.remove(stops[0])
    title = root.find(w+"p")
    mixed, complex_run = title.findall(w+"r")[1:3]
    mixed.find(w+"t").text = "North"
    title.remove(complex_run)
    if grid:
        props.remove(stops)
        set_grid(parts, grid * 20)
    elif rtl:
        props.insert(1, ET.Element(w+"bidi"))
        # Word mirrors left alignment to the start of a bidi paragraph.
        for stop, pos in zip(stops, ("1800","4200"), strict=True):
            stop.attrib.update({w+"val":"left", w+"pos":pos})
    else:
        stops[0].attrib.update({w+"val":"left", w+"pos":"1800"})
        stops[1].attrib.update({w+"val":"decimal", w+"pos":"4200", w+"leader":leader})
        next(t for t in root.iter(w+"t") if t.text == "East").text = "18.50"
    parts["word/Head.xml"] = ET.tostring(root)
    return pack(parts)


def source(name):
    if name in TABS:
        return tab_source(TABS[name])
    kind, short, restart, *_ = CASES[name]
    if name.startswith("body"):
        return folios.source("folio-body", omit_first=short)
    return folios.source("folio-fields", following=kind, omit_first=short, restart=restart)


def expected(name, edited=False):
    _, short, _, blank, total, labels = CASES[name]
    first = ["Second", "Third"] if short else ["First", "Second", "Third"]
    pages = [(f"P[{roman}]/{total}-S{len(first)}!", text, f"F{i}+{roman.lower()}.")
             for i, (text, roman) in enumerate(zip(first, ("III", "IV", "V")), 3)]
    if blank:
        assert len(pages) + 1 == blank
        pages.append(None)
    pages.extend((f"P[{n}]/{total}-S2!", body, f"F{n}+{roman}.")
                 for (n, roman), body in zip(labels, ("Fourth", "Fifth"), strict=True))
    if name.startswith("body"):
        def update(text):
            if text == "Second":
                return ("Second/!" if edited else "Second/")+f"{total:02d}"
            if text == "Fourth":
                return "Fourth/"+("IV" if short else "VI")
            return text
        pages = [(s[0], update(s[1]), s[2]) if s else None for s in pages]
    assert len(pages) == total
    return pages


def inspect(path, name):
    with pymupdf.open(path) as pdf:
        observation = folios.check_pages(pdf, expected(name), False, fields=True, bands=name.startswith("body"))
    return dict(sha256=digest(path), **observation)


def check_saved(doc, edited=False):
    w = "{"+folios.W+"}"
    body, cell = list(doc.iter(w+"fldSimple"))
    for tag, code in [(body, r'NUMPAGES \# "00"'), (cell, r"NUMPAGES \* ROMAN")]:
        assert tag.attrib[w+"instr"].strip() == code and tag.get(w+"dirty") == "true"
        assert not list(tag.iter(w+"t")), "saved field retained a cached result"
    bold = body.find(f"{w}r/{w}rPr/{w}b")
    assert bold is not None and bold.get(w+"val", "true") in ("1", "on", "true")
    assert not list(doc.iter(w+"instrText"))
    for path, field, label in (
        (f"{w}body/{w}p", body, "Second/!" if edited else "Second/"),
        (f".//{w}tc/{w}p", cell, "Fourth/"),
    ):
        paragraph = doc.find(f"{path}[{w}fldSimple]")
        assert paragraph is not None and paragraph[-1] is field
        assert "".join(t.text or "" for t in paragraph.iter(w+"t")) == label


def saved_controls(path):
    from copy import deepcopy
    with ZipFile(path) as package:
        parts = check_bands(package)
        original = parts["document"]
    check_saved(original)
    w = "{"+folios.W+"}"
    for case in ("misplaced", "not-bold", "stale-cache"):
        doc = deepcopy(original)
        paragraph = doc.find(f"{w}body/{w}p[{w}fldSimple]")
        field = paragraph[-1]
        run = field.find(w+"r")
        if case == "misplaced":
            paragraph.remove(field)
            paragraph.insert(1, field)
        elif case == "not-bold":
            run.find(f"{w}rPr/{w}b").set(w+"val", "0")
        else:
            ET.SubElement(run, w+"t").text = "997"
        try:
            check_saved(doc)
        except AssertionError:
            yield "body-count-"+case
        else:
            raise AssertionError("Invalid count field accepted: " + case)

    for case in ("collapsed-header", "footer-offset", "hanging-indent", "shifted-stop",
                 "wrong-stop-kind", "missing-tab", "lost-bar", "wrong-face", "wrong-cs-size", "fixed-minimum-line", "count-result-color"):
        changed = deepcopy(parts)
        if case == "collapsed-header":
            header = changed["header"]
            header[0].extend(header[1].findall(w+"r"))
            header.remove(header[1])
        elif case == "footer-offset":
            list(changed["document"].iter(w+"pgMar"))[-1].set(w+"footer", "720")
        elif case == "hanging-indent":
            changed["header"].find(f".//{w}ind").set(w+"hanging", "0")
        elif case == "shifted-stop":
            changed["header"].find(f".//{w}tabs/{w}tab").set(w+"pos", "2500")
        elif case == "wrong-stop-kind":
            changed["header"].find(f".//{w}tabs/{w}tab").set(w+"val", "left")
        elif case == "missing-tab":
            run = changed["header"].find(f".//{w}r[{w}tab]")
            run.remove(run.find(w+"tab"))
        elif case == "lost-bar":
            changed["footer"].find(f".//{w}tabs/{w}tab").set(w+"val", "left")
        elif case == "wrong-face":
            run, = [r for r in changed["header"][0].findall(w+"r") if r.findtext(w+"t") == "NΩ文"]
            run.find(f"{w}rPr/{w}rFonts").set(w+"hAnsi", "Arial")
        elif case == "wrong-cs-size":
            changed["header"].find(f".//{w}szCs").set(w+"val", "24")
        elif case == "fixed-minimum-line":
            changed["footer"][1].find(f"{w}pPr/{w}spacing").set(w+"lineRule", "exact")
        else:
            list(changed["header"].iter(w+"color"))[-1].set(w+"val", "000000")
        try:
            check_band_parts(changed)
        except AssertionError:
            yield "running-" + case
        else:
            raise AssertionError("Invalid running part accepted: " + case)


def print_controls(path):
    for case, reason in (("shifted-running-text", "wrong running text distance"),
                         ("covered-header-bar", "missing running bar"),
                         ("covered-footer-bar", "missing running bar"),
                         ("shifted-footer-bar", "misplaced running bar"),
                         ("covered-inherited-footer", "hidden running text")):
        with pymupdf.open(path) as pdf:
            page = pdf[-1]
            if case == "shifted-running-text":
                # Translate the inherited page by five points, retaining its text and colors.
                first = page.get_contents()[0]
                pdf.update_stream(first, b"1 0 0 1 0 -5 cm\n" + pdf.xref_stream(first))
            elif case.endswith("-bar"):
                x, y = (102, 20) if case == "covered-header-bar" else (162,398)
                page.draw_rect((x-2,y,x+2,y+16), color=None, fill=(1,1,1))
                if case == "shifted-footer-bar":
                    page.draw_line((x+3,y),(x+3,y+16),color=(0,0,0),width=.75)
            else:
                box, = page.search_for("Ledger")
                page.draw_rect(box + (-1, -1, 1, 1), color=None, fill=(1, 1, 1))
            damaged = pdf.tobytes()
        with pymupdf.open(stream=damaged, filetype="pdf") as pdf:
            try:
                folios.check_pages(pdf, expected("body"), False, fields=True, bands=True)
            except AssertionError as error:
                assert str(error) == reason, (case, error)
                yield case
            else:
                raise AssertionError("Invalid running text accepted: " + case)


def running_part(package, document, kind):
    w = "{"+folios.W+"}"
    r = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
    reference, = document.iter(w+kind+"Reference")
    assert reference.get(w+"type") == "default"
    rels = ET.fromstring(package.read("word/_rels/document.xml.rels"))
    rel, = [item for item in rels if item.get("Id") == reference.get(r+"id")]
    assert rel.get("Type") == r[1:-1]+"/"+kind and rel.get("TargetMode", "Internal") == "Internal"
    part = posixpath.normpath(posixpath.join("/word", rel.get("Target"))).lstrip("/")
    return ET.fromstring(package.read(part))


def check_bands(package):
    document = ET.fromstring(package.read("word/document.xml"))
    parts = {"document": document}
    for key in ("header", "footer"):
        parts[key] = running_part(package, document, key)
    check_band_parts(parts)
    return parts


def check_band_parts(parts):
    w = "{"+folios.W+"}"
    sections = list(parts["document"].iter(w+"sectPr"))
    assert len(sections) == 2
    for section in sections:
        margin = section.find(w+"pgMar")
        assert margin is not None
        assert (margin.get(w+"header"), margin.get(w+"footer")) == ("400", "400")
    for key, label, alignment, side, distance, attr, rgb, size in (
            ("header", "AtlasNΩ文ZEast", "left", "after", "60", "b", "8C2438", "26"),
            ("footer", "Ledger", "right", "before", "80", "i", "204982", "22")):
        assert [len(s.findall(w+key+"Reference")) for s in sections] == [1, 0]
        paragraphs = parts[key].findall(w+"p")
        assert len(paragraphs) == 2, "collapsed running paragraphs"
        outer, middle = paragraphs if key == "header" else reversed(paragraphs)
        assert "".join(t.text for t in outer.iter(w+"t")) == label
        assert outer.find(f"{w}pPr/{w}jc").get(w+"val") == alignment
        spacing = outer.find(f"{w}pPr/{w}spacing")
        assert spacing.get(w+side) == distance
        indent = outer.find(f"{w}pPr/{w}ind")
        if key == "header":
            assert (spacing.get(w+"line"), spacing.get(w+"lineRule")) == ("320", "exact")
            assert (indent.get(w+"left"), indent.get(w+"hanging")) == ("360", "120")
            stops = outer.findall(f"{w}pPr/{w}tabs/{w}tab")
            assert [(stop.get(w+"val"), stop.get(w+"pos")) for stop in stops] == [("bar","1200"), ("center","2400"), ("right","4800")]
            assert [n.tag for run in outer.findall(w+"r") for n in run if n.tag != w+"rPr"] == [
                w+"t", w+"tab", w+"t", w+"t", w+"tab", w+"t"]
            runs = {run.findtext(w+"t"):run.find(w+"rPr") for run in outer.findall(w+"r")}
            mixed, cs = runs["NΩ文"], runs["Z"]
            fonts = mixed.find(w+"rFonts")
            assert [fonts.get(w+k) for k in ("ascii", "hAnsi", "eastAsia", "cs")] == list(folios.MIXED.values())
            assert mixed.find(w+"lang").get(w+"eastAsia") == "zh-CN"
            assert cs.find(w+"rFonts").get(w+"cs") == "Courier New"
            assert all(cs.find(w+k) is not None and cs.find(w+k).get(w+"val", "1") == "1" for k in ("bCs", "cs"))
            assert cs.find(w+"szCs").get(w+"val") == "20"
        else:
            assert (spacing.get(w+"line"), spacing.get(w+"lineRule")) == ("280", "atLeast")
            assert indent.get(w+"right") == "240"
            bars = outer.findall(f"{w}pPr/{w}tabs/{w}tab")
            assert [(bar.get(w+"val"),bar.get(w+"pos")) for bar in bars] == [("bar","2400")]
            assert not outer.findall(f"{w}r/{w}tab")
        assert middle.find(f"{w}pPr/{w}jc").get(w+"val") == "center"
        props = outer.find(f"{w}r/{w}rPr")
        assert props.find(w+attr).get(w+"val", "true") in ("1", "on", "true")
        assert props.find(w+"sz").get(w+"val") == size
        assert props.find(w+"color").get(w+"val") == rgb
        assert not any(s in "".join(middle.itertext()) for s in ("996", "997"))
        if key == "header":
            runs = middle.findall(w+"r")
            i, = [i for i, r in enumerate(runs) if "NUMPAGES" in r.findtext(w+"instrText", "")]
            assert runs[i+1].find(w+"fldChar").get(w+"fldCharType") == "separate"
            for run in (runs[i-1], runs[i+2]):
                assert run.find(f"{w}rPr/{w}color").get(w+"val") == "176C42"
                assert run.find(f"{w}rPr/{w}b").get(w+"val", "true") in ("1", "on", "true")


def inspect_package(path, check):
    assert check["name"] == path.name and check["sha256"] == digest(path)
    assert not check_sdk(check), path
    w = "{" + folios.W + "}"
    with ZipFile(path) as package:
        if path.stem.startswith("body") and path.parent.name == "syntra":
            doc = check_bands(package)["document"]
            check_saved(doc)
        else:
            doc = ET.fromstring(package.read("word/document.xml"))
        _, section = doc.iter(w+"sectPr")
        if path.stem in TABS:
            grid, leader, rtl = TABS[path.stem]
            if grid:
                settings = ET.fromstring(package.read("word/settings.xml"))
                assert settings.find(w+"defaultTabStop").get(w+"val") == str(grid*20)
            title = running_part(package, doc, "header").find(w+"p")
            stops = title.findall(f"{w}pPr/{w}tabs/{w}tab")
            assert len(title.findall(f"{w}r/{w}tab")) == 2
            assert (title.find(f"{w}pPr/{w}bidi") is not None) == rtl
            assert [(t.get(w+"val"), t.get(w+"pos"), t.get(w+"leader")) for t in stops] == (
                [] if grid else [("left","1800",None), ("left" if rtl else "decimal","4200",leader)])
            return check
        kind, _, restart, *_ = CASES[path.stem]
        assert section.find(w+"type").get(w+"val") == kind
        assert section.find(w+"pgNumType").get(w+"start") == ("11" if restart else None)
    return check


def external_result(path, name, *, reopened=False):
    # Writer may omit parity sheets in the PDF while counting them in NUMPAGES.
    with pymupdf.open(path) as pdf:
        text = ["".join(page.get_text(sort=True).split()) for page in pdf]
    sheets = expected(name)
    differences = []
    blank = CASES[name][3]
    if blank and len(text) == len(sheets) - 1:
        differences.append("omitted_parity_page")
        assert sheets.pop(blank - 1) is None
    if reopened and any("-S!" in t for t in text):
        differences.append("missing_sectionpages")
        sheets = [(s[0].split("-S")[0]+"-S!", *s[1:]) if s else None for s in sheets]
    if not reopened and any("-S996!" in t for t in text):
        differences.append("cached_sectionpages")
        sheets = [(s[0].split("-S")[0]+"-S996!", *s[1:]) if s else None for s in sheets]
    if name.startswith("body") and any("Second/I" in s or "Second/V" in s for s in text):
        differences.append("body_ignored_picture")
        roman = "IV" if name == "body-short" else "VI"
        sheets = [(s[0], "Second/"+roman, s[2]) if s and s[1].startswith("Second/") else s for s in sheets]
    result = dict(sha256=digest(path), text=text, differences=differences)
    if name.startswith("body"):
        with pymupdf.open(path) as pdf:
            layout = folios.check_pages(pdf, sheets, reopened, fields=True, libreoffice=True, bands=True)
        differences.extend(layout["differences"])
        result["bands"] = [page.get("bands") for page in layout["sheets"]]
        sheets = [("AtlasNΩ文ZEast", *s, "Ledger") if s else None for s in sheets]
    assert text == ["".join(s) if s else "" for s in sheets], (name, text)
    return result


def tab_result(path, plan, *, external=False):
    # Sample the second tab in the empty interval between words. For a dot
    # leader both ink and clear columns must be present.
    with pymupdf.open(path) as pdf:
        rows, differences = tab_layout(pdf, plan)
    assert external or not differences, (path, differences, rows)
    return dict(sha256=digest(path), rows=rows, differences=sorted(differences))


def tab_layout(pdf, plan):
    grid, leader, rtl = plan
    rows, differences = [], set()
    assert len(pdf) == 4
    for page in pdf:
        first, = page.search_for("North")
        second, = page.search_for(".50" if leader else "East")
        x, y = (42+grid, 42+2*grid) if grid else (132, 252)
        a, b = first.x0, second.x0
        if rtl:
            x, y = 360-x, 360-y
            a, b = first.x1, second.x1
        if abs(a-x) > 1.5 or abs(b-y) > 1.5:
            differences.add("tab_position")
        if abs(first.y0-second.y0) > 2:
            differences.add("wrapped_tab")
        left, right = (148,166) if grid else (139,176) if rtl else (174,211)
        pixels = page.get_pixmap(matrix=pymupdf.Matrix(6,6), colorspace=pymupdf.csGRAY,
                                 clip=pymupdf.Rect(left,20,right,38))
        data = pixels.samples
        counts = [sum(v < 210 for v in data[i::pixels.stride]) for i in range(pixels.width)]
        ink = sum(bool(n) for n in counts)
        starts = [i for i in range(1,len(counts)) if counts[i] and not counts[i-1]]
        steps = [j-i for i,j in zip(starts,starts[1:])]
        lines = [i for i in range(pixels.height) if min(data[i*pixels.stride:(i+1)*pixels.stride]) < 210]
        height = len(lines)/6
        center = round(20+(lines[0]+lines[-1]+1)/12,2) if lines else None
        if not leader and ink:
            differences.add("unexpected_leader")
        elif leader in ("underscore","heavy"):
            if ink != len(counts) or not height or (height >= 1.1) != (leader == "heavy"):
                differences.add("wrong_line_leader")
        elif leader == "hyphen":
            # PDF tiling rounds origins to whole points. Allow one point
            # of pitch variation, while checking every complete dash width.
            widths = [next(i for i in range(a,b) if not counts[i])-a for a,b in zip(starts,starts[1:])]
            if (len(starts) < 4 or max(steps)-min(steps) > 6 or max(widths)-min(widths) > 2
                    or not .48 < ink/len(counts) < .85):
                differences.add("wrong_hyphen_leader")
        elif leader:
            if len(starts) < 5 or max(steps)-min(steps) > 5 or ink/len(counts) >= .54:
                differences.add("missing_dotted_leader")
            elif (center < 31) != (leader == "middleDot"):
                differences.add("wrong_dot_height")
        rows.append(dict(first=round(a,2), second=round(b,2), ink=ink,
                         marks=len(starts), height=round(height,2), center=center))
    return rows, differences


def tab_controls(folder):
    with pymupdf.open(folder/"running-leader-reopened.pdf") as pdf:
        pdf[-1].draw_rect((172,19,213,39), color=None, fill=(1,1,1))
        with pymupdf.open(stream=pdf.tobytes(), filetype="pdf") as damaged:
            rows, differences = tab_layout(damaged, TABS["running-leader"])
            assert differences == {"missing_dotted_leader"} and rows[-1]["ink"] == 0
            yield "covered-running-leader"
        pdf[-1].draw_line((174, 32), (211, 32), color=(0,0,0))
        rows, differences = tab_layout(pdf, TABS["running-leader"])
        assert differences == {"missing_dotted_leader"} and rows[-1]["ink"] > 0
        yield "solid-running-leader"
    with pymupdf.open(folder/"running-hyphen-original.pdf") as pdf:
        page = pdf[-1]
        # Keep the count and spacing of the marks, shorten one dash.
        image = page.get_pixmap(matrix=pymupdf.Matrix(6,6), colorspace=pymupdf.csGRAY,
                                clip=pymupdf.Rect(174,20,211,38))
        data = image.samples
        ink = [min(data[i::image.stride]) < 210 for i in range(image.width)]
        starts = [i for i in range(1,len(ink)) if ink[i] and not ink[i-1]]
        x = starts[2]
        end = ink.index(False,x)
        page.draw_rect((174+(x+end)/12,20,174+(end+1)/6,38),color=None,fill=(1,1,1))
        rows, differences = tab_layout(pdf, TABS["running-hyphen"])
        assert differences == {"wrong_hyphen_leader"} and rows[-1]["marks"] == len(starts)
        yield "uneven-running-hyphen"
    with pymupdf.open(folder/"running-grid64-original.pdf") as pdf:
        _, differences = tab_layout(pdf, TABS["running-grid72"])
        assert differences == {"tab_position"}
        yield "wrong-running-grid"
    for fixture, other, reason in (
        ("mid", "leader", "wrong_dot_height"),
        ("hyphen", "mid", "missing_dotted_leader"),
        ("thin", "heavy", "wrong_line_leader"),
        ("heavy", "thin", "wrong_line_leader"),
        ("rtl", "grid64", "tab_position"),
    ):
        with pymupdf.open(folder/f"running-{fixture}-reopened.pdf") as pdf:
            _, differences = tab_layout(pdf, TABS["running-"+other])
            assert differences == {reason}, (fixture, other, differences)
            yield f"running-{fixture}-as-{other}"


def observation(dest, checks, version):
    assert version.startswith("LibreOffice ")
    report = dict(syntra=print_probes.evidence(dest), cases={}, version=version)
    for name, original, reopened in zip(NAMES, checks[:len(NAMES)], checks[len(NAMES):], strict=True):
        path = dest/f"{name}.docx"
        copy = dest/"syntra"/path.name
        assert path.read_bytes() == source(name)
        row = dict(sdk=inspect_package(path, original), saved_sdk=inspect_package(copy, reopened))
        for phase in ("original", "reopened"):
            pdf = copy.with_name(f"{name}-{phase}.pdf")
            row[phase] = tab_result(pdf, TABS[name]) if name in TABS else inspect(pdf, name)
        for phase, pdf in (("libreoffice", path.with_suffix(".pdf")),
                           ("libreoffice_reopened", dest/f"saved-{name}.pdf")):
            if name in TABS:
                row[phase] = tab_result(pdf, TABS[name], external=True)
            elif phase == "libreoffice" or name.startswith("body"):
                row[phase] = external_result(pdf, name, reopened=phase != "libreoffice")
        report["cases"][name] = row
    return report


def evidence(folder, report):
    checks = [report["cases"][name][key] for key in ("sdk", "saved_sdk") for name in NAMES]
    assert report == observation(folder/"parity-fields", checks, report["version"])
    return report


def compare_versions(folder, other):
    def load(root):
        return evidence(root, json.loads((root/"parity-fields/report.json").read_bytes()))

    first, second = load(folder), load(other)
    assert first["version"] != second["version"], "expected different LibreOffice builds"
    files = {}
    for name in NAMES:
        a, b = first["cases"][name], second["cases"][name]
        for key, phase, prefix in (("sdk", "libreoffice", ""), ("saved_sdk", "libreoffice_reopened", "saved-")):
            assert a[key]["sha256"] == b[key]["sha256"], (name, "input differs", phase)
            if phase not in a:
                assert phase not in b
                continue
            filename = prefix+name+".pdf"
            files[filename] = print_probes.compare_prints(folder/"parity-fields"/filename,
                                                         other/"parity-fields"/filename)
            files[filename]["reader_difference_changed"] = a[phase]["differences"] != b[phase]["differences"]
    return dict(versions=[first["version"], second["version"]], files=files)


def probe(folder, soffice, dotnet):
    dest = folder/"parity-fields"
    dest.mkdir()
    paths = [dest/f"{name}.docx" for name in NAMES]
    for path in paths:
        path.write_bytes(source(path.stem))
    print_probes.print_probes(dest, paths)
    saved = [dest/"syntra"/path.name for path in paths]
    version = subprocess.check_output([soffice, "--version"], timeout=30).decode().strip()
    with TemporaryDirectory(dir=folder.parent) as tmp:
        checks = sdk(dotnet, Path(tmp), paths + saved)
        # Separate basenames let one LibreOffice session compare source and export.
        copies = []
        for path in saved:
            if path.stem.startswith("body") or path.stem in TABS:
                copy = Path(tmp)/("saved-"+path.name)
                copy.write_bytes(path.read_bytes())
                copies.append(copy)
        convert(soffice, Path(tmp), dest, paths + copies)
    report = observation(dest, checks, version)
    for name, row in report["cases"].items():
        print(name, row["libreoffice"]["differences"])
        if "libreoffice_reopened" in row:
            print("saved-"+name, row["libreoffice_reopened"]["differences"])
    (dest/"report.json").write_text(json.dumps(report, indent=2), encoding="utf8")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Page comparison requires assertions")
    parser = argparse.ArgumentParser()
    parser.add_argument("path", type=Path, help="Office output folder, or Word PDF with --word")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--word", choices=NAMES)
    mode.add_argument("--against", type=Path, help="replay and compare two archives with identical inputs")
    parser.add_argument("--soffice", default="soffice")
    parser.add_argument("--dotnet", default="dotnet")
    args = parser.parse_args()
    if args.against:
        print(json.dumps(compare_versions(args.path, args.against)))
    elif args.word:
        layout = tab_result(args.path, TABS[args.word]) if args.word in TABS else inspect(args.path, args.word)
        print(json.dumps(layout))
    else:
        probe(args.path.resolve(strict=True), args.soffice, args.dotnet)
