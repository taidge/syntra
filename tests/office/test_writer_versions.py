"""Mutate real Writer PDFs to check the boundaries of diagnosed divergences."""
import argparse
from pathlib import Path

import pymupdf

from writer_versions import consumer_pagination


def reject(source, stem, sheet, change, label):
    raw = (source/(stem+"-lo.pdf")).read_bytes()
    assert consumer_pagination(raw, stem, libreoffice=True)["result"] in {"different", "diverged"}
    with pymupdf.open(stream=raw, filetype="pdf") as doc:
        change(doc[sheet-1])
        damaged = doc.tobytes()
    try:
        consumer_pagination(damaged, stem, libreoffice=True)
    except AssertionError:
        return
    raise AssertionError((stem, label, "unexpectedly accepted altered PDF"))


def hide(page, text):
    boxes = [r["bbox"] for r in page.get_texttrace()
             if "".join(chr(c[0]) for c in r["chars"]) == text]
    assert len(boxes) == 1
    page.draw_rect(boxes[0], color=None, fill=(1, 1, 1))


def remove_link(page, label):
    box, = page.search_for(label)
    link, = [a for a in page.get_links() if a["from"].intersects(box+(0,0,5,0))]
    page.delete_link(link)


def ink(page):
    page.draw_rect((182, 326, 201, 330), color=None, fill=(0, 0, 0))


def verify(newer, older):
    for folder, last in ((newer, "Data12"), (older, "Data13")):
        reject(folder, "note-grid-edited", 3, lambda p: hide(p, last), "white last row")
    reject(newer, "note-grid", 3, ink, "ink in hidden row")
    reject(newer, "heading-edited", 2, lambda p: hide(p, "EndRow"), "covered clipped label")
    reject(newer, "ledger-tall-shared-edited", 6, lambda p: remove_link(p, "Row26"), "lost anchor")
    reject(older, "header-edited", 5, lambda p: remove_link(p, "Between"), "lost displaced link")
    reject(older, "header-shared-edited", 5, lambda p: remove_link(p, "Entry21"), "lost previous-page link")
    reject(older, "parallel-multi-cross-reverse", 7, ink, "paint on blank page")
    reject(older, "parallel-multi", 1, lambda p: p.insert_text((15,15), "Closing"), "misplaced closing")
    print("Rejected nine altered LibreOffice prints")


def check_grid(newer, older):
    from probe_note_grid import check_table_ink
    for source, last in ((newer, 19), (older/"original", 20)):
        for mark in ("hidden glyph", "visible clipped glyph") if last == 19 else ("hidden glyph",):
            with pymupdf.open(source/"early.pdf") as doc:
                page = doc[2]
                check_table_ink(page, last)
                if mark == "hidden glyph":
                    hide(page, f"Line{last}")
                else:
                    box = page.get_texttrace()[-1]["bbox"]
                    page.draw_rect(box, color=None, fill=(0, 0, 0))
                try:
                    check_table_ink(page, last)
                except AssertionError as exc:
                    assert exc.args[0][0] == mark, exc
                    continue
                raise AssertionError(mark)
    print("Detected three altered table rows")


def check_downloads(newer, older):
    """Damage copies only. Re-seal the observer log to exercise content checks."""
    import json
    import shutil
    from tempfile import TemporaryDirectory
    from writer_versions import compare_downloads, digest

    reference = compare_downloads(newer, older)
    assert reference["files"] and not any(r["changes"] or r["model"] for r in reference["files"].values())
    for fault in ("same-build", "missing-decision", "stale-pdf", "wrong-input", "changed-tree"):
        with TemporaryDirectory(dir=older.parent) as tmp:
            folder = Path(tmp)/"copy"
            shutil.copytree(older, folder)
            report = folder/"writer-breaks.json"
            receipt = folder/"uno-breaks.exit.json"
            data = json.loads(report.read_bytes())
            key = next(k for k in data["cases"] if k.endswith("-Reject"))
            if fault == "same-build":
                data["version"] = reference["versions"][0]
            elif fault == "missing-decision":
                del data["cases"][key]
            elif fault == "stale-pdf":
                (folder/(key+".pdf")).write_bytes(b"wrong")
            elif fault == "wrong-input":
                (folder/(key.removesuffix("-Reject")+".docx")).write_bytes(b"wrong")
            else:
                data["cases"][key]["after"]["tree"].pop()
            report.write_text(json.dumps(data), encoding="utf8")
            hashes = json.loads(receipt.read_bytes())
            hashes[report.name] = digest(report)
            receipt.write_text(json.dumps(hashes), encoding="utf8")
            if fault == "changed-tree":
                result = compare_downloads(newer, folder)
                assert result["files"][key]["model"] == ["after"]
                assert not result["files"][key]["changes"]
                continue
            try:
                compare_downloads(newer, folder)
            except AssertionError:
                continue
            raise AssertionError(fault)
    print("Detected five altered Writer download pairs")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("newer", type=Path, help="LibreOffice 26.8.3.1 split run")
    parser.add_argument("older", type=Path, help="LibreOffice 26.2.7.3 split run")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--downloads", action="store_true", help="use the two inline-break readback folders")
    mode.add_argument("--grid", action="store_true", help="use the two probe_note_grid output folders")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Checks require assertions")
    if args.grid:
        check_grid(args.newer, args.older)
    elif args.downloads:
        check_downloads(args.newer, args.older)
    else:
        verify(args.newer, args.older)
