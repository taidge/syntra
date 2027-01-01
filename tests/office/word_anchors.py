"""Check the last eight pages of the Word binding-edge fixture in points."""
import json
from pathlib import Path
import sys

import pymupdf

sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"crates/export/tests"))
from writer_anchors import LINKS, PAGES, POSITIONS


def measure(path):
    rows = {}
    differences = []
    with pymupdf.open(path) as doc:
        if len(doc) != len(PAGES):
            raise ValueError(f"Expected {len(PAGES)} sheets, got {len(doc)}")
        for i in range(8, len(doc)):
            page = doc[i]
            name = PAGES[i]
            x, y = POSITIONS[i]
            w, h = (18, 24) if i >= 12 else (75, 84)
            target = (x, y, x+w, y+h)
            links = page.get_links()
            pix = page.get_pixmap()
            r, g, b = pix.pixel(round(x+w*.2), round(y+h*.21))
            rows[name] = dict(page=i+1, target=target, rgb=[r,g,b],
                              links=[dict(uri=v.get("uri"), rect=list(v["from"])) for v in links])
            if (abs(page.rect.width-432)>1 or abs(page.rect.height-360)>1
                    or name+"Title" not in page.get_text() or len(links) != 1
                    or links[0].get("uri") != LINKS[1]
                    or any(abs(a-b)>1.1 for a,b in zip(links[0]["from"],target))
                    or not (r<50 and g>145 and b<100)):
                differences.append(name)
    return dict(sheets=rows, differences=differences)


if __name__ == "__main__":
    report = measure(sys.argv[1])
    print(json.dumps(report))
    sys.exit(bool(report["differences"]))
