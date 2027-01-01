"""Compare two-dimensional PPTX transition patterns on the red/blue test slides."""

from math import acos, atan2, cos, pi, sin, tau

from transition_slides import slide_motion, scan_positions, native_seams

SPOKES = (1, 2, 3, 4, 8)
FLIPS = ("flip_l", "flip_r")
BLENDS = (*FLIPS, "fade")
ZOOMS = ("zoom_in", "zoom_out", "newsflash")
STOCHASTIC = ("dissolve", "random")
VERTICAL = tuple(f"{kind}_{side}" for kind in ("push","wipe","cover","pull") for side in "ud")
SLIDES = ("push_r", "cover_l", "cover_r", "pull_l", "pull_r", *VERTICAL)
RAW_EFFECTS = (*BLENDS, *ZOOMS, *STOCHASTIC, *SLIDES)
EFFECTS = {
    **{name: name for name in ("fade", "newsflash", *STOCHASTIC)},
    **{name: f'{name[:-2]} dir="{name[-1]}"' for name in SLIDES},
    **{f"zoom_{d}": f'zoom dir="{d}"' for d in ("in","out")},
    **{name: f'flip dir="{name[-1]}"' for name in FLIPS},
    **{f"split_{axis}_{direction}": f'split dir="{direction}" orient="{axis}"'
       for axis in ("horz", "vert") for direction in ("in", "out")},
    **{f"{effect}_{axis}": f'{effect} dir="{axis}"'
       for effect in ("blinds", "checker", "comb", "randomBar") for axis in ("horz", "vert")},
    **{f"strips_{corner}": f'strips dir="{corner}"' for corner in ("lu", "ru", "ld", "rd")},
    **{f"wheel_{n}": f'wheel spokes="{n}"' for n in SPOKES},
    "wedge": "wedge", "circle": "circle", "diamond": "diamond", "plus": "plus",
}
COLS, ROWS = 64, 36


def check_package(source, actual):
    from zipfile import ZipFile
    key = "ppt/slides/slide2.xml"
    with ZipFile(source) as a, ZipFile(actual) as b:
        assert sorted(a.namelist()) == sorted(b.namelist())
        for part in a.namelist():
            expected = a.read(part)
            if actual.stem in VERTICAL and part in ("ppt/slides/slide1.xml",key):
                bar = b'<a:off x="8686800" y="0"/><a:ext cx="914400" cy="10287000"/>'
                assert expected.count(bar)==1
                expected = expected.replace(bar,b'<a:off x="0" y="4686300"/><a:ext cx="18288000" cy="914400"/>')
            if part == key:
                original = b'<p:push dir="l"/>'
                effect = EFFECTS[actual.stem]
                replacement = f"<p:{effect}/>".encode("ascii")
                if actual.stem in FLIPS:
                    mc = b'xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"'
                    p14 = b'xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"'
                    original = (b'<p:transition spd="slow" '+p14+b' '+mc
                                +b' mc:Ignorable="p14" p14:dur="1600">'+original+b'</p:transition>')
                    replacement = (b'<mc:AlternateContent '+mc+b' '+p14+b'><mc:Choice Requires="p14">'
                                   b'<p:transition spd="slow" p14:dur="1600"><p14:'+effect.encode("ascii")
                                   +b'/></p:transition></mc:Choice><mc:Fallback><p:transition spd="slow">'
                                   b'<p:fade/></p:transition></mc:Fallback></mc:AlternateContent>')
                assert expected.count(original) == 1
                expected = expected.replace(original, replacement)
            assert expected == b.read(part), (actual.stem, part)


def color(rgb):
    r, g, b = rgb & 255, rgb >> 8 & 255, rgb >> 16 & 255
    if rgb == 0:
        return "k"
    if r > 185 and g < 75 and b < 85:
        return "r"
    if r < 75 and g < 100 and b > 185:
        return "b"
    if 80 < b <= 185 and r < 15 and g < 45:
        return "d"  # antialiased blue edge against black
    if rgb != 0xffffffff and min(r,g,b) > 230:
        return "w"
    return "?"


def sample(pixel, center_x, center_y, width, name, capture):
    step = width / COLS
    cells = []
    colors = []
    top = center_y - ROWS/2*step
    if capture is not None and (name.startswith("strips_") or name in ZOOMS or name in SLIDES):
        capture["viewport"] = [int(center_x*2), int(center_y*2)]
    if capture is not None and name in SLIDES:
        vertical = name in VERTICAL
        positions = scan_positions(capture["viewport"],vertical)
        middle = int(center_x if vertical else center_y)
        def read(pos):
            rgb = pixel(middle,pos) if vertical else pixel(pos,middle)
            assert 0 <= rgb <= 0xffffff, "unreadable native pixel"
            return f"{rgb:06x}"
        capture["native"] = "".join(read(pos) for pos in range(positions[0]-1,positions[-1]+2))
    if capture is not None and name == "blinds_horz":
        # All samples come from one frozen bitmap. Resolve the moving edges
        # at native pixel resolution, independently of the 36-row grid.
        x = int(center_x - width/4)
        capture["scan"] = "".join(color(pixel(x,y)) for y in range(int(top), int(top+ROWS*step)))
        capture["ys"] = [int(center_y + (j+.5-ROWS/2)*step)-int(top) for j in range(ROWS)]
    for j in range(ROWS):
        y = int(center_y + (j + .5 - ROWS/2)*step)
        for i in range(COLS):
            x = int(center_x + (i + .5 - COLS/2)*step)
            rgb = pixel(x,y)
            if name in RAW_EFFECTS and capture is not None:
                assert 0 <= rgb <= 0xffffff, "unreadable slide pixel"
                colors.append(f"{rgb:06x}")
            code = color(rgb)
            if capture is not None and name == "diamond" and code in "?d":
                capture.setdefault("edges", []).append(
                    [len(cells), rgb, pixel(x-2,y), pixel(x+2,y), pixel(x,y-2), pixel(x,y+2)])
            cells.append(code)
    if colors:
        capture["bgr"] = "".join(colors)
    return "".join(cells)


