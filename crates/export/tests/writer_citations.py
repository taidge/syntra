"""D02. Check inline anchors, part-local IDs and note bodies without Syntra."""
from io import BytesIO
from pathlib import Path, PurePosixPath
from xml.etree import ElementTree as ET
from zipfile import ZipFile
import json
import posixpath
import re
import pymupdf

SOURCE = Path(__file__).with_name("fixtures") / "writer-citations.docx"
W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NUMBERING = {"footnote": ("upperRoman", "4", "eachSect"), "endnote": ("upperLetter", "2", "continuous")}
NOTES = {"footnote": {9: "FirstNote", 3: "SecondNote"}, "endnote": {9: "LastNote"}}

# Signed offsets from the column and paragraph in points, footnote first.
OFFSETS = {"floating": ((108, 36), (144, 18)), "offset": ((-36, -30), (144, -12))}


def check_rich_note(doc, path, note, kind, floating):
    links = note.findall(".//" + W + "hyperlink")
    assert len(links) == 1
    rels = ET.fromstring(doc.read(str(path.parent / "_rels" / (path.name + ".rels"))))
    local = {rel.get("Id"): rel for rel in rels}
    assert len(local) == len(rels) == 2
    link_id = links[0].get("{" + R + "}id")
    assert link_id in local
    link = local[link_id]
    assert link.get("Type") == R + "/hyperlink" and link.get("TargetMode") == "External"
    assert link.get("Target") == "https://example.org/" + kind
    inline, = note.findall(".//" + W + "drawing/*")
    foot = kind == "footnote"
    wp = "{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}"
    assert inline.tag == wp + ("anchor" if floating else "inline")
    if floating:
        assert inline.find(wp+"wrapNone") is not None
        assert [inline.get(k) for k in ("simplePos", "allowOverlap", "behindDoc", "layoutInCell", "relativeHeight")] == ["0","1","0","1","42"]
        assert [int(inline.get("dist"+k)) for k in "LTRB"] == [9525,19050,28575,38100]
        dx, dy = floating[0 if foot else 1]
        for axis, origin, expected in (("H", "column", dx*12700), ("V", "paragraph", dy*12700)):
            pos = inline.find(wp+"position"+axis)
            assert pos.get("relativeFrom") == origin and int(pos.findtext(wp+"posOffset")) == expected
    assert inline.find("{*}docPr").get("descr") == ("Foot badge" if foot else "End badge")
    assert inline.find("{*}extent").attrib == {"cx":"381000", "cy":"304800"}
    crop = inline.find(".//{*}srcRect")
    assert [int(crop.get(k)) for k in "ltrb"] == ([20000,10000,30000,20000] if foot else [30000,20000,20000,10000])
    embed = inline.find(".//{*}blip").get("{" + R + "}embed")
    assert embed in local
    image = local[embed]
    assert image.get("Type") == R + "/image" and image.get("TargetMode", "Internal") == "Internal"
    target = posixpath.normpath(str(path.parent / image.get("Target")))
    with ZipFile(SOURCE) as original:
        assert target in doc.namelist() and doc.read(target) == original.read(f"word/media/{kind}.png")
    run = links[0].find(W+"r")
    assert run.findtext(W+"t") == ("Note" if kind == "footnote" else "LastNote")
    props = run.find(W+"rPr")
    assert props.find(W+"i") is not None and props.find(W+"u").get(W+"val") == "single"
    if kind == "footnote":
        prefix, = [r for r in note.iter(W+"r") if r.findtext(W+"t") == "First"]
        props = prefix.find(W+"rPr")
        assert props.find(W+"b") is not None
        assert props.find(W+"rFonts").get(W+"ascii") == "Georgia"
        assert props.find(W+"sz").get(W+"val") == "26"
        assert props.find(W+"color").get(W+"val") == "1A5276"
        assert props.find(W+"shd").get(W+"fill") == "FFE499"


