"""Check physical column widths, final-page balance and continued footnote ownership."""
import re
import sys
from functools import partial

import pymupdf

import print_probes
import probe_forced_layout as layout
from writer_pagination import note_paragraph


# Per page, in section order, the number of words in each track.
# At 16 pt pitch, the 17-line tail and Note1 leave 31 lines for text.
# The remaining 37 words require 13 rows at one + two words per row.
CASES = {
    "single-first": (((40,),), ((31,62),), ((13,24),)),
    "single-last": (((10,20),), ((124,),), ((30,),)),
    "single-long": (((8,),), ((160,),), ((32,), (48,22))),
    "flow": (((10,20),), ((31,62),), ((13,24),)),
    "reverse-flow": (((20,10),), ((62,31),), ((26,11),)),
    "flip": (((10,20),), ((62,31),), ((26,11),)),
    "three-first": (((10,10,10),), ((62,31),), ((26,11),)),
    "equal-three": (((10,20),), ((31,31,31),), ((13,13,11),)),
    "single-between": (((10,20),), ((60,), (32,16)), ((28,14),)),
    "blocks": (((10,20),), ((15,30), (16,32)), ((14,28),)),
}
TAIL = [f"N{i:03}" for i in range(65)]


def fixture(case):
    return layout.fixture(case, extra_notes={1: "".join(map(note_paragraph, TAIL))})


def check_package(path):
    layout.check_document(path.stem, path.read_bytes(), continuation=TAIL)


def check_numbers(page, tokens, refs, body, headings, marks, offset, *, word):
    number = page.number+1
    local = [i for i,n in refs if n == number]
    if not word:
        links = page.get_links()
        assert len(links) == len(local), ("link count", number)
    # Chromium emits named links. Word may instead merge either label into
    # its text run, so check its printed ink independently of PDF bookmarks.
    for seq, i in enumerate(local, 5):
        label = str(seq)
        text = body[marks[i] - offset]
        digits = [w for w in tokens if w[4] == label]
        if word:
            assert text[4][6:] == label or any(abs(w[0]-text[2]) <= 2 and abs(w[1]-text[1]) < 5
                                                for w in digits), ("reference label", i)
            note, = [w for w in headings if w[4].endswith(f"Note{i}")]
            assert note[4].startswith(label) or any(0 <= note[0]-w[2] < 7 and abs(w[1]-note[1]) < 5
                                                     for w in digits), ("note label", i)
        else:
            link = links[seq-5]
            box = link["from"]
            assert (link.get("page"), link.get("nameddest")) == (number-1, f"writer-footnote-{i+1}"), "destination"
            assert abs(box.x0-text[2]) < 1 and abs(box.y0-text[1]) < 2, "reference position"
            assert len(digits) == 2 and any(box.intersects(pymupdf.Rect(w[:4])) for w in digits), "numbering"


