"""Validate a print made by the native Word fixture runner."""
import json
from pathlib import Path
import sys

import pymupdf

import numbering_pages
import writer_folios


def inspect(sample, pdf, target):
    if sample == "inline-pending.docx":
        from break_readback import inline_pages
        assert target in ("accepted", "rejected")
        return dict(pages=inline_pages(pdf, target == "accepted"), differences=[])
    if "-breaks-" in sample or sample == "source-pending.docx":
        with pymupdf.open(pdf) as document:
            return writer_folios.break_pages(document, target)
    final_letter = 54
    if sample in ("baseline.docx", "direct-only.docx", "move-direct.docx", "move-level.docx",
                  "grid-32.docx", "grid-36.docx"):
        assert target == "accepted"
        expected = "list-accepted.docx"
        if sample == "move-direct.docx":
            final_letter = 72
    elif sample in ("writer-list-overrides.docx", "list-pending.docx"):
        assert target in ("accepted", "rejected")
        expected = f"list-{target}.docx"
    else:
        assert target == (sample[5:-5] if sample.startswith("list-") else "decimal")
        expected = sample
    rows = {path.name: rows for path, rows in numbering_pages.cases(Path("."))}
    return numbering_pages.printed(pdf.read_bytes(), rows[expected], sample, final_letter=final_letter,
                                   grid=32 if sample=="grid-32.docx" else 36)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Word print checks require assertions")
    result = inspect(sys.argv[1], Path(sys.argv[2]), sys.argv[3])
    print(json.dumps(result))
    if result["differences"]:
        raise SystemExit(1)