def check_docx(data, edited, numbering=NUMBERING, patterns=None, *, floating=None):
    with ZipFile(BytesIO(data)) as doc:
        rels = ET.fromstring(doc.read("word/_rels/document.xml.rels"))
        root = ET.fromstring(doc.read("word/document.xml"))
        assert not any(rel.get("Type") == R + "/image" for rel in rels)
        paragraphs = root.findall(".//" + W + "p")
        assert len(paragraphs) == 4
        assert paragraphs[2] == root.find(".//" + W + "tc/" + W + "p")
        def contents(p):
            return [n.text if n.tag == W + "t" else (n.tag[len(W):], int(n.get(W+"id")))
                    for n in p.iter() if n.tag in {W+"t", W+"footnoteReference", W+"endnoteReference"}]
        first, second = (1, 2) if edited else (9, 3)
        assert [contents(p) for p in paragraphs] == [
            ["Heading"], ["EditHere!" if edited else "EditHere", ("footnoteReference", first), "After"],
            ["Cell", ("endnoteReference", first), "Middle", ("footnoteReference", second), "Tail"], ["Closing"]]
        for kind, expected in NOTES.items():
            targets = [r.get("Target") for r in rels if r.get("Type").endswith("/" + kind + "s")]
            assert len(targets) == 1 and "word/" + targets[0] in doc.namelist()
            rule = root.find(f".//{W}sectPr/{W}{kind}Pr")
            assert rule is not None and tuple(n.get(W+"val") for n in rule) == numbering[kind]
            assert rule.find(W+"numFmt").get(W+"format") == (patterns or {}).get(kind)
            assert [n.tag for n in rule] == [W+k for k in ("numFmt", "numStart", "numRestart")]
            path = PurePosixPath("word", targets[0])
            part = ET.fromstring(doc.read(str(path)))
            assert part.tag == W + kind + "s"
            seen = {}
            for n in part.findall(W+kind):
                if n.get(W+"type", "normal") != "normal":
                    continue
                index = int(n.get(W+"id"))
                assert index not in seen and len(list(n.iter(W+kind+"Ref"))) == 1
                assert not list(n.iter(W+kind+"Reference"))
                if index == first:
                    check_rich_note(doc, path, n, kind, floating)
                else:
                    assert not list(n.iter(W+"drawing"))
                seen[index] = "".join(t.text for t in n.iter(W+"t"))
            if edited:
                expected = dict(enumerate(expected.values(), 1))
            assert seen == expected
            if edited:
                assert list(seen) == list(expected), "definitions must follow reference order"


def check_anchors(sample, edited):
    expected = dict(
        footnotes=[dict(text="FirstNote", before="!" if edited else "e", after="A"),
                   dict(text="SecondNote", before="e", after="T")],
        endnotes=[dict(text="LastNote", before="l", after="M")])
    differences = {key:sample[key] for key in expected if sample[key] != expected[key]}
    if edited:
        assert not differences, differences
    return differences


def note_bounds(page):
    bounds = {}
    for label in ("LastNote", "FirstNote", "SecondNote"):
        # A single label may span several differently formatted runs.
        box = pymupdf.Rect()
        for fragment in page.search_for(label):
            box |= fragment
        assert not box.is_empty, label
        bounds[label] = list(box)
    return bounds


def check_badges(page, bounds, floating=None):
    # Both renderers clip the same full bitmap. Verify the visible crop in pixels.
    images = page.get_image_info()
    assert len(images) == 2
    pix = page.get_pixmap(matrix=pymupdf.Matrix(3, 3), annots=False)
    frames = {}
    for i, label in enumerate(("FirstNote", "LastNote")):
        text = pymupdf.Rect(bounds[label])
        if floating:
            full = pymupdf.Rect(sorted(images, key=lambda r: -r["bbox"][1])[i]["bbox"])
        else:
            full, = [pymupdf.Rect(r["bbox"]) for r in images if abs(r["bbox"][3]-text.y1) < 10]
        x = full.x0 + full.width * (.3 if i else .2)
        y = full.y0 + full.height * (.2 if i else .1)
        frame = pymupdf.Rect(x, y, x + full.width * .5, y + full.height * .7)
        assert abs(frame.width-30) < 1 and abs(frame.height-24) < 1, frame
        if floating:
            dx, dy = floating[i]
            assert abs(x - 72 - dx) < 2 and abs(y - text.y0 - dy) < 3, (label, text, frame)
            if i:
                assert frame.y1 < bounds["FirstNote"][1], (frame, bounds)
        else:
            assert -1 < x-text.x1 < 12 and abs(frame.y1-text.y1) < 6, (label, text, frame)
        for u in (.1, .4, .6, .9):
            for v in (.1, .4, .6, .9):
                rgb = pix.pixel(round(3*(x+u*frame.width)), round(3*(y+v*frame.height)))
                color = [(240,40,40),(0,180,60),(0,80,240),(240,200,0)][((u>.5)+2*(v>.5))^i]
                assert max(abs(a-b) for a,b in zip(rgb,color)) < 24, (label, u, v, rgb)
        for u,v in ((.5,-.08), (.5,1.08), (1.08,.5), (-.08,.25)):
            rgb = pix.pixel(round(3*(x+u*frame.width)), round(3*(y+v*frame.height)))
            assert min(rgb) > 230, (label, u, v, rgb)
        frames[label] = list(frame)
    return frames