def measure(case, path, *, native=False, word=False):
    _, lengths, marks, _ = layout.CASES[case]
    pages, refs, notes, tail = [], [], [], []
    reference_labels, note_labels = {}, {}
    differences = set()
    offset = 0
    sections = layout.section_grids(case)
    with pymupdf.open(path) as pdf:
        for number, page in enumerate(pdf, 1):
            tokens = page.get_text("words")
            body = [w for w in tokens if w[4].startswith("X")]
            parts = [w for w in tokens if re.fullmatch("N[0-9]{3}", w[4])]
            headings = [w for w in tokens if "Note" in w[4]]
            assert body or headings or parts, ("empty sheet", number)
            for w in body:
                assert w[4][:6] == f"X{offset:05}", ("body order", number)
                if offset in marks:
                    refs.append((marks.index(offset), number))
                    if native:
                        assert w[4][6:].isdigit(), ("missing reference", offset)
                        reference_labels[marks.index(offset)] = int(w[4][6:])
                else:
                    assert len(w[4]) == 6, ("unexpected reference", offset)
                offset += 1
            for w in headings:
                match = re.fullmatch(r"(\d?)Note([0-2])", w[4])
                assert match, ("note text", w[4])
                notes.append((int(match[2]), number))
                if native:
                    note_labels[int(match[2])] = int(match[1])
            tail.extend((w[4], number) for w in parts)
            if not native:
                assert number <= len(CASES[case]), "extra sheet"
                check_columns(page, body, tokens, offset-len(body), sections, marks, CASES[case][number-1])
                assert all(35 <= w[0] and w[2] <= 232 and 35 <= w[1] and w[3] <= 753
                           for w in tokens), ("page bounds", number)
                if body and (parts or headings):
                    assert max(w[3] for w in body) <= min(w[1] for w in parts+headings), ("overlap", number)
                assert all(b[1]-a[1] >= 10 for a,b in zip(parts, parts[1:])), ("stacked lines", number)
                check_numbers(page, tokens, refs, body, headings, marks, offset-len(body), word=word)
            pages.append((len(body), len(parts)))
    assert offset == sum(lengths), "body count"
    assert [word for word, _ in tail] == TAIL, "continuation order"
    assert notes and tail[0][1] == notes[0][1] and tail[-1][1] > tail[0][1], "continuation span"
    if native:
        for i, label in note_labels.items():
            assert reference_labels[i] == label, "reference label"
        for seq, (i, number) in enumerate(refs):
            expected = 5 + sum(n == number for _,n in refs[:seq])
            if reference_labels[i] != expected:
                differences.add("numbering")
        if notes != refs:
            # Restrict known reader defects to the exact affected inputs and
            # reference/definition pages. A different omission is a failure.
            if case in ("flow", "flip", "three-first", "equal-three"):
                assert notes == [(0,2),(2,4)]
                differences.add("missing Note1")
            else:
                assert case in ("single-last", "single-between", "blocks")
                assert notes == [(0,2),(1,3),(2,4)]
            assert refs == [(0,1),(1,1 if case == "blocks" else 2),(2,4)]
            differences.add("detached note")
    else:
        assert notes == refs, "note ownership"
        expected = (60,5,0) if case == "single-long" else (48,17,0)
        assert tuple(n for _,n in pages) == expected, "continuation split"
    return dict(anchors_pt=dict(pages=pages, references=refs, notes=notes, labels=reference_labels),
                differences=sorted(differences))


def damage(name, pdf):
    if name == "wrong-width":
        page = pdf[2]
        word = [w for w in page.get_text("words") if w[4].startswith("X")][-1]
        page.add_redact_annot(pymupdf.Rect(word[:4]) + (1, 2, -1,-2))
        page.apply_redactions(graphics=0)
        page.insert_text((word[0]-5,word[1]+8), word[4], fontname="cour", fontsize=10)
    elif name == "lost-divider":
        page = pdf[2]
        page.add_redact_annot((111, 40, 113, 80))
        page.apply_redactions(graphics=2)
    elif name == "missing-link":
        page = pdf[0]
        page.delete_link(page.get_links()[0])
    else:
        page = pdf[1]
        box, = page.search_for("N064")
        page.add_redact_annot(box + (1, 2, -1, -2))
        page.apply_redactions(graphics=0)


def check_failure(name, path, error):
    reason = {"missing-link": ("link count", 1), "lost-tail": "continuation order",
              "lost-divider": "missing divider", "wrong-width": ("line position", 3, 36)}[name]
    assert error.args == (reason,), (path, error)


def check_columns(page, body, tokens, offset, sections, marks, groups):
    # A one-point continuation anchor precedes the first row of sheet two.
    start = 1/16 if page.number == 1 else 0
    for counts in groups:
        section = next(s for s in sections if s["end"] > offset)
        widths = section["widths"]
        size = sum(counts)
        assert size <= len(body) and offset+size <= section["end"], ("section size", page.number+1)
        _, end = layout.lines.check_tracks(widths, marks, counts, page.number+1, body[:size],
                                          offset, False, set(), (), (start,)*len(widths))
        layout.lines.check_rule(widths, page, end, tokens, start)
        start = end
        body = body[size:]
        offset += size
    assert not body, ("excess text", page.number+1)


def check_prints(folder):
    print_probes.check_pages(folder, CASES)
    for case in CASES:
        file = case + ".pdf"
        assert print_probes.pages(folder/file) == print_probes.pages(folder.parent/file), case


if __name__ == "__main__":
    controls = {"missing-link": "single-first", "lost-tail": "single-long",
                "lost-divider": "flow", "wrong-width": "single-first"}
    read = partial(measure, word=sys.argv[1:2] == ["--word"])
    print_probes.compare(CASES, fixture, check_package, read, check_prints=check_prints,
                         word_expectations=layout.section_grids,
                         controls=(controls, damage, check_failure))
