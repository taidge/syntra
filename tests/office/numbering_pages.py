"""Check label order, restart rules and geometry before and after review."""
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

import pymupdf

from repacked_pages import FIXTURES, convert, digest


sys.path.insert(0, str(FIXTURES.parent))
import writer_numbering


EXPECTED = ["1.", "1.3", "<8>", "(1)", "(2)", "1.4", "<9>", "(1)", "1.",
            "1.3", "<2>", "<10>", "2.", "2.5", "<8>", "(1)", "<3>"]


def cases(folder):
    decimal = (FIXTURES/"writer-numbering.docx", folder/"numbering-edited.docx", folder/"numbering-saved.docx")
    for path, first in zip(decimal, ("item0", "edited0", "saved0"), strict=True):
        yield path, [(label, f"item{i}" if i else first) for i, label in enumerate(EXPECTED)]
    for stage in ("accepted", "rejected"):
        yield folder/f"list-{stage}.docx", writer_numbering.contents(stage)


def inputs(folder):
    return [path for path, _ in cases(folder)]


def check_gap(label, text, advance, gap, final_letter=54, grid=36):
    if label == "•":
        assert abs(gap) < 0.5, (text, gap)
    elif label in ("I.", "II."):
        assert 1 < gap < 7, (text, gap)
    else:
        # Positions measured from each marker, including implicit grid stops.
        # The item16 marker starts 15pt from the margin, so 72pt is 57pt away.
        stops = {"item9": [3, 9, 48], "item10": [4, 11, 21, 43.5, 60],
                 "item11": [6, 14, 26, grid, grid*2], "item13": [18, final_letter],
                 "item16": [4, 11, 12, 17, grid-15, 2*grid-15]}
        candidates = stops.get(text, [18, 36] if "-" in label else [grid, grid*2])
        expected = next((p for p in candidates if p >= advance-gap + 1), None)
        assert expected is not None, (text, advance, gap)
        assert abs(advance - expected) < 0.6, (text, advance, expected)


def bounds(group):
    rect = pymupdf.Rect()
    for _, box, _ in group:
        rect.include_rect(box)
    return rect


def printed(data, rows, name, *, final_letter=54, grid=36):
    mixed = any(label == "•" for label, _ in rows)
    lines = []
    with pymupdf.open(stream=data, filetype="pdf") as pdf:
        assert len(pdf) == 1, name
        page = pdf[0]
        # With suff=nothing the bullet and body can form a single PDF word.
        # Use glyph boxes to keep that case distinct from a lost label.
        for block in page.get_text("rawdict")["blocks"]:
            for line in block.get("lines", []):
                for span in line["spans"]:
                    for char in span["chars"]:
                        c = char["c"]
                        if c.isspace() or c in "\u200e\u200f":
                            continue
                        box = pymupdf.Rect(*char["bbox"])
                        assert page.rect.contains(box), (name, c, box)
                        center = (box.y0 + box.y1)/2
                        if not lines or abs(center-lines[-1][0]) >= 3:
                            lines.append((center, []))
                        lines[-1][1].append((c, box, span["flags"]))
    labels, positions, geometry, differences = [], [], [], []
    assert len(lines) == len(rows), (name, ["".join(g[0] for g in line) for _, line in lines])
    for i, ((expected, text), (_, glyphs)) in enumerate(zip(rows, lines, strict=True), 1):
        raw = "".join(g[0] for g in glyphs)
        rtl = mixed and text == "item9"
        if rtl and raw.startswith(text):
            body, marker = glyphs[:len(text)], glyphs[len(text):]
        else:
            assert raw.endswith(text), (name, text, raw)
            marker, body = glyphs[:-len(text)], glyphs[-len(text):]
        assert marker, (name, text)
        label = "".join(g[0] for g in marker)
        m, b = bounds(marker), bounds(body)
        assert not positions or b.y0 > positions[-1]
        gap = m.x0-b.x1 if rtl else b.x0-m.x1
        advance = m.x1-b.x1 if rtl else b.x0-m.x0
        assert gap >= -0.5, (name, text, label, m, b)
        labels.append(label)
        positions.append(round(b.y0, 2))
        metric = dict(advance=round(advance,2), gap=round(gap,2), flags=marker[0][2], body_flags=body[0][2])
        geometry.append(metric)
        if label != expected:
            differences.append(dict(paragraph=i, expected=expected, printed=label))
        if mixed:
            if (metric["flags"] & 18) != (18 if "-" in expected else 0) or metric["body_flags"] & 18:
                differences.append(dict(paragraph=i, font_style=metric))
            try:
                check_gap(expected, text, advance, gap, final_letter, grid)
            except AssertionError:
                differences.append(dict(paragraph=i, spacing=metric))
    return dict(labels=labels, top_pt=positions, geometry=geometry, differences=differences)


def compare(folder):
    files = {}
    for source, rows in cases(folder):
        path = folder/"numbering-pages"/(source.stem + ".pdf")
        files[source.name] = dict(sha256=digest(source), pdf_sha256=digest(path),
                                  **printed(path.read_bytes(), rows, source.name))
    for key in ("labels", "top_pt"):
        assert files["numbering-edited.docx"][key] == files["numbering-saved.docx"][key], key
    return files


def evidence(folder):
    report = json.loads((folder/"numbering-pages.json").read_bytes())
    assert report["version"].startswith("LibreOffice ") and report["script"] == digest(Path(__file__))
    assert report["files"] == compare(folder)
    assert report["result"] == outcome(report["files"])
    return report


def outcome(files):
    return "differences" if any(f["differences"] for f in files.values()) else "matched"


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Printed numbering checks require assertions")
    folder = Path(sys.argv[2]).resolve(strict=True)
    output = folder/"numbering-pages"
    output.mkdir()
    version = subprocess.check_output([sys.argv[1], "--version"], timeout=30).decode().strip()
    with TemporaryDirectory(dir=folder.parent) as tmp:
        convert(sys.argv[1], Path(tmp), output, inputs(folder))
    files = compare(folder)
    report = dict(version=version, script=digest(Path(__file__)), files=files, result=outcome(files))
    (folder/"numbering-pages.json").write_text(json.dumps(report, indent=2), encoding="utf8")
    print(version, evidence(folder)["result"], {k: len(v["differences"]) for k, v in files.items()})