# Document language, reference override, footnote start, endnote format,
# endnote start and three independent marker expectations in document order.
SPELLING = json.loads((Path(__file__).resolve().parents[3]/"tests/office/citation-spelling.json").read_bytes())
MARKERS = {**dict.fromkeys(OFFSETS, ("IV", "B", "V")), "symbols": ("§", "②", "**"),
           "custom": ("<004>", "[AB]", "<005>"),
           **{name: tuple(spec[-1]) for name, spec in SPELLING.items()}}


def marker_text(runs):
    # Body lines in this fixture run left to right. Keep each marker's
    # logical Unicode order intact. Sorting individual words reverses the
    # two halves of Persian thirtieth at the zero-width non-joiner.
    # A discretionary hyphen can share its x coordinate with the next
    # span but have a different font ascent. Use PDF order for such ties.
    rows = []
    for index in sorted(range(len(runs)), key=lambda i: (runs[i]["page"], runs[i]["bbox"][1])):
        run = runs[index]
        x, y = run["bbox"][:2]
        if not rows or run["page"] != page or y - top > 4:
            rows.append([])
            page, top = run["page"], y
        rows[-1].append((x, index, run["text"]))
    return "\n".join("".join(text for _, _, text in sorted(row)) for row in rows)


def check_markers(text, labels):
    words = " ".join(text.split())
    for label, before, after, note in zip(labels, ("EditHere!", "Cell", "Middle"),
                                          ("After", "Middle", "Tail"),
                                          ("FirstNote", "LastNote", "SecondNote"), strict=True):
        # A superscript can abut its neighbors. Preserve spaces inside the
        # label in both the inline reference and the corresponding note.
        marker = re.escape(label)
        for pattern in (f"{before} ?{marker} ?{after}", f"{marker} ?{' ?'.join(note)}"):
            assert len(re.findall(pattern, words)) == 1, (pattern, words)


def check_pdf(data, edited=True, labels=("IV", "B", "V"), *, floating=None):
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        runs = [dict(page=p.number + 1, text=s["text"], face=s["font"], points=round(s["size"], 2),
                     color=f"{s['color']:06X}", flags=s["flags"], bbox=s["bbox"])
                for p in pdf for b in p.get_text("dict")["blocks"] for line in b.get("lines", [])
                for s in line["spans"] if s["text"].strip()]
        raw = marker_text(runs)
        text = "".join(raw.split())
        assert ("EditHere!" in text) == edited
        if edited:
            check_markers(raw, labels)
            assert text.index("FirstNote") < text.index("SecondNote"), text
        labels = ["Heading", "EditHere", "After", "Cell", "Middle", "Tail", "Closing"]
        positions = [text.index(label) for label in labels]
        assert positions == sorted(positions)
        for label in ("FirstNote", "SecondNote", "LastNote"):
            assert text.count(label) == 1 and text.index(label) > positions[-1], text
        assert runs and all(s["face"] and s["points"] > 0 for s in runs)
        first, = [s for s in runs if s["text"].strip() == "First"]
        assert first["color"] == "1A5276" and first["flags"] & pymupdf.TEXT_FONT_BOLD, first
        bounds = note_bounds(pdf[-1])
        if edited:
            assert all(0 < r[3] - r[1] < 25 for r in bounds.values()), bounds
            end, upper, lower = bounds.values()
            assert end[3] < upper[1] and upper[3] < lower[1]
            assert abs(pdf[-1].rect.height - lower[3] - 72) < 6, bounds
        all_links = [(p.number + 1, a) for p in pdf for a in p.get_links()]
        if edited:
            assert len(pdf) == 1
            destinations = [a for _, a in all_links if "uri" not in a]
            assert all(a.get("page") == 0 for a in destinations)
            assert sorted(a["nameddest"] for a in destinations) == ["writer-endnote-1", "writer-footnote-1", "writer-footnote-2"]
        annotations = [(page, a) for page, a in all_links if "uri" in a]
        assert len(annotations) == 2
        for label, kind in (("Note", "footnote"), ("LastNote", "endnote")):
            link, = [s for s in runs if s["text"].strip() == label]
            assert link["flags"] & pymupdf.TEXT_FONT_ITALIC and first["points"] > link["points"], link
            rect = pymupdf.Rect(link["bbox"])
            targets = [a["uri"] for page, a in annotations
                       if page == link["page"] and (rect.tl + rect.br) / 2 in a["from"]]
            assert targets == ["https://example.org/" + kind], (label, targets)
        links = [a["uri"] for _, a in annotations]
        badges = check_badges(pdf[-1], bounds, floating)
        if floating:
            assert badges["FirstNote"][3] < bounds["SecondNote"][1], (badges, bounds)
        return dict(pages=len(pdf), fonts=runs, links=links, bounds=bounds, badges=badges,
                    note_order=sorted(("FirstNote", "SecondNote", "LastNote"), key=text.index))