def phase(name, x, y):
    """Fraction of the transition at which a grid cell should turn blue."""
    dx, dy = abs(x-.5), abs(y-.5)
    if name.startswith("zoom_"):
        radius = 2*max(dx,dy)
        return radius if name == "zoom_out" else 1-radius
    if name.startswith("split_"):
        d = 2*(dy if "_horz_" in name else dx)
        return d if name.endswith("_out") else 1-d
    if name.startswith("blinds_"):
        return ((y if name.endswith("horz") else x) * 6) % 1
    if name.startswith("checker_"):
        if name.endswith("horz"):
            return (5*x + .5*(1+int(y*10))) % 1
        return (5*y + .5*int(x*10)) % 1
    if name.startswith("strips_"):
        horizontal, vertical = name[-2:]
        # Reference profile: twelve horizontal strips, staggered by one
        # strip height. OOXML leaves the strip count to the renderer.
        band = int((y if vertical == "d" else 1-y)*12)
        return (12*(x if horizontal == "r" else 1-x) + band)/23
    if name == "wedge":
        return 2*abs(atan2(x-.5, .5-y) / tau)
    if name.startswith("wheel_"):
        turns = atan2(x-.5, (.5-y)*ROWS/COLS) / tau
        return (turns * int(name.split("_")[1])) % 1
    if name == "circle":
        # The isotropic circle uses the larger side of the 16:9 slide.
        return (2*(dx*dx + (dy*ROWS/COLS)**2))**.5
    if name == "diamond":
        return dx + dy
    if name == "four_boxes":
        return 4*max(abs(dx-.25), abs(dy-.25))
    assert name == "plus"
    return 2*min(dx,dy)


def ordering(name, include_bar=False):
    return sorted((round(phase(name,(i+.5)/COLS,(j+.5)/ROWS), 7), j*COLS + i)
                  for j in range(ROWS) for i in range(COLS) if include_bar or not 30 <= i < 34)


def fit(cells, times):
    # Regress the first blue observation on the expected reveal phase. Even
    # at constant speed the area of a growing circle changes nonlinearly.
    x = sum(p for p,_ in cells)/len(cells)
    y = sum(times[i] for _,i in cells)/len(cells)
    duration = sum((p-x)*(times[i]-y) for p,i in cells)/sum((p-x)**2 for p,_ in cells)
    delay = y - duration*x
    residuals = sorted(abs(times[i]-delay-p*duration) for p,i in cells)
    return delay, duration, residuals[int(.95*len(cells))]


def mismatch(cells, grid):
    # Select a threshold that best separates incoming from outgoing pixels.
    # Tied cells must change together (an entire stripe for a split).
    errors = best = grid.count("b")
    previous = None
    for phase, index in cells:
        if phase != previous:
            best = min(best,errors)
            previous = phase
        errors += -1 if grid[index] == "b" else 1
    return min(best, errors)/len(cells)


def edge_gap(cells, grid):
    # A single rectangle edge can flip a whole row of a quadrant. Bound
    # the displacement of the edge itself, even when many cells are tied.
    incoming = max((p for p,i in cells if grid[i] == "b"), default=0)
    outgoing = min((p for p,i in cells if grid[i] == "r"), default=1)
    return max(0, incoming-outgoing)


def check_bars(frames, horizontal):
    # A random reveal has no prescribed seed. Check whole stripes, spatial
    # disorder and the clock separately, without matching a fixed shuffle.
    times = {}
    reversals = []
    previous = set()
    for f in frames:
        grid = f["row"]
        assert all(grid[i::COLS] == "w"*ROWS for i in range(30, 34)), "stationary bar lost"
        if horizontal:
            lines = [grid[i:i+30]+grid[i+34:i+COLS] for i in range(0, len(grid), COLS)]
        else:
            lines = [grid[i::COLS] for i in range(COLS) if not 30 <= i < 34]
        assert all(line == line[0]*len(line) and line[0] in "br" for line in lines), "wrong geometry"
        current = {i for i,line in enumerate(lines) if line[0] == "b"}
        for i in current:
            times.setdefault(i, f["seconds"])
        if previous - current:
            lost = sorted(previous - current)
            assert len(lost) < len(lines)/2 and f["seconds"] < 2, "blue slide reverted"
            reversals.append(dict(seconds=f["seconds"], stripes=lost))
        previous = current
    order = sorted(times, key=times.get)
    n = len(order)
    assert len(set(times.values())) >= 12, "wrong geometry"
    # Wipes and centred splits have at most one turning point.
    turns = sum((times[i]-times[i-1])*(times[i]-times[i+1]) > 0 for i in range(1,n-1))
    assert turns >= n//3, "wrong geometry"
    cells = [((k+.5)/n,i) for k,i in enumerate(order)]
    return cells, times, dict(reversals=reversals, turns=turns)


def check_comb(frames, horizontal):
    # Infer the tooth count and leading edge once. Every scanline must
    # subsequently move in that direction, including the white markers.
    def lines(grid):
        if horizontal:
            return [grid[i:i+COLS] for i in range(0,len(grid),COLS)]
        return [grid[i::COLS] for i in range(COLS)]

    cue = min(frames, key=lambda f: abs(f["row"].count("b")-15*ROWS))
    signs = [line[0] for line in lines(cue["row"])]
    n = len(signs)
    span = COLS if horizontal else ROWS
    def matches(teeth):
        for i,color in enumerate(signs):
            if not horizontal and 30 <= i < 34:
                continue
            band, offset = divmod((2*i+1)*teeth, 2*n)
            # Sample centres exactly on a boundary may fall on either side.
            if color not in "br" or (offset and (color == signs[0]) != (band % 2 == 0)):
                return False
        return True
    teeth = next((t for t in range(4, n+1, 2) if matches(t)), None)
    assert teeth, "wrong geometry"
    times = {}
    seams = []
    previous = 0
    for frame in frames:
        positions = []
        cracks = set()
        bar_cracks = set()
        for i,line in enumerate(lines(frame["row"])):
            if not horizontal and 30 <= i < 34:
                assert line.count("k") <= 1 and not set(line)-set("wk"), "stationary bar lost"
                if "k" in line:
                    bar_cracks.add(line.index("k"))
                continue
            if signs[i] == "r":
                line = line[::-1]
            front = len(line) - len(line.lstrip("bw"))
            tail = line[front:]
            if tail.startswith("k"):
                cracks.add(front if signs[i] == "b" else span-1-front)
                tail = tail[1:]
            assert not tail.strip("rw"), "wrong geometry"
            if horizontal:
                assert 3 <= line.count("w") <= 4, "moving bar lost"
                assert all(abs((j+.5-front) % span - span/2) < 2.7
                           for j,c in enumerate(line) if c == "w"), "wrong moving bar"
            else:
                assert "w" not in line, "wrong geometry"
            positions.append(front)
        assert bar_cracks <= cracks, "black outside seam"
        if cracks:
            seams.append(dict(seconds=frame["seconds"], positions=sorted(cracks)))
        pos = max(positions)
        assert pos-min(positions) <= 1 and pos >= previous, "wrong geometry"
        for i in range(previous, pos):
            times[i] = frame["seconds"]
        previous = pos
    return [((i+.5)/span,i) for i in range(span)], times, dict(teeth=teeth, seams=seams)


