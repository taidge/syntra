"""Compare page-relative note pictures on identical paper in two readers."""
import sys

from note_wrap import (FIELDS, RESTART, check_docx, check_flow, damage,
                       note_numbers, picture_boxes, source)
from print_probes import compare


def measure(name, path, native=False):
    import pymupdf
    variant = name.removeprefix("note-")
    if not native:
        # Word does not emit Syntra's internal PDF destination names.
        check_flow(path.read_bytes(), variant, edited=False,
                   reopened=path.stem.endswith("-reopened"), check_links=sys.argv[1:2]!=["--word"])
    frames = {"footnote":[], "endnote":[]}
    covered = set()
    top_bottom = []
    differences = []
    with pymupdf.open(path) as pdf:
        sizes = [[round(v,2) for v in (p.rect.width,p.rect.height)] for p in pdf]
        assert all(abs(w-595.3)<1 and abs(h-841.9)<1 for w,h in sizes), sizes
        numbers, closing = note_numbers(pdf)
        second = "IV" if variant in RESTART else "V"
        if [n for _,n in numbers]!=["IV","IV",second,second]:
            differences.append("footnote numbers")
        if variant in FIELDS and closing!=[[3,"3"]]:
            differences.append("closing page")
        if len(pdf)!=4:
            differences.append("page count")
        for page in pdf:
            boxes = picture_boxes(page)
            if not boxes:
                continue
            pixels = page.get_pixmap(annots=False)
            for box in boxes:
                # Use the top strip even if the second drawing covers the first.
                r,g,b = pixels.pixel(round(box.x0+5),round(box.y0+2))
                assert max(r,g)>150 and abs(r-g)>100 and b<100
                key = "footnote" if r>g else "endnote"
                frames[key].append([page.number+1,*[round(v,2) for v in box]])
                if name=="note-exclusion":
                    for x,y,right,bottom,word,*_ in page.get_text("words"):
                        if not box.y0 <= (y+bottom)/2 < box.y1:
                            continue
                        if x < box.x1+2.3 and right > box.x0-2.3:
                            covered.add(word)
                        # The second endnote drawing excludes the full line,
                        # including words well outside the image rectangle.
                        if key=="endnote" and len(frames[key])==2:
                            top_bottom.append(word)
    if covered:
        differences.append("text inside exclusion")
    if top_bottom:
        differences.append("text beside top and bottom drawing")
    positions = ([(24,36),(24,60)],[(177,36),(24,78)]) if name!="note-exclusion" else (
        [(177,705),(177,729)],[(177,72),(177,96)])
    for kind,page,expected in (("footnote",2,positions[0]),("endnote",4,positions[1])):
        boxes = frames[kind]
        if [box[0] for box in boxes]!=[page,page]:
            differences.append(kind+" page")
        if len(boxes)!=2 or any(abs(x-left)>1 or abs(y-top)>1.75
                for (_,x,y,_,_),(left,top) in zip(boxes,expected)):
            differences.append(kind+" position")
        if len(boxes)==2:
            a,b = boxes
            if a[0]==b[0] and min(a[3],b[3])>max(a[1],b[1]) and a[4]>b[2]+.1:
                differences.append(kind+" overlap")
    assert native or not differences, differences
    return dict(anchors_pt=frames,paper_pt=sizes,covered=sorted(covered),
                top_bottom=top_bottom,numbers=numbers,closing=closing,differences=differences)


def check_pair(folder):
    from zipfile import ZipFile
    # A difference in any other story or style could also move Tail.
    for root in (folder.parent, folder):
        with ZipFile(root/"note-narrow-section.docx") as section, ZipFile(root/"note-narrow-restart.docx") as restart:
            assert set(section.namelist()) == set(restart.namelist()), "paired parts"
            for part in section.namelist():
                data = section.read(part)
                if part=="word/document.xml":
                    data = data.replace(b'w:val="eachSect"', b'w:val="eachPage"')
                assert data == restart.read(part), ("paired content",part)


def check_failure(name, path, error):
    expected = {"stale":"page result","missing":"footnote numbers","line":"reference line"}
    assert error.args == (expected[name],), (path,error)


if __name__=="__main__":
    limits = {"note-paper":8, "note-exclusion":18, **{"note-"+v:22 for v in FIELDS}}
    cases = list(limits)
    compare(cases, lambda name:source(name.removeprefix("note-")),
            lambda path:check_docx(path.read_bytes(),path.stem.removeprefix("note-")),measure,
            isolated=dict.fromkeys(cases,120),
            controls=({"stale":"note-restart","missing":"note-restart","line":"note-narrow-restart"}, damage, check_failure),
            max_passes=limits, check_prints=check_pair)
