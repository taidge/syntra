"""Fit two independently moving coloured pages on a 64 by 36 sample grid."""

from functools import lru_cache


@lru_cache(maxsize=8)
def slide_rows(kind, length):
    """Rasterize page motion at sub-cell offsets, incoming page at the near edge."""
    rows = {}
    for tick in range(length*8+1):
        offset = tick/8
        row = []
        for i in range(length):
            x = i+.5
            incoming = x < offset
            moving = kind == "push" or kind == ("cover" if incoming else "pull")
            if moving:
                x += length-offset if incoming else -offset
            row.append("w" if abs(x-length/2)<1.6 else "b" if incoming else "r")
        rows.setdefault("".join(row),[]).append(offset)
    return rows


def slide_motion(frames, kind=None, *, vertical=False):
    """Find a unique motion model matching every row in every screenshot."""
    length = 36 if vertical else 64
    sides = ("top","bottom") if vertical else ("left","right")
    effects = [kind] if kind else ["cover","push","pull","wipe"]
    candidates = {(effect,side): [] for effect in effects for side in sides}
    seams = []
    for f in frames:
        row = f["row"][::64] if vertical else f["row"][:64]
        expected = "".join(c*64 for c in row) if vertical else row*36
        assert f["row"] == expected, "uneven moving page"
        if "k" in row:
            assert row.count("k")==1
            seams.append([f["seconds"],row.index("k")])
        for effect,side in list(candidates):
            grid = row if side == sides[0] else row[::-1]
            lookup = slide_rows(effect,length)
            if "k" in grid:
                # A single black line exactly on the page join is
                # recorded as a defect, never as an ordinary slide.
                x = grid.index("k")+.5
                positions = [d for c in "brw" for d in lookup.get(grid.replace("k",c),())
                             if abs(d-x) <= .25]
            else:
                positions = lookup.get(grid)
            if positions:
                candidates[effect,side].append(1. if length in positions else sum(positions)/len(positions)/length)
            else:
                del candidates[effect,side]
        assert candidates, "wrong page geometry"
    assert len(candidates)==1, "ambiguous page motion"
    (effect,side),levels = candidates.popitem()
    assert all(-.01 <= b-a < .25 for a,b in zip([0.]+levels,levels)), "page motion skipped or reversed"
    middle = [(p,f["seconds"]) for p,f in zip(levels,frames) if .02<p<.98]
    positions = len({p for p,_ in middle})
    quarters = {int(p*4) for p,_ in middle}
    assert positions>=10 and quarters==set(range(4)), ("missing motion samples", positions, sorted(quarters))
    assert 1. in levels and all(level==1. for level in levels[levels.index(1.):]), "unstable final page"
    start, end = middle[0][1],frames[levels.index(1.)]["seconds"]
    assert start < .4 and abs(end-start-1.6) < .3, ("unexpected motion timing", start, end, end-start)
    assert all(abs(t-end+(1-p)*1.6)<.2 for p,t in middle), "irregular page motion"
    return dict(start=start,end=end,incoming_side=side,motion=effect,seams=seams)


def scan_positions(viewport,vertical):
    assert viewport and len(viewport)==2 and all(type(n) is int for n in viewport), "missing viewport"
    w,h = viewport
    step = min(w/64,h/36)
    assert step>=10
    size,count = (h,36) if vertical else (w,64)
    return [int(size/2+(i+.5-count/2)*step) for i in range(count)]


def native_seams(frames,side):
    """Bind a native centre scan to the grid, then locate the join between pages."""
    vertical = side in ("top","bottom")
    viewport = frames[0].get("viewport")
    positions = scan_positions(viewport,vertical)
    # Keep one guard pixel beyond each endpoint for edge joins.
    origin = positions[0]-1
    palette = {"ee3311":"b","2211ee":"r","ffffff":"w","000000":"k"}
    observations = []
    for f in frames:
        assert f.get("viewport")==viewport, "viewport changed"
        raw = f.get("native","")
        assert len(raw)==6*(positions[-1]-origin+2), "truncated native scan"
        pixels = [raw[i:i+6] for i in range(0,len(raw),6)]
        assert all(c in palette for c in pixels), "invalid native colour"
        grid = f["bgr"]
        for i,x in enumerate(positions):
            j = 6*(i*64+32 if vertical else 18*64+i)
            assert pixels[x-origin]==grid[j:j+6], "native scan disagrees with grid"
        line = "".join(palette[c] for c in pixels)
        near,far = "br" if side in ("top","left") else "rb"
        colours = line.replace("w","").replace("k","")
        assert far+near not in colours, "reversed page boundary"
        if "k" not in line[1:-1]:
            continue
        j = line.index("k")
        assert line.count("k")==1 and 0<j<len(line)-1, "unexpected black stripe"
        assert line[j-1] in (near,"w") and line[j+1] in (far,"w"), "black outside page join"
        assert near not in line[j+1:] and far not in line[:j], "misplaced black line"
        observations.append(dict(seconds=f["seconds"],position=origin+j,
                                 neighbours=line[j-1]+line[j+1],on_grid=origin+j in positions))
    return observations
