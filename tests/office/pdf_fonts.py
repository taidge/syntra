"""Record the fonts in rendered text, including explicit pages without text."""
from hashlib import sha256
import pymupdf


def inspect(data, expected=None, *, bounds=False):
    digest = sha256(data).hexdigest()
    if expected is not None:
        assert digest == expected, "Wrong PDF for font observations"
    pages = []
    with pymupdf.open(stream=data, filetype="pdf") as doc:
        for page in doc:
            spans = []
            # Image-only pages cannot establish which font drew the glyphs.
            for block in page.get_text("dict", flags=pymupdf.TEXTFLAGS_DICT & ~pymupdf.TEXT_PRESERVE_IMAGES)["blocks"]:
                for line in block.get("lines", []):
                    for span in line["spans"]:
                        if not span["text"].strip():
                            continue
                        assert span["font"] and span["size"] > 0
                        spans.append(dict(text=span["text"], face=span["font"], points=round(span["size"], 2),
                                          origin=[round(x, 2) for x in span["origin"]]))
                        if bounds:
                            spans[-1]["x"] = [round(span["bbox"][i], 2) for i in (0, 2)]
            pages.append(dict(page=page.number + 1, spans=spans))
    assert pages
    return dict(sha256=digest, pages=pages)
