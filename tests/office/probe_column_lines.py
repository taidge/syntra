"""Variable-width wrapping, column turns and inline and floating picture pressure with page-wide notes."""
from base64 import b64decode
from bisect import bisect_right
from io import BytesIO
from itertools import accumulate
import re
import sys
from zipfile import ZipFile

import pymupdf

import print_probes
import probe_body_lines as text
from probe_body_pictures import badge, cropped_box
from writer_pagination import A, W, WP, note_document, note_parts, note_section

# Column widths in points, word count, source indices of the three references.
COLUMNS = {
    "double": ((66, 66), text.WORDS, text.MARKS),
    "narrow": ((66, 108), 144, (10, 70, 134)),
    "wide": ((108, 66), 144, (10, 70, 134)),
    "edge": ((66, 108), 144, (10, 127, 134)),
    "reverse": ((108, 66), 144, (10, 127, 134)),
    "sparse": ((66, 108), 399, (10, 270, 390)),
}
CASES = (*COLUMNS, "icons", "flags")


def icons(floating):
    runs = []
    for i in range(text.WORDS):
        if floating:
            word = (" " if i else "") + f"X{i:05}"
            runs.append('<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/>'
                        f'<w:sz w:val="20"/></w:rPr><w:t xml:space="preserve">{word}</w:t></w:r>')
            runs.append(badge(i, 14, 9, ("column", 47, "line", 3)))
        else:
            runs.append(badge(i, 48, 9))
        if i in text.MARKS:
            runs.append(f'<w:r><w:footnoteReference w:id="{text.MARKS.index(i)+1}"/></w:r>')
    props = '<w:spacing w:before="0" w:after="0" w:line="380" w:lineRule="exact"/>'
    body = f'<w:p><w:pPr>{props}</w:pPr>{"".join(runs)}</w:p>'
    section = note_section().replace("8640", "2760").replace("7200", "15840")
    data = note_document(body, [(i+1, f"Note{i}") for i in range(3)], section=section, body_badge=True)
    # The repeated image budget is independent of layout. Use the 1 px red
    # bitmap from strict.py, keeping the original crop and drawing extents.
    pixel = b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==")
    out = BytesIO()
    with ZipFile(BytesIO(data)) as src, ZipFile(out, "w") as dst:
        for entry in src.infolist():
            dst.writestr(entry, pixel if entry.filename == "word/media/badge.png" else src.read(entry))
    return out.getvalue()


def fixture(case):
    if case not in COLUMNS:
        return icons(case == "flags")
    (a, b), words, marks = COLUMNS[case]
    if a == b:
        cols = '<w:cols w:num="2" w:space="400" w:sep="1"/>'
    else:
        cols = ('<w:cols w:num="2" w:sep="1" w:equalWidth="0">'
                f'<w:col w:w="{a*20}" w:space="400"/><w:col w:w="{b*20}"/></w:cols>')
    section = note_section(cols).replace("8640", str(20*(a+b+92))).replace("7200", "15840")
    return text.huge_fixture(words, marks, section)


