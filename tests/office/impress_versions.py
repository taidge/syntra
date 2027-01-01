"""Reprint validated PPTX backgrounds on two Impress builds outside the UNO session."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys

import pymupdf
from PIL import Image, ImageChops
from print_probes import compare_prints, digest, page_values, ROOT
from repacked_pages import convert

sys.path[:0] = [str(ROOT/"e2e/tests"), str(ROOT/"crates/export/tests")]
import background_cases
import impress_pages

NAMES = [stem+suffix for stem in background_cases.CASES for suffix in ("", "-edited")]


def collect(source, folder, program):
    folder.mkdir()
    version = subprocess.check_output([program, "--version"], timeout=60)
    (folder/"version.txt").write_bytes(version)
    inputs = [shutil.copyfile(source/(name+".pptx"), folder/(name+".pptx")) for name in NAMES]
    convert(program, folder, folder, inputs, timeout=240)


def read(source, folder):
    version = (folder/"version.txt").read_text(encoding="utf8").strip()
    assert version.startswith("LibreOffice ") and len(version.split()) >= 3
    for suffix in (".pptx", ".pdf"):
        assert {p.stem for p in folder.glob("*"+suffix)} == set(NAMES), folder
    files = {}
    for name in NAMES:
        doc, pdf = folder/(name+".pptx"), folder/(name+".pdf")
        assert digest(doc) == digest(source/doc.name), doc
        with pymupdf.open(pdf) as pages:
            metadata = pages.metadata
            assert metadata["creator"] == "Impress" and metadata["producer"].split()[:2] == version.split()[:2], pdf
        files[name] = dict(sha256=digest(doc), pdf_sha256=digest(pdf))
    results = {}
    for kind, case in background_cases.CASES.items():
        entries = {name:files[name] for name in (kind, kind+"-edited")}
        rendered = impress_pages.verify_background(folder, case, entries)
        if kind == "patterns":
            patches = rendered["patches"]
        for name in entries:
            original = name == kind
            colors = case.pixels((folder/(name+".pdf")).read_bytes(), original=original)
            results[name] = case.differences(colors, original=original)
    geometry = background_cases.pattern_geometry(folder/"patterns.pdf")
    assert geometry == background_cases.pattern_geometry(folder/"patterns-edited.pdf"), folder
    return dict(version=version, files=files, geometry=geometry, patches=patches, differences=results)


def chart_axis(page):
    # The seven chart ticks are the only digits on this slide.
    ticks = [g for g in page_values(page)["glyphs"] if g[0].isdigit()]
    grid = sorted({round(r.y0, 2) for path in page.get_drawings()
                   if (r := path["rect"]).height < .01 and r.width > page.rect.width/2}, reverse=True)
    return dict(ticks=ticks, grid=grid)


def tile_grid(page):
    # For these PNGs Impress draws a full red tile, then three quadrants.
    tiles = [d["rect"] for d in page.get_drawings() if d["fill"] == (1, 0, 0)]
    return dict(count=len(tiles), x=sorted({round(r.x0, 2) for r in tiles}),
                y=sorted({round(r.y0, 2) for r in tiles}))


def background_detail(first, second):
    def image(page):
        pix = page.get_pixmap()
        return Image.frombytes("RGB", (pix.width, pix.height), pix.samples)

    details = {}
    for stem, numbers, measure in (("schemes", (1,), chart_axis), ("formats", (4, 5, 6), tile_grid)):
        with pymupdf.open(first/(stem+".pdf")) as left, pymupdf.open(second/(stem+".pdf")) as right:
            for number in numbers:
                a, b = left[number-1], right[number-1]
                assert a.rect == b.rect, (stem, number)
                red, green, blue = ImageChops.difference(image(a), image(b)).split()
                delta = ImageChops.lighter(ImageChops.lighter(red, green), blue)
                details[f"{stem}-{number}"] = dict(first=measure(a), second=measure(b),
                    bounds=delta.getbbox(), pixels=delta.width*delta.height-delta.histogram()[0])
    return details


def compare(source, first, second):
    for case in background_cases.CASES.values():
        assert (source/case.source.name).read_bytes() == case.source.read_bytes()
        case.check((source/case.edited).read_bytes())
    left, right = read(source, first), read(source, second)
    assert left["version"].split()[1] != right["version"].split()[1], "expected two Impress versions"
    changes = {key:[i for i,(a,b) in enumerate(zip(left[key], right[key], strict=True), 1) if a != b]
               for key in ("geometry", "patches")}
    changes["differences"] = [name for name in NAMES if left["differences"][name] != right["differences"][name]]
    for key, changed in changes.items():
        if not changed:
            del right[key]  # Identical readings are stored once.
    prints = {name:compare_prints(first/(name+".pdf"), second/(name+".pdf")) for name in NAMES}
    details = background_detail(first, second)
    for key, result in details.items():
        stem, number = key.split("-")
        assert bool(result["pixels"]) == (int(number) in prints[stem]["changes"].get("pixels", []))
    return dict(readers=[left, right], changed=changes, prints=prints, detail=details)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="current Office test output")
    parser.add_argument("folder", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--programs", nargs=2, type=Path, metavar=("FIRST", "SECOND"), help="two soffice paths")
    mode.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Verification requires Python assertions")
    root = args.folder.resolve()
    first, second = root/"first", root/"second"
    report = root/"backgrounds.json"
    if args.programs:
        root.mkdir()
        for program, folder in zip(args.programs, (first, second), strict=True):
            collect(args.source, folder, program)
    result = compare(args.source, first, second)
    if args.verify:
        assert json.loads(report.read_bytes()) == json.loads(json.dumps(result)), "inconsistent comparison"
    else:
        report.write_text(json.dumps(result, indent=2), encoding="utf8")
    print([r["version"] for r in result["readers"]], result["changed"])
    print("Changed pages", {k:r["changes"] for k,r in result["prints"].items() if r["changes"]})
