"""Verify the files downloaded in the four-editor PDF workflow, in PDF points."""
import hashlib
import json
from pathlib import Path
import sys

import pymupdf as pdf


WHITE = (255, 255, 255)
# (page size, [(text, left, top, background)]) in presentation order.
CASES = {
    "writer": ((595.28, 841.89), [("PDF writer \u4e2d\u6587\u5bfc\u51fa", 72, 72, WHITE),
                                   ("Writer second page", 72, 72, WHITE)]),
    "calc": ((841.89, 595.28), [("PDF calc \u4e2d\u6587\u5bfc\u51fa 42", 30, 30, WHITE)]),
    "slides": ((960, 540), [("PDF slides \u4e2d\u6587\u5bfc\u51fa", 75, 75, (23, 37, 84)),
                            ("Second slide", 75, 75, (243, 244, 246))]),
    "whiteboard": ((1440, 810), [("PDF whiteboard \u4e2d\u6587\u5bfc\u51fa", 60, 60, WHITE)]),
}


def close(actual, expected, tolerance):
    return all(abs(x-y) <= tolerance for x, y in zip(actual, expected, strict=True))


def check(document, kind):
    size, pages = CASES[kind]
    assert len(document) == len(pages), "page-count"
    observed = []
    for page, (label, x, y, background) in zip(document, pages, strict=True):
        assert not page.rotation and close(page.rect[2:], size, 1), "page-size"
        text = page.get_text()
        assert "".join(text.split()) == "".join(label.split()), "text-order"
        words = page.get_text("words")
        assert close(words[0][:2], (x, y), 12), "text-position"
        raster = page.get_pixmap()
        assert close(raster.pixel(4, 4), background, 2), "background"
        for word in words:
            rect = pdf.Rect(word[:4])
            assert page.rect.contains(rect), "clipping"
            # Extractable text can be completely obscured by a later paint.
            clip = page.get_pixmap(clip=rect)
            assert any(not close(clip.pixel(i, j), background, 40)
                       for j in range(clip.height) for i in range(clip.width)), "visibility"
        if kind == "slides":
            images = page.get_image_info()
            assert len(images) == 1 and close(images[0]["bbox"], (75, 187.5, 225, 262.5), 1), "image"
            assert close(raster.pixel(150, 220), WHITE, 2), "image-painted"
        observed.append(dict(text=text, size=list(page.rect)[2:], words=words,
                             background=raster.pixel(4, 4)))
    return observed


def check_edits(report, files):
    # Text added by the editor is painted page content, not a PDF /Annot.
    # PyMuPDF reports unrotated coordinates. Rotate into the view used to click.
    with pdf.open(stream=files["source.pdf"], filetype="pdf") as source, \
         pdf.open(stream=files["reordered.pdf"], filetype="pdf") as saved:
        assert [p.rotation for p in source] == [0, 0]
        assert [p.rotation for p in saved] == [90, 0]
        assert len(report["placements"]) == 2

        def lines(page):
            result = {}
            for block in page.get_text("dict", flags=pdf.TEXTFLAGS_DICT & ~pdf.TEXT_PRESERVE_IMAGES)["blocks"]:
                for line in block["lines"]:
                    spans = line["spans"]
                    text = "".join(s["text"] for s in spans)
                    assert text not in result
                    result[text] = dict(origin=spans[0]["origin"], box=line["bbox"], direction=line["dir"])
            return result

        notes = ["PDF annotation 中文", "再次批注"]
        pages = []
        for index, label in enumerate(["PDF source first page", "PDF source second page"]):
            page = saved[1-index]
            original = source[index]
            assert tuple(original.mediabox) == tuple(page.mediabox) == (0, 0, 612, 792)
            before, after = lines(original), lines(page)
            assert set(before) == {label} and set(after) == {label, *(notes if index else [])}
            assert before[label] == after[label] and close(after[label]["origin"], (60, 92), .1)
            for p in [original, page]:
                images = p.get_image_info(hashes=True)
                assert len(images) == index
                if images:
                    assert close(images[0]["bbox"], (300, 532, 360, 572), .1)
                    assert images[0]["digest"].hex() == "5a3cbc6c48330ac18b1cfe605cecf744"
            for item in after.values():
                box = pdf.Rect(item["box"]) * page.rotation_matrix
                assert page.rect.contains(box)
                item["display_box"] = list(box)
                clip = page.get_pixmap(clip=box)
                assert min(clip.samples) < 150
            pages.insert(0, dict(rotation=page.rotation, text=after))
            if not index:
                continue
            raster = page.get_pixmap()
            # Clockwise rotation maps the original red/green top row to the right edge.
            for x, y, expected in [(250,315,(255,0,0)), (250,345,(0,255,0)),
                                   (230,315,(0,0,255)), (230,345,(255,190,0))]:
                assert close(raster.pixel(x,y), expected, 10)
            pages[0]["image"] = list(pdf.Rect(images[0]["bbox"]) * page.rotation_matrix)
            for j, (x, y, width, height) in enumerate(report["placements"]):
                note = after[notes[j]]
                assert close(note["direction"], (0,-1) if j else (1,0), .001)
                origin = pdf.Point(note["origin"])
                if j:
                    origin *= page.rotation_matrix
                w, h = (792,612) if j else (612,792)
                assert close(origin, (w*x/width, h*y/height), 1.5), (note, x, y)
    return pages


def corrupt(doc, reason):
    if reason == "text-order":
        doc.move_page(1, 0)
    elif reason == "page-size":
        doc[0].set_rotation(90)
    elif reason == "page-count":
        doc.delete_page(1)
    else:
        doc[0].draw_rect(pdf.Rect(30, 25, 700, 155), color=None, fill=(1, 1, 1))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("PDF verification requires assertions")
    directory = Path(sys.argv[1])
    report = dict(reader=pdf.VersionBind, script_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                  files={}, controls=[])
    for kind in CASES:
        data = (directory / (kind + ".pdf")).read_bytes()
        with pdf.open(stream=data, filetype="pdf") as doc:
            report["files"][kind] = dict(sha256=hashlib.sha256(data).hexdigest(), pages=check(doc, kind))
    for reason in ("text-order", "page-count", "page-size", "visibility"):
        with pdf.open(directory/"writer.pdf") as doc:
            corrupt(doc, reason)
            with pdf.open(stream=doc.tobytes(), filetype="pdf") as changed:
                try:
                    check(changed, "writer")
                except AssertionError as error:
                    if str(error) != reason:
                        raise
                    report["controls"].append(reason)
                else:
                    raise AssertionError(f"Missed {reason} corruption")
    print(json.dumps(dict(result="passed", **report)))