def floating_readback(folder, reports, uno_python, soffice, variant):
    """Compare story anchors and actual crops, recording the consumer's pagination separately."""
    from hashlib import sha256
    from browser_inputs import BROWSERS
    from writer_readback import readback, digest, SCRIPTS

    packages = {BROWSERS[b]: files[f"citations-{variant}.docx"]
                for name, b, _, files in reports if name == "browser-citations.json"}
    assert set(packages) == {"chromium", "firefox"}
    observed = readback(folder, packages, "breaks", uno_python, soffice)
    assert observed["observer_sha256"] == digest(SCRIPTS/"writer_breaks.py")
    assert set(observed["cases"]) == {b+"-Open" for b in packages}
    for browser, data in packages.items():
        stem = browser+"-Open"
        case = observed["cases"][stem]
        assert case["sha256"] == sha256(data).hexdigest()
        assert case["before"] == case["after"]
        anchors = {}
        for key in ("footnotes", "endnotes"):
            anchors[key] = []
            for story in case["notes"][key]:
                text, = story["paragraphs"]
                anchors[key].append(dict(before=story["before"], after=story["after"], text=text))
        check_anchors(anchors, True)
        path = folder/(stem+".pdf")
        assert digest(path) == case["pdf_sha256"]
        with pymupdf.open(path) as pdf:
            assert len(pdf) == 1
            page = pdf[0]
            check_markers(page.get_text(), MARKERS[variant])
            bounds = note_bounds(page)
            frames = check_badges(page, bounds, OFFSETS[variant])
            bottom = frames["FirstNote"][3]
            differences = []
            if bottom >= bounds["SecondNote"][1]:
                differences.append("second-note-before-picture-bottom")
            if bottom > page.rect.height - 72 + 1:
                differences.append("picture-in-bottom-margin")
            case["layout"] = dict(bounds=bounds, frames=frames, differences=differences,
                                  result="diverged" if differences else "matched")
    return observed


def verify(files):
    assert files[SOURCE.name] == SOURCE.read_bytes()
    check_docx(files["citations-edited.docx"], True)
    for variant, positions in OFFSETS.items():
        check_docx(files[f"citations-{variant}.docx"], True, floating=positions)
    check_docx(files["citations-symbols.docx"], True, {
        "footnote": ("chicago", "4", "eachSect"), "endnote": ("decimalEnclosedCircle", "2", "continuous")})
    check_docx(files["citations-custom.docx"], True, {
        "footnote": ("custom", "4", "eachSect"), "endnote": ("custom", "28", "continuous")},
        {"footnote": "<001>", "endnote": "[A]"})
    for name, (language, override, start, end_format, end_start, _) in SPELLING.items():
        words = files[f"citations-{name}.docx"]
        check_docx(words, True, {"footnote": ("ordinalText", str(start), "eachSect"),
                                 "endnote": (end_format, str(end_start), "continuous")})
        with ZipFile(BytesIO(words)) as doc:
            defaults = ET.fromstring(doc.read("word/styles.xml")).find(
                f"{W}docDefaults/{W}rPrDefault/{W}rPr/{W}lang")
            assert defaults is not None and defaults.get(W+"val") == language
            body = ET.fromstring(doc.read("word/document.xml"))
            langs = []
            for run in body.iter(W+"r"):
                if any(run.find(W+kind+"Reference") is not None for kind in NOTES):
                    tag = run.find(W+"rPr/"+W+"lang")
                    langs.append(None if tag is None else tag.get(W+"val"))
            assert langs == [override, None, None], langs
    result = check_pdf(files["citations-reopened.pdf"])
    for variant, labels in MARKERS.items():
        result[variant] = check_pdf(files[f"citations-{variant}.pdf"], labels=labels, floating=OFFSETS.get(variant))
    return result


if __name__ == "__main__":
    import sys
    if not __debug__:
        raise RuntimeError("PDF checks require assertions")
    if sys.argv[1:] == ["--downloads"]:
        from base64 import b64decode
        verify({name: b64decode(body, validate=True) for name, body in json.load(sys.stdin.buffer).items()})
    elif len(sys.argv) == 4 and sys.argv[1] == "--native":
        labels = MARKERS[sys.argv[2]]
        with pymupdf.open(sys.argv[3]) as doc:
            assert len(doc) == 1
            check_markers(doc[0].get_text(), labels)
            if sys.argv[2] in OFFSETS:
                check_badges(doc[0], note_bounds(doc[0]), OFFSETS[sys.argv[2]])
    else:
        sys.exit("Expected --downloads with JSON on stdin or --native variant path.pdf")