def evaluate_bands(record, name):
    frames = record["frames"]
    horizontal = name.endswith("horz")
    comb = name.startswith("comb_")
    check = check_comb if comb else check_bars
    cells, times, details = check(frames, horizontal)
    delay, duration, residual = fit(cells, times)
    assert len(set(times.values())) >= 12, "missing transition phases"
    assert -.15 < delay < .4 and abs(duration-1.6) < (.24 if comb else .36), (name,delay,duration)
    assert residual < (.18 if comb else .32), (name,residual)
    assert min(times.values()) < .45 and 1.35 < max(times.values()) < 2.1
    result = "passed"
    if details.get("seams") or details.get("reversals"):
        assert record["reader"] == "LibreOffice Impress"
        result = "black_comb_seam" if comb else "reappearing_bars"
    return dict(result=result, shape=name, delay=delay, duration=duration, residual95=residual,
                start=min(times.values()), end=max(times.values()), **details)


def blind_edges(frames):
    # A 36-row grid aliases all six slats at the same phase. Check the
    # full-height scan instead, binding every grid row to its exact pixel.
    import re
    first = frames[0]
    assert all("ys" in f and "scan" in f for f in frames), "wrong geometry or missing native scan"
    ys = first["ys"]
    h = len(first["scan"])
    assert h >= ROWS*2 and len(ys) == ROWS
    assert all(abs(y+.5-(j+.5)*h/ROWS) <= 1.5 for j,y in enumerate(ys))
    # The 16:9 client area may include a single letterbox pixel at an end.
    top = int(first["scan"][0] == "k")
    end = h - int(first["scan"][-1] == "k")
    pitch = (end-top)/6
    cue = min(frames, key=lambda f: abs(f["scan"].count("b")-3*pitch))
    anchors = [m.start() for m in re.finditer("b+",cue["scan"])] + [end]
    assert len(anchors) == 7 and anchors[0] == top, "wrong blinds count"
    assert all(abs(y-top-k*pitch) <= 1 for k,y in enumerate(anchors)), "wrong slat positions"
    cells = [((y-a+.5)/(b-a), y) for a,b in zip(anchors,anchors[1:]) for y in range(a,b)]
    times = {}
    spread = 0
    for frame in frames:
        scan = frame["scan"]
        assert len(scan) == h and frame["ys"] == ys
        assert scan[:top]+scan[end:] == "k"*(h-end+top), "moving letterbox"
        assert all(frame["row"][j*COLS:(j+1)*COLS] == scan[y]*30+"wwww"+scan[y]*30
                   for j,y in enumerate(ys)), "scan disagrees with grid"
        fronts = []
        for a,b in zip(anchors,anchors[1:]):
            slat = scan[a:b]
            length = slat.count("b")
            assert slat == "b"*length+"r"*(len(slat)-length), "broken blind"
            fronts.append(length)
        if "r" in scan:
            spread = max(spread, max(fronts)-min(fronts))
            assert spread <= 1, "uneven blinds"
        for _,y in cells:
            if scan[y] == "b":
                times.setdefault(y,frame["seconds"])
            else:
                assert y not in times, "blind reverted"
    assert len(times) == end-top and len(set(times.values())) >= 12, "incomplete blinds"
    return cells, times, dict(anchors=anchors, max_spread_px=spread)


def diamond_edges(frame, end_grid):
    # Against a black backdrop the marker edge can be grey. Require raw
    # samples on both axes, towards and away from the centre of the wipe.
    grid = frame["row"]
    indices = [i for i,c in enumerate(grid) if c in "?d"]
    samples = frame.get("edges", [])
    assert len(indices) <= 12 and [s[0] for s in samples] == indices, "invalid diamond colors"
    white = 0
    for i,mid,left,right,up,down in samples:
        assert color(mid) == grid[i] and 0 < mid <= 0xffffff, "invalid diamond sample"
        if i%COLS >= COLS/2:
            left,right = right,left
        if i//COLS >= ROWS/2:
            up,down = down,up
        assert left == up == 0 and color(right) == color(down) == end_grid[i], "invalid diamond boundary"
        if end_grid[i] == "w":
            assert mid & 255 == mid >> 8 & 255 == mid >> 16, "invalid grey edge"
            white += 1
        else:
            assert grid[i] == "d", "invalid blue edge"
    return white