def check_package(path):
    case = path.stem
    doc, ids, notes = note_parts(path.read_bytes(), 3)
    assert [notes[i] for i in ids] == [["Note0"], ["Note1"], ["Note2"]]
    paragraph, = doc.findall(W+"body/"+W+"p")
    spacing = paragraph.find(W+"pPr/"+W+"spacing")
    assert spacing.get(W+"lineRule") == "exact"
    assert spacing.get(W+"line") == ("320" if case in COLUMNS else "380")
    size = doc.find(".//"+W+"pgSz")
    assert size.get(W+"h") == "15840"
    if case not in COLUMNS:
        floating = case == "flags"
        assert size.get(W+"w") == "2760"
        count, marks = 0, []
        for node in paragraph.iter():
            if node.tag in (WP+"inline", WP+"anchor"):
                assert node.tag == WP+("anchor" if floating else "inline")
                if floating:
                    assert node.find(WP+"wrapNone") is not None
                    for axis, origin, offset in (("H", "column", 47), ("V", "line", 3)):
                        pos = node.find(WP+"position"+axis)
                        assert pos.get("relativeFrom") == origin and int(pos.findtext(WP+"posOffset")) == offset*12700
                crop, = node.iter(A+"srcRect")
                assert [int(crop.get(k)) for k in "ltrb"] == [20000, 10000, 30000, 20000]
                assert node.find(WP+"docPr").get("descr") == f"Badge{count}"
                extent = node.find(WP+"extent")
                assert (int(extent.get("cx")), int(extent.get("cy"))) == ((14 if floating else 48)*12700, 9*12700)
                count += 1
            elif node.tag == W+"t":
                assert floating and node.text.strip() == f"X{count:05}"
            elif node.tag == W+"footnoteReference":
                marks.append(count-1)
        assert count == text.WORDS and tuple(marks) == text.MARKS
        return
    (a, b), words, marks = COLUMNS[case]
    assert int(size.get(W+"w")) == 20*(a+b+92)
    cols = doc.find(".//"+W+"cols")
    assert cols.get(W+"sep") == "1"
    if a == b:
        assert cols.get(W+"num") == "2" and cols.get(W+"space") == "400"
    else:
        assert cols.get(W+"equalWidth") == "0"
        assert [int(c.get(W+"w")) for c in cols] == [20*a, 20*b]
        assert cols[0].get(W+"space") == "400"
    stream = [node.text if node.tag == W+"t" else "#" for node in paragraph.iter()
              if node.tag in (W+"t", W+"footnoteReference")]
    assert "".join(stream) == "#".join(text.huge_segments(words, marks))
    for run in paragraph.iter(W+"r"):
        if run.find(W+"t") is not None:
            assert run.find(".//"+W+"rFonts").get(W+"ascii") == "Courier New"
            assert run.find(".//"+W+"sz").get(W+"val") == "20"


def expected_columns(case, page):
    # 716 pt content height holds 44 lines. Each short note displaces
    # one line in both columns. The last page balances at its real widths.
    if case == "double":
        n = 43 if page in (1, 58) else 44
        return (33, 32) if page == 114 else (n, n)
    rows = (43, 44, 43, 3) if case == "sparse" else (42, 6)
    return tuple(rows[page-1] * (1 if width == 66 else 2) for width in COLUMNS[case][0])


