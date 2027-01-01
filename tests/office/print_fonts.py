"""Compare real Chromium prints made by the server's compare_print_fonts test."""
from hashlib import sha256
import json
from pathlib import Path
import statistics
import sys

import pymupdf


EXPECTED = {
    "anchors": ["PaperTitle", "ContentTitle"],
    "citations": ["FirstNote", "SecondNote", "LastNote"],
    "columns": ["West", "East"],
    "pictures": ["LeftText", "RightText"],
    "symbols": ["École Ω", "Az • ΕΛΛΑΣ — Привет → ①"],
    "margin": ["中文页眉", "Margin text"],
    "body": ["Header", "中文正文"],
}
MODES = ("actual", "reference")
FULL = 10_539_216
COMPACT = 234_764


def compare_page(actual, reference, key):
    assert actual.rect == reference.rect, (key, 'page')
    assert actual.get_text("words") == reference.get_text("words"), (key, "words")
    # Compare every glyph origin, outline placement and advance, including
    # punctuation and spaces. Object IDs and embedded subset names can vary.
    def glyphs(page):
        return [(s["size"], s["color"], c) for b in page.get_text("rawdict", flags=0)["blocks"]
                for line in b["lines"] for s in line["spans"] for c in s["chars"]]

    assert glyphs(actual) == glyphs(reference), (key, "glyphs")
    assert actual.get_pixmap(dpi=144).samples == reference.get_pixmap(dpi=144).samples, (key, "pixels")
    return actual.get_text()


def controls(source):
    # Keep the original intact. Invisible text and a drawing exercise
    # different comparisons, even when the other representation is unchanged.
    changes = {
        "page": lambda p: p.set_cropbox(p.rect + (0, 0, -1, 0)),
        "words": lambda p: p.insert_text((40, 40), "extra", render_mode=3),
        "pixels": lambda p: p.draw_rect((20, 20, 30, 30), fill=(0, 0, 0)),
    }
    for kind, change in changes.items():
        with pymupdf.open(source) as saved, pymupdf.open(source) as changed:
            change(changed[0])
            try:
                compare_page(changed[0], saved[0], "control")
            except AssertionError as error:
                assert error.args == (("control", kind),), error
            else:
                raise AssertionError(f"Missed {kind} corruption")


def verify(root):
    records = json.loads((root / "prints.json").read_bytes())
    rows = {(r["case"], r["mode"]): r for r in records}
    assert len(rows) == len(records)
    assert rows.keys() == {(case, mode) for case in EXPECTED for mode in MODES}
    times = {mode: [] for mode in MODES}
    pages = saved = 0
    for case, labels in EXPECTED.items():
        small = case not in ("margin", "body")
        files = []
        for mode in MODES:
            row = rows[case, mode]
            assert row["font_bytes"] == (COMPACT if small and mode == "actual" else FULL), row
            path = root / f"{case}-{mode}.pdf"
            assert row["sha256"] == sha256(path.read_bytes()).hexdigest(), path
            files.append(path)
            if small:
                times[mode].append(row["elapsed_us"] / 1000)
        delta = rows[case, "reference"]["workspace_bytes"] - rows[case, "actual"]["workspace_bytes"]
        delta -= len("<!--文-->".encode())
        assert delta == (4 * ((FULL + 2) // 3 - (COMPACT + 2) // 3) if small else 0), case
        saved += delta
        with pymupdf.open(files[0]) as actual, pymupdf.open(files[1]) as reference:
            assert len(actual) == len(reference) > 0, case
            text = "\n".join(compare_page(a, b, (case, i)) for i, (a, b)
                             in enumerate(zip(actual, reference, strict=True)))
            assert all(label in text for label in labels), (case, labels)
            pages += len(actual)
    controls(root / "symbols-actual.pdf")
    print(f"Matched {len(EXPECTED)} pairs and {pages} pages at 144 dpi, saved {saved} HTML bytes")
    print("Compact cases only, median duration in ms", {m: statistics.median(t) for m, t in times.items()})


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Print comparison requires assertions")
    verify(Path(sys.argv[1]))