def incomplete_last_frame(name, end):
    # Known single-frame defects in Impress. Each has a distinct spatial
    # signature even though it occurs at the same point on the clock.
    if name == "wheel_4":
        return ("b"*30+"w"*4+"r"*30)*ROWS
    if name == "plus":
        return ("b"*30+"w"*4+"r"*30)*(ROWS//2) + end[len(end)//2:]
    if name == "checker_horz":
        rows = []
        for j in range(ROWS):
            # Only the first half or full checker tile remains visible.
            width = round(COLS * (1+int((j+.5)*10/ROWS)%2)/10)
            rows.append("b"*width+"r"*(30-width)+"w"*4+"r"*30)
        return "".join(rows)
    return None


def corner_slide(record, name):
    """Impress maps strips to a translated rectangle. Check both exposed edges."""
    base = record["initial"][:COLS]
    previous = (0, 0)
    phases, seams = [], []
    viewport = record["frames"][0].get("viewport")
    assert viewport and len(viewport) == 2 and all(type(n) is int for n in viewport), "missing viewport"
    width, height = viewport
    step = min(width/COLS, height/ROWS)
    assert step >= 10, "insufficient slide resolution"

    def centers(size, count, reverse):
        # Invert the integer sample locations, including letterboxing.
        points = [(int(size/2+(i+.5-count/2)*step)+.5-size/2)/step+count/2 for i in range(count)]
        return [count-x for x in reversed(points)] if reverse else points

    xs = centers(width, COLS, name[-2] == "l")
    ys = [y*COLS/ROWS for y in centers(height, ROWS, name[-1] == "u")]
    max_gap = 0
    for f in record["frames"]:
        assert f.get("viewport") == viewport, "viewport changed during playback"
        grid = f["row"]
        assert len(grid) == COLS*ROWS and set(grid) <= set("rbwk"), "wrong geometry"
        rows = [grid[i:i+COLS] for i in range(0,len(grid),COLS)]
        if name[-2] == "l":
            rows = [row[::-1] for row in rows]
        if name[-1] == "u":
            rows.reverse()
        line = rows[0]
        w = line.rfind("b")+1
        h = sum("b" in row for row in rows)
        assert w >= previous[0] and h >= previous[1], "corner reverted"
        previous = w, h
        # A one-cell black seam is allowed only on a complete leading edge.
        right = int(line[w:w+1] == "k")
        bottom = int(h < ROWS and rows[h].startswith("k"))
        assert not (right and bottom)
        assert line[w+right:] == base[w+right:] and set(line[:w]) <= {"w","b"}, "wrong geometry"
        assert rows == [line]*h + ["k"*w+base[w:]]*bottom + [base]*(ROWS-h-bottom), "wrong geometry"
        if right or bottom:
            seams.append([f["seconds"], "column" if right else "row", h if right else w])
        # The same offset must explain the two boundaries and every sample
        # of the moving 5%-wide bar. Intersect the subpixel intervals.
        low = max(xs[w-1] if w else 0, ys[h-1] if h else 0)
        high = min(xs[w] if w < COLS else COLS, ys[h] if h < ROWS else COLS)
        # A black line must touch the leading edge to within one native pixel.
        if right:
            low = max(low, xs[w]-1/step)
        if bottom:
            low = max(low, ys[h]-COLS/ROWS/step)
        for i,c in enumerate(line[:w]):
            center = xs[i]+COLS/2
            half = COLS*.025
            if c == "w":
                low, high = max(low,center-half), min(high,center+half)
            elif center < w:
                low = max(low,center+half)
            else:
                high = min(high,center-half)
        # Two independently rasterized boundaries can differ by one pixel.
        gap = (low-high)*step
        assert gap <= 1, ("wrong geometry", gap)
        max_gap = max(max_gap, gap)
        if 0 < w < COLS:
            phases.append(((low+high)/(2*COLS), f["seconds"]))
    assert {int(4*p) for p,_ in phases} == set(range(4)), "missing transition phase"
    delay, duration, residual = fit([(p,i) for i,(p,t) in enumerate(phases)], [t for p,t in phases])
    assert -.1 < delay < .4 and abs(duration-1.6) < .24 and residual < .18
    return dict(result="corner_slide_instead_of_strips", shape="corner_slide_"+name[-2:],
                start=phases[0][1], end=phases[-1][1], duration=duration, delay=delay,
                residual95=residual, seams=seams, max_gap_px=max_gap)


def turning_page(frames, name):
    """Reference profile for a card turning around its vertical centre line."""
    points = []
    perspective = [[], []]
    previous = 0
    for i, frame in enumerate(frames):
        grid = frame["row"]
        assert not set(grid)-set("rbwk"), "unexpected flip colours"
        rows = [grid[j:j+COLS] for j in range(0,len(grid),COLS)]
        line = rows[ROWS//2].strip("k")
        if not line:
            assert grid == "k"*(COLS*ROWS)
            phase = .5
        else:
            assert ("r" in line) != ("b" in line), "mixed flip faces"
            incoming = int("b" in line)
            face = "b" if incoming else "r"
            assert not set(line)-{face,"w"}
            assert abs(line.count("w")-.05*len(line)) <= 1.5, "wrong marker width"
            assert abs(line.find("w")-line[::-1].find("w")) <= 1, "off-axis marker"
            assert abs(rows[ROWS//2].find(line)*2+len(line)-COLS) <= 2, "off-axis face"
            heights = []
            for col in zip(*rows):
                stripe = "".join(col).strip("k")
                if stripe:
                    assert len(set(stripe)) == 1 and stripe[0] == col[ROWS//2]
                    assert abs(col.index(stripe[0])*2+len(stripe)-ROWS) <= 2, "tilted axis"
                    heights.append(len(stripe))
            assert len(heights) == len(line), "split face"
            if 12 <= len(line) <= 52:
                near_left = (name == "flip_r") != bool(incoming)
                edge = heights if near_left else heights[::-1]
                assert all(b <= a+1 for a,b in zip(edge,edge[1:])), "wrong flip direction"
                perspective[incoming].append(edge[0]-edge[-1])
            phase = acos(len(line)/COLS)/pi
            if incoming:
                phase = 1-phase
        assert phase >= previous, "reversed flip"
        previous = phase
        if 0 < phase < 1:
            points.append((phase,i))
    assert all(len(side)>=3 and max(side)>=3 for side in perspective), "missing perspective"
    assert min(abs(p-.5) for p,_ in points) < .1, "skipped flip edge"
    times = [f["seconds"] for f in frames]
    delay, duration, residual = fit(points, times)
    assert -.1 < delay < .4 and abs(duration-1.6) < .24 and residual < .18
    return dict(result="passed", shape=name, start=times[points[0][1]], end=times[points[-1][1]],
                delay=delay, duration=duration, residual95=residual)


def incoming_spin(frames, first, blue):
    """Fit a centred rotating page over the unchanged first slide."""
    end = next(i for i,f in enumerate(frames) if f["bgr"] == blue)
    assert all(f["bgr"] == blue for f in frames[end:])
    start, done = frames[first]["seconds"], frames[end]["seconds"]
    assert start < .4 and abs(done-start-1.6) < .24
    points = [(i%COLS-31.5,i//COLS-17.5) for i in range(COLS*ROWS)]
    previous = 0
    angles = []
    for f in frames[first:end]:
        grid = f["row"]
        assert "k" not in grid and grid.count("?") < 36
        # Clipping can only decrease visible area. Use an interior disk
        # to isolate the rotating marker from the fixed stripe behind it.
        lower = (grid.count("b")/2160)**.5
        if lower < .22:
            assert not angles and f["seconds"]-start < .45
            for (x,y),c in zip(points,grid):
                if x*x+y*y > 9**2:
                    assert c == ("w" if abs(x)<2 else "r"), "displaced initial page"
            continue
        stripe = [(x,y) for (x,y),c in zip(points,grid) if c=="w" and x*x+y*y < (16*lower)**2]
        assert len(stripe) >= 3, "missing central stripe"
        angle = atan2(sum(-2*x*y for x,y in stripe),sum(y*y-x*x for x,y in stripe))/2
        a,b = cos(angle),sin(angle)
        coords = [(abs(a*x+b*y),abs(a*y-b*x)) for x,y in points]
        size = max(max(u/32,v/18) for (u,v),c in zip(coords,grid) if c=="b")
        assert previous-.09 < size <= 1.1
        assert size <= previous + (.28 if angles else .41), "skipped zoom phase"
        previous = size
        errors = 0
        for (x,_),(u,v),c in zip(points,coords,grid):
            if abs(max(u-32*size,v-18*size)) < 1 or abs(u-2*size)<.5:
                continue
            if u < 32*size and v < 18*size:
                expected = "w" if u < 2*size else "b"
            else:
                expected = "w" if abs(x)<2 else "r"
            errors += c != expected
        assert errors < 32, "wrong geometry"
        angles.append(angle)
    assert len(angles)>=10 and previous>.85
    steps = [(b-a+pi/2)%pi-pi/2 for a,b in zip(angles,angles[1:]+[0])]
    assert max(steps)<.2 and sum(steps)<-pi/2, "expected counterclockwise rotation"
    return dict(result="passed", shape="newsflash", start=start, end=done, rotation_radians=-sum(steps))


def spinning_pages(frames, first, blue):
    """Recognize the two spinning faces of Impress ROTATEIN, never certify direction."""
    flash = None
    if frames[first]["bgr"] == "ffffff"*(COLS*ROWS):
        assert first > 0 and frames[first+1]["seconds"]-frames[first-1]["seconds"] < .2
        flash = frames[first]["seconds"]
        first += 1
    end = next(i for i,f in enumerate(frames) if f["bgr"] == blue)
    assert all(f["bgr"] == blue for f in frames[end:])
    phases = {"r": [], "b": []}
    for frame in frames[first:end]:
        grid = frame["row"]
        assert "k" in grid and grid.count("?")+grid.count("d") < 36
        assert not ("r" in grid and "b" in grid), "overlapping faces"
        size = (1-grid.count("k")/len(grid))**.5
        if size < .08:
            assert not phases["b"]
            continue
        face = "r" if "r" in grid else "b"
        assert face == "b" or not phases["b"], "returned to outgoing page"
        assert grid.count(face) >= .78*size**2*len(grid)
        # The marker is a long thin stripe. Its principal axis gives an
        # undirected angle even when the page goes partly off screen.
        angle = None
        points = [(i%COLS,i//COLS) for i,c in enumerate(grid) if c=="w"]
        if size >= .3:
            assert len(points) >= 4, "missing spinning marker"
            cx,cy = [sum(v)/len(points) for v in zip(*points)]
            offsets = [(x-cx,y-cy) for x,y in points]
            a = sum(y*y-x*x for x,y in offsets)
            b = sum(-2*x*y for x,y in offsets)
            assert (a*a+b*b)**.5 > .7*sum(x*x+y*y for x,y in offsets), "scattered marker"
            angle = atan2(b,a)/2
        phases[face].append((frame["seconds"],size,angle))
    turns = {}
    for face, samples in phases.items():
        assert len(samples) >= 4, "missing spinning page"
        sizes = [s for _,s,_ in samples]
        if face == "r":
            sizes.reverse()
        assert sizes[0] < .22 and sizes[-1] > (.38 if face=="r" else .75)
        assert all(-.12 < b-a < .28 for a,b in zip(sizes,sizes[1:])), "invalid page scaling"
        angles = [a for _,_,a in samples if a is not None]
        turns[face] = sum(abs((a-b+pi/2)%pi-pi/2) for a,b in zip(angles,angles[1:]))
        assert turns[face] > .8, "missing rotation"
    reveal = phases["b"][0][0]
    start, done = frames[first]["seconds"], frames[end]["seconds"]
    assert start < .8 and .2 < reveal-start < 1.05 and .52 < done-reveal < 1.08
    return dict(result="outgoing_spin_before_newsflash", shape="spinning_pages",
                start=start, end=done, reveal=reveal, flash=flash, marker_motion_radians=turns)


def random_samples(frames):
    for level in (.25,.5,.75):
        grid = min((f["row"] for f in frames), key=lambda g: abs(g.count("b")/2160-level))
        assert abs(grid.count("b")/2160-level) < .12 and grid.count("r") > 150
        yield grid


def compare_choices(first, second):
    """Require different spatial patterns, discounting progress between captures."""
    for field in ("reader","version","sha256","windowed","gl_disabled","imported"):
        assert first[field] == second[field], "different playback conditions: "+field
    assert first["session_sha256"] != second["session_sha256"], "reused playback session"
    choices = [evaluate(record,"random").get("choice","mask") for record in (first,second)]
    distances = []
    if choices == ["mask","mask"]:
        distances = pattern_distances(first,second)
    distinct = choices[0]!=choices[1] or bool(distances and sorted(distances)[1]>=108)
    return dict(result="distinct_patterns" if distinct else "inconclusive", choices=choices,
                exchanged_cells=distances, version=first["version"], sha256=first["sha256"],
                sessions=[first["session_sha256"],second["session_sha256"]])


def pattern_distances(first,second):
    distances = []
    for a,b in zip(random_samples(first["frames"]),random_samples(second["frames"])):
        # Nested masks show exactly zero in one direction, even if the
        # first screenshot was much later than the second.
        distances.append(min(sum(x==u and y==v for x,y in zip(a,b))
                             for u,v in ("rb","br")))
    return distances


def scattered_transition(record, name, first, blue):
    """Measure temporal coverage and spatial dispersion independently."""
    frames = record["frames"]
    end = next(i for i,f in enumerate(frames) if f["bgr"] == blue)
    assert all(f["bgr"] == blue for f in frames[end:]), "unstable last page"
    start, done = frames[first]["seconds"], frames[end]["seconds"]
    assert start < .45 and abs(done-start-1.6) < .28, "wrong transition speed"
    moving = frames[first:end]
    assert len({f["row"] for f in moving}) >= 10, "missing motion"
    previous = record["initial"]
    reversals = []
    levels = []
    for f in moving:
        grid = f["row"]
        assert all(c=="w" if old=="w" else c in "rb" for c,old in zip(grid,previous)), "moved stripe"
        count = sum(old=="b" and new=="r" for old,new in zip(previous,grid))
        if count:
            reversals.append([f["seconds"],count])
        levels.append(grid.count("b")/2160)
        previous = grid
    if name == "random":
        # Compare only stationary-marker reveals. A moving page or a
        # colour blend needs its own oracle before it can be counted.
        assert not reversals, "random reveal reversed"
        assert max(b-a for a,b in zip([0.]+levels,levels+[1.])) < .32, "skipped random reveal phase"
        samples = [grid.count("b") for grid in random_samples(moving)]
        return dict(result="passed", shape=name, start=start, end=done, coverage=samples)
    assert levels[0]<.18 and max(abs(b-a) for a,b in zip(levels,levels[1:]))<.25
    if reversals:
        # Impress draws 16 columns of square tiles. The top and bottom
        # tile rows are clipped by half a tile in this 16:9 viewport.
        assert record["reader"]=="LibreOffice Impress" and len(reversals)>=4
        assert .34 < levels[-1] < .68 and max(levels)<.7
        for f in moving:
            tiles = {}
            for i,c in enumerate(f["row"]):
                if c!="w":
                    key = (i%COLS//4,(i//COLS+2)//4)
                    assert tiles.setdefault(key,c)==c, "broken dissolve tile"
        result = "dissolve_tiles_reverted"
    else:
        assert levels[-1]>.8 and {int(x*4) for x in levels} >= set(range(4))
        result = "passed"
    middle = min(moving,key=lambda f:abs(f["row"].count("b")-1080))["row"]
    rows = [middle[i:i+COLS] for i in range(0,len(middle),COLS)]
    assert min(len(set(rows)),len(set(zip(*rows)))) >= 6, "not spatially dispersed"
    for y in range(0,ROWS,12):
        for x in range(0,COLS,16):
            block = "".join(row[x:x+16] for row in rows[y:y+12])
            assert min(block.count("r"),block.count("b")) >= 8, "not spatially dispersed"
    return dict(result=result, shape=name, start=start, end=done, reversals=reversals,
                last_fraction=levels[-1])


def identify_transition(record,raw,times,first,red,blue):
    """Classify by pixels alone, without consulting the chosen effect or UNO type."""
    frames = record["frames"]
    impress = record["reader"] == "LibreOffice Impress"
    vertical = record["initial"] == marker(True)
    if any("?" in f["row"] for f in frames):
        result = fade_result(raw,times,first,impress,"fade",red,blue)
        return dict(result,shape="random",choice="fade")
    if not vertical and all(f["row"][30:34]=="wwww" for f in frames):
        return scattered_transition(record,"random",first,blue)
    data = slide_motion(frames,vertical=vertical)
    assert impress or not data["seams"], "visible seam"
    return dict(result="black_page_seam" if data["seams"] else "passed", shape="random",
                choice=data["motion"]+"_"+data["incoming_side"], **data)


def pixel_result(record, name):
    """Check raw samples before classifying a cut, rotation or blend."""
    frames = record["frames"]
    times = [f["seconds"] for f in frames]
    impress = record["reader"] == "LibreOffice Impress"
    imported = record.get("imported")
    if impress:
        assert imported and imported["duration_ms"] == 1600, "wrong geometry or missing import"
    assert times[-1] >= 2.5 and all(0 < b-a < .35 for a,b in zip([0]+times,times))
    vertical = record["initial"] == marker(True) if name is None else name in VERTICAL
    red, blue = [marker(vertical,rgb,"ffffff") for rgb in ("2211ee","ee3311")]
    raw = []
    for frame in frames:
        data = frame.get("bgr","")
        assert len(data) == 6*COLS*ROWS and not set(data)-set("0123456789abcdef"), "wrong geometry"
        raw.append(data)
        assert frame["row"] == "".join(color(int(data[i:i+6],16)) for i in range(0,len(data),6)), "colour grid changed"
    assert raw[-1] == blue, "wrong final slide"
    first = next(i for i,rgb in enumerate(raw) if rgb != red)
    if name is None:
        return identify_transition(record,raw,times,first,red,blue)
    if name in STOCHASTIC:
        if impress:
            assert (imported["kind"],imported["subtype"]) == (40 if name=="dissolve" else 42,0)
        if name == "dissolve":
            return scattered_transition(record,name,first,blue)
        return identify_transition(record,raw,times,first,red,blue)
    if name in SLIDES:
        if impress:
            expected = (1,2) if name.startswith("wipe") else (
                35 if name.startswith("push") else 36, {"l":97,"d":98,"r":99,"u":100}[name[-1]])
            assert (imported["kind"],imported["subtype"])==expected, "incorrect imported slide"
        data = slide_motion(frames,name[:-2],vertical=name in VERTICAL)
        side = data["incoming_side"]
        differs = side != {"l":"right","r":"left","u":"bottom","d":"top"}[name[-1]]
        assert impress or not (differs or data["seams"]), "wrong direction or visible seam"
        return dict(result="black_page_seam" if data["seams"] else "passed",
                    shape=name, choice=data["motion"]+"_"+side, direction_differs_from_example=differs, **data)
    if name in ZOOMS:
        viewport = frames[0].get("viewport")
        assert viewport and len(viewport)==2 and all(type(n) is int for n in viewport)
        assert min(viewport[0]/COLS,viewport[1]/ROWS) >= 10
        assert all(f.get("viewport")==viewport for f in frames)
        if impress:
            assert (imported["kind"], imported["subtype"]) == (43,114 if name=="newsflash" else 0)
        if name == "newsflash":
            if impress and any("k" in f["row"] for f in frames):
                return spinning_pages(frames,first,blue)
            return incoming_spin(frames,first,blue)
        if raw[first] != blue:
            return None  # Fit the rectangular mask using the shared spatial checker.
    if raw[first] == blue:
        # Two endpoint frames can only bound the change, never prove a flip.
        zoom = name.startswith("zoom_")
        assert impress and (zoom or name in FLIPS and (imported["kind"], imported["subtype"]) == (0, 0)), "missing transition"
        assert times[first] < (.35 if zoom else .20) and all(rgb == blue for rgb in raw[first:]), "late or reversed cut"
        return dict(result="cut_instead_of_zoom" if zoom else "cut_instead_of_flip", shape="cut", start=times[first-1] if first else 0.,
                    end=times[first])

    if name in FLIPS and any("k" in f["row"] for f in frames):
        assert not impress or imported["kind"] not in (0, 37)
        return turning_page(frames, name)
    if impress:
        assert (imported["kind"], imported["subtype"]) == (37, 101), imported
    return fade_result(raw,times,first,impress,name,red,blue)


def fade_result(raw,times,first,impress,name,red,blue):
    flash = None
    if raw[first] == "ffffff"*(COLS*ROWS):
        assert impress and name == "fade" and first > 0 and times[first+1]-times[first-1] < .2
        flash = times[first]
        first += 1
        assert raw[first] not in (red, blue), "white frame outside fade onset"
    levels = []
    for i,data in enumerate(raw):
        if flash is not None and i == first-1:
            levels.append(0.)
            continue
        pixel = data[:6]
        assert data == ("ffffff"*4).join([pixel*30]*2)*ROWS, "nonuniform fade"
        b,g,r = bytes.fromhex(pixel)
        level = (b-34)/204
        assert 0 <= level <= 1 and abs(g-17-34*level) <= 2 and abs(r-238+221*level) <= 2, "wrong colour path"
        assert not levels or level >= levels[-1], "fade reversed"
        levels.append(level)
    cells = [(p,i) for i,p in enumerate(levels) if 0 < p < 1]
    assert len(set(p for p,_ in cells)) >= 12 and {int(p*4) for p,_ in cells} == set(range(4)), "missing fade phase"
    delay, duration, residual = fit(cells, times)
    end = times[levels.index(1)]
    assert -.1 < delay < .8 and abs(duration-1.6) < .24 and residual < .10
    assert abs(end-delay-duration) < .18 and max(b-a for a,b in zip(levels,levels[1:])) <= .25
    status = "passed"
    if name in FLIPS:
        assert impress, "fade instead of flip"
        status = "fade_instead_of_flip"
    elif flash is not None:
        status = "white_before_fade"
    elif times[first] > .4 or levels[first] > .12:
        assert impress, "late fade start"
        status = "late_fade_start"
    return dict(result=status, shape="fade", start=times[first], end=end, first_level=levels[first], flash=flash,
                delay=delay, duration=duration, residual95=residual)


def marker(vertical, fill="r", white="w"):
    if vertical:
        return (fill*(16*COLS)+white*(4*COLS)+fill*(16*COLS))
    return (fill*30+white*4+fill*30)*ROWS


def evaluate(record, name):
    """Check every cell against the ordered shape, then check its actual clock."""
    initial = marker(name in VERTICAL)
    assert record["initial"] == initial and record["final_slide"] == 2, "wrong geometry or final slide"
    end_grid = initial.replace("r", "b")
    times = {}
    coverage = set()
    frames = record["frames"]
    assert frames, "no transition frames"
    if name in RAW_EFFECTS:
        result = pixel_result(record, name)
        if result is not None:
            return result
    if name.startswith("strips_"):
        assert frames[-1]["row"] == end_grid and frames[-1]["seconds"] >= 2.5
        if record["reader"] == "LibreOffice Impress" and any(
                f["row"].count("w") != 4*ROWS for f in frames):
            return corner_slide(record, name)
    if name.startswith(("comb_", "randomBar_")):
        assert all(len(f["row"]) == len(initial) for f in frames)
        assert frames[-1]["row"] == end_grid and frames[-1]["seconds"] >= 2.5
        return evaluate_bands(record, name)
    # Some Impress OpenGL runs lose the outgoing slide completely. Inspect
    # the reveal including the white stripe in that case, but never turn a
    # black background into a passing result or allow missing pixel reads.
    black = any("k" in f["row"] for f in frames)
    if black:
        assert name == "diamond" and record["reader"] == "LibreOffice Impress"
    grids = []
    first_black = None
    white_flash = []
    grey_edges = 0
    flashes = {}
    reversal = None
    defect = incomplete_last_frame(name,end_grid) if record["reader"] == "LibreOffice Impress" else None
    for index, frame in enumerate(frames):
        grid = frame["row"]
        assert len(grid) == len(initial)
        if grid == defect:
            assert reversal is None and 1.45 < frame["seconds"] < 1.9
            assert index and frames[index-1]["row"].count("b") > .95*60*ROWS
            assert index+1 < len(frames) and frames[index+1]["row"] == end_grid
            reversal = dict(seconds=frame["seconds"], previous=frames[index-1]["row"].count("b"),
                            blue=grid.count("b"), recovered=frames[index+1]["seconds"])
            continue
        if black and first_black is None:
            if "k" not in grid:
                if grid == "w"*len(grid):
                    white_flash.append(frame["seconds"])
                else:
                    assert grid == initial and not white_flash, "unexpected frame before black backdrop"
                continue
            first_black = frame["seconds"]
            assert grid.count("k") > len(grid)*.7
        if black:
            grey_edges += diamond_edges(frame, end_grid)
            assert all(c in "k?d" or c == expected for c,expected in zip(grid,end_grid)), "invalid diamond colors"
            mask = grid.translate(str.maketrans("kwd?", "rbbb"))
        else:
            mask = grid
        grids.append(mask)
        for i,color in enumerate(mask):
            if not black and initial[i] == "w":
                assert color == "w", "stationary bar lost"
            elif color == "b":
                times.setdefault(i,frame["seconds"])
            else:
                assert color == "r", "missing slide color"
                if i in times:
                    # On the first sliver of a three-spoke wheel Impress
                    # can light cells just outside a spoke, then remove them.
                    x,y = (i%COLS+.5)/COLS, (i//COLS+.5)/ROWS
                    assert (name == "wheel_3" and record["reader"] == "LibreOffice Impress"
                            and frame["seconds"] < .3 and phase(name,x,y) > .98
                            and i not in flashes and len(flashes) < 4), "blue cell reverted"
                    flashes[i] = dict(x=i%COLS, y=i//COLS, blue=times.pop(i), red=frame["seconds"])
        fraction = mask.count("b") / (len(grid) if black else 60*ROWS)
        if .1 <= fraction < .9:
            coverage.add(int((fraction-.1)*5))
    assert grid == end_grid and {0,1,2,3} <= coverage, "missing transition phase"
    assert frames[-1]["seconds"] >= 2.5
    cells = ordering(name, black)
    worst = max(mismatch(cells,g) for g in grids)
    shape = name
    details = {}
    if name.startswith("strips_"):
        # A smooth diagonal wipe can fit the timing tolerance but has no steps.
        for grid in grids:
            for i in range(0,len(grid),3*COLS):
                assert grid[i:i+3*COLS] == grid[i:i+COLS]*3, "wrong geometry"
    if name == "blinds_horz":
        cells,times,details = blind_edges(frames)
    elif name == "plus" and worst > .04 and record["reader"] == "LibreOffice Impress":
        # This reader maps p:plus to FOURBOXWIPE/CORNERSOUT. A match here
        # is a separate observed difference, never success for a plus sign.
        cells = ordering("four_boxes")
        worst = max(mismatch(cells,g) for g in grids)
        shape = "four_boxes"
        assert all(edge_gap(cells,g) < .01 for g in grids), "wrong geometry"
    else:
        assert worst <= .04, (name, "wrong geometry", worst)
    delay, duration, residual = fit(cells, times)
    assert abs(duration-1.6) < .24 and residual < .18, (name,delay,duration,residual)
    if name == "wheel_8":
        # The two diagonals fall exactly on spoke edges. Rasterization
        # can assign them to either end, never to the middle of the turn.
        start, span, error = fit([(p,i) for p,i in cells if 0 < p < 1], times)
        assert -.1 < start < .4 and abs(span-1.6) < .24 and error < .18
        assert all(min(abs(times[i]-start), abs(times[i]-start-span)) < .18
                   for p,i in cells if p in (0,1)), "late spoke boundary"
    if black:
        assert not white_flash or first_black-white_flash[0] < .35
        assert abs(delay-first_black) < .35
        status = "black_instead_of_outgoing"
    else:
        assert -.1 < delay < .4, (name, delay)
        status = "passed" if shape == name else "four_boxes_instead_of_plus"
    if black:
        details.update(white_flash=white_flash, grey_edges=grey_edges)
    if flashes:
        status = "spoke_edge_flash"
        details["flashes"] = list(flashes.values())
    if reversal:
        status = "last_frame_reverted"
        details["reversal"] = reversal
    return dict(result=status, first_black=first_black, **details,
                shape=shape, max_error=worst, delay=delay, duration=duration, residual95=residual,
                start=min(times.values()), end=max(times.values()))


def corrupt(record, control):
    frames = record["frames"]
    frame = min(frames, key=lambda f: abs(f["row"].count("b") - 30*ROWS))
    grid = frame["row"]
    if control == "missing_native":
        del frame["native"]
    elif control == "wrong_native":
        raw = frame["native"]
        frame["native"] = raw[:6]+("2211ee" if raw[6:12]=="ee3311" else "ee3311")+raw[12:]
    elif control == "interior_black":
        frame = frames[-1]
        frame["native"] = frame["native"][:12]+"000000"+frame["native"][18:]
    elif control == "wide_seam":
        seam = record["native_seams"][0]
        frame = next(f for f in frames if f["seconds"]==seam["seconds"])
        origin = scan_positions(frame["viewport"],record["incoming_side"] in ("top","bottom"))[0]
        pixel = seam["position"]-origin+1  # native includes the leading guard pixel
        i = 6*(pixel-1 if pixel>1 else pixel+1)
        frame["native"] = frame["native"][:i]+"000000"+frame["native"][i+6:]
    elif control == "broken_moving_marker":
        # Erase the off-centre marker without invalidating the BGR grid.
        vertical = record["initial"] == marker(True)
        size = ROWS if vertical else COLS
        def line(f):
            return f["row"][::COLS] if vertical else f["row"][:COLS]
        f,pos = next((f,i) for f in frames for i in range(3,size-4)
                     if abs(i-size/2)>5 and line(f)[i-1] in "rb" and line(f)[i:i+3]=="www")
        face = line(f)[pos-1]
        stripe = line(f)[:pos]+face*3+line(f)[pos+3:]
        f["row"] = "".join(c*COLS for c in stripe) if vertical else stripe*ROWS
        palette = dict(r="2211ee",b="ee3311",k="000000",w="ffffff")
        f["bgr"] = "".join(palette[c] for c in f["row"])
    elif control == "frozen_middle":
        for f in frames:
            if .3 < f["seconds"] < 2.1:
                f.update(row=grid,bgr=frame["bgr"])
    elif control in ("broken_tile", "reversed_pixel"):
        if control == "reversed_pixel":
            before = frames[frames.index(frame)-1]["row"]
            i = next(i for i,c in enumerate(grid) if c==before[i]=="b")
        else:
            i = next(i for i,c in enumerate(grid) if c in "rb")
        frame["row"] = grid[:i]+("b" if grid[i]=="r" else "r")+grid[i+1:]
        frame["bgr"] = frame["bgr"][:6*i]+("ee3311" if grid[i]=="r" else "2211ee")+frame["bgr"][6*i+6:]
    elif control == "erased_marker":
        for f in frames:
            if "k" in f["row"] or ("r" in f["row"] and "b" in f["row"]):
                face = "r" if "r" in f["row"] else "b"
                f["row"] = f["row"].replace("w",face)
                f["bgr"] = "".join(("2211ee" if face=="r" else "ee3311") if color(int(rgb,16))=="w" else rgb
                                   for rgb in (f["bgr"][i:i+6] for i in range(0,len(f["bgr"]),6)))
    elif control == "repeated_flash":
        i = next(i for i,f in enumerate(frames) if f["seconds"] == record["flash"])
        frames[i+1].update(row=frames[i]["row"], bgr=frames[i]["bgr"])
    elif control == "unreadable_color":
        frame["bgr"] = "xxxxxx"+frame["bgr"][6:]
    elif control == "stale_grid":
        frame["row"] = ("b" if grid[0] == "r" else "r")+grid[1:]
    elif control == "changed_import":
        record["imported"]["kind"] = 37 if record["imported"]["kind"] == 0 else 0
    elif control == "changed_duration":
        record["imported"]["duration_ms"] = -1
    elif control in ("late_cut", "returned_to_red"):
        for f in frames:
            if (f["seconds"] < .6 if control == "late_cut" else .6 < f["seconds"] < 1.2):
                f.update(row=record["initial"], bgr=("2211ee"*30+"ffffff"*4+"2211ee"*30)*ROWS)
    elif control == "missing_viewport":
        del frame["viewport"]
    elif control == "changed_viewport":
        width, height = frame["viewport"]
        frame["viewport"] = [width, height-1]
    elif control == "mirrored_corner":
        for f in frames:
            row = f["row"]
            f["row"] = "".join(row[i:i+COLS][::-1] for i in range(0,len(row),COLS))
    elif control == "shifted_marker":
        # Move the incoming marker two samples to the right, preserving its width.
        import re
        frame["row"] = "".join(re.sub(r"(w+)bb", r"bb\1", grid[i:i+COLS])
                               for i in range(0,len(grid),COLS))
    elif control == "broken_seam":
        frame["row"] = grid.replace("bbb","bkb",1)
    elif control == "missing_scan":
        del frame["scan"]
    elif control == "broken_slats":
        # A hole between grid rows is visible only in the native scan.
        scan = frame["scan"]
        y = next(i for i in range(1,len(scan)-1)
                 if i not in frame["ys"] and scan[i-1:i+2] == "bbb")
        frame["scan"] = scan[:y]+"r"+scan[y+1:]
    elif control in ("lost_edge", "wrong_neighbor"):
        edges = next(f["edges"] for f in frames if f.get("edges"))
        if control == "lost_edge":
            edges.pop()
        else:
            edges[0][2] = 0xffffffff
    elif control == "repeated_reversal":
        i = next(i for i,f in enumerate(frames) if f["seconds"] == record["reversal"]["seconds"])
        frames[i+1]["row"] = frames[i]["row"]
    elif control == "lost_bar":
        frame["row"] = grid.replace("w","r")
    elif control == "lost_color":
        frame["row"] = grid.replace("b","?")
    elif control == "reverted":
        frames[-2]["row"] = record["initial"]
    elif control == "swapped_cells":
        # Preserve the count and reveal time of every colour. Reorder the
        # cells on every frame, so monotonicity and speed remain intact.
        indices = [i for i,c in enumerate(record["initial"]) if c != "w"]
        for f in frames:
            row = list(f["row"])
            for k,i in enumerate(indices):
                # Also shift adjacent rows relative to one another. A
                # plain modular permutation preserves vertical stripes.
                shifted = (k//60)*60 + (k+k//60)%60
                source = (shifted*137) % len(indices)
                row[i] = f["row"][indices[source]]
            f["row"] = "".join(row)
    else:
        raise ValueError(control)