def check_tracks(widths, marks, expected, page, labels, offset, native, differences, cells, prefixes):
    starts = list(accumulate((w+20 for w in widths[:-1]), initial=36))
    columns = [bisect_right(starts[1:], w[0]+1) for w in labels]
    counts = tuple(columns.count(i) for i in range(len(widths)))
    if counts != expected:
        assert native, ("column lengths", page, counts)
        differences.add("column lengths")
    heights = list(prefixes)
    slot = 0
    for i, (word, column) in enumerate(zip(labels, columns, strict=True)):
        assert word[4][:6] == f"X{offset+i:05}", ("word order", page, i)
        # A table cell occupies a complete line. Start a fresh line when
        # entering or leaving the table, even midway through a wide column.
        if (i and columns[i-1] != column) or offset+i in cells or offset+i-1 in cells:
            slot = 0
        if not slot:
            heights[column] += 1
        row = heights[column]-1
        # Courier New 10 pt uses 36 pt per token and 6 pt per space.
        # Each earlier reference shifts every subsequent word in this row.
        x = starts[column] + slot*42 + 5*sum(offset+i-slot <= m < offset+i for m in marks)
        if abs(word[0]-x) > 1 or abs(word[1]-38-16*row) > 1:
            assert native, ("line position", page, i)
            differences.add("line position")
        slot = (slot + 1) % int((widths[column] + 6) // 42)
    return counts, max(heights)


def check_rule(widths, page, rows, tokens, start=0):
    bottom = min((w[1] for w in tokens if "Note" in w[4]), default=754)
    rects = [d["rect"] for d in page.get_drawings()]
    if len(widths) == 1:
        # A neighbouring grid may end or begin at either edge of this band.
        top, end = 36+16*start, 36+16*rows
        assert not any(r.width < 2 and min(end, r.y1)-max(top, r.y0) > 1 for r in rects), "divider in single column"
        return
    x = 26
    for width in widths[:-1]:
        x += width + 20
        rules = [r for r in rects if r.height > 0 and r.width < 2 and abs(r.x0-x) < 1]
        ends = [r.y1 for r in rules if abs(r.y0-36-16*start) < 1]
        assert ends, "missing divider"
        assert max(ends) >= 36+16*rows-1, "short divider"
        assert max(r.y1 for r in rules) < bottom, "divider crosses footer"


def check_icons(page, native, differences, labels, offset, floating):
    number = page.number+1
    expected = 36 if number in (1, 137) else 17 if number == 271 else 37
    frames = [cropped_box(img) for img in page.get_image_info()]
    assert len(frames) == expected, ("picture count", number)
    assert len(labels) == (expected if floating else 0), ("label count", number)
    pixels = page.get_pixmap()
    for i, box in enumerate(frames):
        if floating:
            label = labels[i]
            assert label[4][:6] == f"X{offset+i:05}", ("word order", number, i)
            assert abs(label[0]-36) < 1, ("label column", number, i)
            if abs(label[1]-40-19*i) >= 1:
                # LibreOffice joins a superscript to its label, changing the
                # extracted word's top edge only on the three reference lines.
                top = 42 if len(label[4]) > 6 else 43
                assert native and abs(label[1]-top-19*i) < 1, ("label origin", number, i)
                differences.add("label origin")
            assert abs(box.x0-83) < 1, ("column offset", number, i)
            if abs(box.width-14) >= 1:
                assert native and abs(box.width-15.18) < .1, ("frame width", number, i)
                differences.add("picture frame")
            assert abs(box.y0-19*i-39) < 1, ("line offset", number, i)
        elif abs(box.x0-36) > 1 or abs(box.width-48) > 1 or abs(box.y0-19*i-40) > 1:
            assert native and abs(box.x0-46) < 1 and abs(box.width-52) < 1 and abs(box.y0-19*i-41) < 1
            differences.add("picture frame")
        assert abs(box.height-9) < 1, ("picture height", number, i)
        x, y = round((box.x0+box.x1)/2), round((box.y0+box.y1)/2)
        assert pixels.pixel(x, y) == (255, 0, 0), ("picture ink", number, i)
        assert pixels.pixel(x, y-7) == (255, 255, 255), ("picture gap", number, i)
    return [expected]


def measure(case, path, *, native=False):
    if case not in COLUMNS:
        return measure_pages((), text.WORDS, text.MARKS, [None]*271, path, native, floating=case == "flags")
    count = {"double":114, "sparse":4}.get(case, 2)
    plan = [expected_columns(case, page) for page in range(1, count+1)]
    return measure_pages(*COLUMNS[case], plan, path, native)


def measure_pages(widths, words, marks, plan, path, native, *, reader_notes=None, floating=False, cells=(),
                  table_parts=None, edit_at=None, sections=None, reader_pages=None):
    pictures = not widths
    differences = set()
    counts, references, notes, links, destinations = [], [], [], [], []
    offset = 0
    with pymupdf.open(path) as pdf:
        if native and reader_pages and len(pdf) != len(plan):
            assert len(pdf) == reader_pages, "unexpected reader page count"
            differences.add("page count")
        else:
            assert len(pdf) == len(plan), "page count"
        for number, page in enumerate(pdf, 1):
            tokens = page.get_text("words")
            prefixes, extra_links = [0]*len(widths), []
            if table_parts:
                tokens, prefixes, extra_links = table_parts(number, tokens, native, differences)
            labels = [w for w in tokens if w[4].startswith("X")]
            if pictures:
                counts.append(check_icons(page, native, differences, labels, offset, floating))
            else:
                # A continuous section starts below the tallest preceding
                # track, with its own set of widths and column count.
                expected = plan[number-1] if number <= len(plan) else ()
                tracks = ()
                rows = 0
                for end, grid in sections or [(words, widths)]:
                    start = offset + sum(tracks)
                    if start >= end:
                        continue
                    part = labels[start-offset:end-offset]
                    if not part:
                        break
                    if sections:
                        prefixes = [rows]*len(grid)
                    first = len(tracks)
                    group, rows = check_tracks(grid, marks, expected[first:first+len(grid)], number,
                                               part, start, native, differences, cells, prefixes)
                    if not native:
                        check_rule(grid, page, rows, tokens, prefixes[0] if sections else 0)
                    tracks += group
                assert sum(tracks) == len(labels), "unexpected body text"
                if len(tracks) != len(expected):
                    assert native, ("column lengths", number, tracks)
                    differences.add("column lengths")
                counts.append(tracks)
            total = sum(counts[-1])
            local = [i for i in marks if offset <= i < offset+total]
            # Extract footers independently. PDF reading order may interleave
            # the footer of the first column with text in the second.
            marker, footers = [], []
            current = offset-1
            for i, w in enumerate(tokens):
                value = w[4]
                if value.startswith("X"):
                    current += 1
                    if current == edit_at:
                        assert value[6:] == "!", ("missing edit", current)
                    elif value[6:]:
                        marker.append((current, int(value[6:])))
                elif match := re.fullmatch(r"(\d?)Note([0-2])", value):
                    label = match[1] or tokens[i-1][4]
                    assert w[1] >= 700 and label.isdigit(), ("footer", number)
                    if w[0] > 47:
                        assert native
                        differences.add("column footer")
                    notes.append((int(match[2]), number, int(label)))
                    footers.append((w[1], w[0], int(match[2])))
                elif (value.isdigit() and i+1 < len(tokens) and tokens[i+1][4].startswith("Note")
                      and abs(w[1]-tokens[i+1][1]) < 2 and abs(w[2]-tokens[i+1][0]) < 5):
                    continue
                elif value.isdigit():
                    if pictures and not floating:
                        index = offset + round((w[1]-38)/19)
                        assert abs(w[0]-84) < 1 and abs(w[1]-38-19*(index-offset)) < 2, "picture reference"
                    else:
                        # Positioned superscripts can paint after the entire column.
                        index, = [offset+j for j, word in enumerate(labels)
                                  if abs(word[2]-w[0]) < 1 and abs(word[1]-w[1]) < 2]
                    marker.append((index, int(value)))
                else:
                    raise AssertionError(("unexpected text", value))
            # A later section can print its notes above the preceding
            # section's footer even when all three stay on the right page.
            if sections and [n for _, _, n in sorted(footers)] != sorted(n for _, _, n in footers):
                assert native, ("footnote order", number)
                differences.add("footnote order")
            marker.sort()
            if pictures and not floating and native and local and not marker:
                differences.add("missing reference")
            else:
                assert [i for i, _ in marker] == local, ("reference position", number)
                for index, (position, label) in enumerate(marker):
                    if label != 5+index:
                        assert native
                        differences.add("numbering")
                    references.append((marks.index(position), number, label))
            if not native and sys.argv[1:2] != ["--word"]:
                local_links = [(number, number, f"writer-footnote-{marks.index(i)+1}") for i in local]
                for slot, target, note in extra_links:
                    local_links.insert(slot, (number, target, f"writer-footnote-{note}"))
                destinations.extend(local_links)
                for link in page.get_links():
                    links.append((number, link.get("page", -1)+1, link.get("nameddest")))
            offset += total
    assert offset == words, "content count"
    assert sorted(n[0] for n in notes) == [0, 1, 2], "notes"
    if native and reader_notes and sorted(notes) != sorted(references):
        assert (references, notes) == reader_notes, "unexpected note ownership"
        differences.add("detached footnote")
    elif "missing reference" not in differences:
        assert sorted(notes) == sorted(references), "note ownership"
    else:
        assert [(p, n) for _, p, n in notes] == [(1, 1), (137, 1), (271, 1)]
        differences.add("numbering")
    if not native and sys.argv[1:2] != ["--word"]:
        assert links == destinations, "destinations"
    return dict(anchors_pt=dict(columns=counts, references=references, notes=notes, links=links),
                differences=sorted(differences))


CONTROLS = {"overprint":"narrow", "swapped":"double", "lost-icon":"icons", "covered-flag":"flags",
            "wrong-note":"edge", "clipped":"wide", "footer":"narrow"}


MISSING_LABELS = {"lost-neighbour": (0,"Y65"), "lost-left": (1,"X00093"), "lost-right": (0,"Y43"),
                  "lost-paragraph": (0,"X00042"), "lost-half": (0,"X00031"), "lost-edge": (0,"X00041"),
                  "lost-flow": (1,"X00126")}


def damage(name, pdf):
    if name == "swapped":
        pdf.move_page(20, 19)
    elif name == "covered-flag":
        page = pdf[270]
        box = cropped_box(page.get_image_info()[-1])
        page.draw_rect(box, color=None, fill=(1, 1, 1))
    elif name == "lost-icon":
        page = pdf[0]
        page.add_redact_annot((40, 42, 70, 46))
        page.apply_redactions(images=1, graphics=0)
    elif name == "swapped-footers":
        page = pdf[0]
        page.add_redact_annot((35, 701, 80, 735))
        page.apply_redactions(graphics=0)
        page.insert_text((37, 715), "6Note1", fontsize=10)
        page.insert_text((37, 732), "5Note0", fontsize=10)
    elif name == "third-rule":
        page = pdf[0]
        page.add_redact_annot((168, 205, 170, 216))
        page.apply_redactions(graphics=2, text=1)
    elif name in ("missing-section", "missing-rule"):
        page = pdf[0]
        if name == "missing-section":
            box, = page.search_for("X00030")
            page.add_redact_annot(box)
            page.apply_redactions(graphics=0)
        else:
            page.add_redact_annot((153, 205, 155, 216))
            page.apply_redactions(graphics=2, text=1)
    elif name == "footer":
        pdf[0].draw_line((112, 690), (112, 746), color=(0, 0, 0), width=.75)
    elif name in MISSING_LABELS:
        index, label = MISSING_LABELS[name]
        page = pdf[index]
        box, = page.search_for(label)
        page.add_redact_annot(box)
        page.apply_redactions()
    elif name == "lost-header":
        page = pdf[1]
        page.add_redact_annot((36,38,67,44))
        page.apply_redactions()
    elif name in ("wrong-note", "wrong-repeat"):
        page, note = (0,2) if name == "wrong-note" else (1,3)
        pdf.xref_set_key(pdf[page].get_links()[0]["xref"], "Dest", f"/writer-footnote-{note}")
    else:
        page = pdf[1]
        # Shift an entire continuation, preserving its page and word order.
        page.wrap_contents()
        ref = page.get_contents()[0]
        move = b"0 16" if name == "overprint" else b"-4 0"
        pdf.update_stream(ref, b"1 0 0 1 "+move+b" cm\n"+pdf.xref_stream(ref))


def check_failure(name, path, error):
    expected = {"covered-flag": ("picture ink", 271, 16),
                "swapped": ("word order", 20, 0), "lost-icon": ("picture count", 1),
                "lost-neighbour": ("parallel labels", 1),
                "lost-paragraph": ("column lengths", 1, (42, 41)), "lost-flow": ("column lengths", 2, (7, 16)),
                "lost-half": ("column lengths", 1, (31, 33)), "lost-edge": ("column lengths", 1, (40, 76)),
                "lost-left": ("column lengths", 2, (14, 30)), "lost-right": ("parallel labels", 1),
                "lost-header": ("repeated rows", 2), "wrong-repeat": "destinations",
                "swapped-footers": ("footnote order", 1), "third-rule": "missing divider",
                "missing-rule": "missing divider", "missing-section": ("column lengths", 1, (63,32)),
                "wrong-note": "destinations", "clipped": ("column lengths", 2, (18, 0)),
                "overprint": ("line position", 2, 0), "footer": "divider crosses footer"}[name]
    assert error.args == (expected,), (path, error)


if __name__ == "__main__":
    print_probes.compare(CASES, fixture, check_package, measure,
                         isolated={"flags": 360},
                         max_passes={"icons": 3, "flags": 3},
                         controls=(CONTROLS, damage, check_failure),
                         check_prints=lambda folder: print_probes.check_pages(folder, CASES))
