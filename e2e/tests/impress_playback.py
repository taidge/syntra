"""Measure the slideshow window on an interactive Windows test desktop."""
import json
import hashlib
import ctypes as c
from ctypes import wintypes as w
from time import perf_counter, sleep
import os
import struct

import transition_masks as masks

def bind(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.argtypes, fn.restype = args, result
    return fn

user, gdi = c.windll.user32, c.windll.gdi32
get_dc = bind(user, "GetDC", w.HDC, w.HWND)
release = bind(user, "ReleaseDC", c.c_int, w.HWND, w.HDC)
get_rect = bind(user,"GetClientRect", w.BOOL,w.HWND,c.POINTER(w.RECT))
pixel = bind(gdi, "GetPixel", w.DWORD, w.HDC, c.c_int, c.c_int)
create = bind(gdi, "CreateCompatibleDC", w.HDC,w.HDC)
bitmap = bind(gdi,"CreateCompatibleBitmap",w.HBITMAP,w.HDC,c.c_int,c.c_int)
select = bind(gdi, "SelectObject", w.HANDLE,w.HDC,w.HANDLE)
blit = bind(gdi,"BitBlt",w.BOOL,w.HDC,c.c_int,c.c_int,c.c_int,c.c_int,w.HDC,c.c_int,c.c_int,w.DWORD)
delete = bind(gdi,"DeleteObject",w.BOOL,w.HANDLE)
delete_dc = bind(gdi,"DeleteDC",w.BOOL,w.HDC)

get_bits = bind(gdi,"GetDIBits",c.c_int,w.HDC,w.HBITMAP,w.UINT,w.UINT,c.c_void_p,c.c_void_p,w.UINT)


def bitmap_reader(dc,bmp,old,width,height):
    # GetDIBits requires a deselected bitmap. Check colour order and the
    # top-down orientation against GetPixel on the same frozen frame.
    anchors = [(x,y,pixel(dc,x,y)) for x in (width//4,width//2,3*width//4)
               for y in (height//4,height//2,3*height//4)]
    if select(dc,old)!=bmp:
        raise RuntimeError("Could not release slideshow bitmap")
    header = c.create_string_buffer(struct.pack("<IiiHHIIiiII",40,width,-height,1,32,0,0,0,0,0,0))
    data = (c.c_uint32*(width*height))()
    if get_bits(dc,bmp,0,height,data,header,0)!=height:
        raise RuntimeError("Incomplete slideshow bitmap")

    def read(x,y):
        assert 0<=x<width and 0<=y<height
        bgr = data[y*width+x]
        return (bgr&255)<<16 | (bgr&0xff00) | ((bgr>>16)&255)

    assert all(read(x,y)==rgb for x,y,rgb in anchors), "bitmap colour or orientation mismatch"
    return read


def bounds(hwnd, blue=False, extra=None, pairs=False, transition=False, diagonal=False, marker_grid=None, capture=None):
    rect=w.RECT()
    if not get_rect(hwnd,c.byref(rect)) or rect.right < 200:
        return None
    width,height=rect.right,rect.bottom
    src=get_dc(hwnd)
    if not src:
        return None
    dc=create(src)
    bmp=bitmap(src,width,height)
    old=select(dc,bmp)
    try:
        if not blit(dc,0,0,width,height,src,0,0,0xCC0020):
            raise RuntimeError("Could not sample slide")
        if capture is not None:
            capture["seconds"] = perf_counter() - capture.pop("origin")
        def matches(x,y,blue=blue):
            rgb=pixel(dc,x,y)
            if blue:
                return rgb & 255 < 75 and rgb >> 8 & 255 < 100 and rgb >> 16 & 255 > 185
            return rgb & 255 > 185 and rgb >> 8 & 255 < 75 and rgb >> 16 & 255 < 85
        if transition:
            # Sample only the slide, excluding the black margins. The white
            # bar follows the page in a push, and stays centred in a wipe.
            span = min(width, height*16/9)
            if transition in masks.EFFECTS:
                read = (bitmap_reader(dc,bmp,old,width,height) if transition in masks.SLIDES
                        else lambda x,y: pixel(dc,x,y))
                return masks.sample(read, width/2, height/2, span, transition, capture)
            left = (width-span)/2
            red, incoming, bar = [], [], []
            for i in range(500):
                x = int(left + span*(i+.5)/500)
                rgb = pixel(dc, x, height//2)
                r, g, b = rgb & 255, rgb >> 8 & 255, rgb >> 16 & 255
                if r > 185 and g < 75 and b < 85:
                    red.append(i)
                elif r < 75 and g < 100 and b > 185:
                    incoming.append(i)
                elif min(r,g,b) > 230:
                    bar.append(i)
            def band(points):
                if not points:
                    return [0, None]
                return [len(points)/500, (sum(points)/len(points)+.5)/500]
            return dict(red=band(red), blue=band(incoming), bar=band(bar))
        def measure_marker():
            # Require slide two's green marker, independently of UNO.
            span = min(width, height*16/9)
            colors = [pixel(dc,round(width/2 + (i-15.5)*span/32),
                           round(height/2 + (j-8.5)*span/32))
                      for i in range(32) for j in range(18)]
            green = sum(v & 255 < 75 and v >> 8 & 255 > 185 and v >> 16 & 255 < 85 for v in colors)
            marker_grid.extend([width,height,green])
        if pairs:
            # One BitBlt freezes both rows, so an in-flight frame can't mix
            # the original position and the copy from different timestamps.
            slide_h = min(height, width*9/16)
            cut = round(height/2-.16*slide_h)
            def rect_at(cy, yrange, color):
                xs = [x for x in range(0,width,3) if matches(x,cy,color)]
                if not xs or any(b-a>3 for a,b in zip(xs,xs[1:])):
                    return None
                ys = [y for y in yrange if matches(xs[len(xs)//2],y,color)]
                return [xs[0],xs[-1],ys[0],ys[-1]] if ys else None
            rows = [[rect_at(cy, ys, color) for color in (False, True)]
                    for cy, ys in [(height//2, range(cut,height,3)),
                                   (round(height/2-.32*slide_h), range(0,cut,3))]]
            if marker_grid is not None and rows == [[None,None],[None,None]]:
                measure_marker()
            return rows
        cy = height//2
        if diagonal:
            # Search the entire frame. A scan down the middle of the slide
            # loses an off-axis shape well before it reaches its destination.
            stride = max(1, int(min(width,height*16/9)/16))
            cy = next((y for y in range(0,height,stride)
                       if any(matches(x,y) for x in range(0,width,stride))), None)
            if cy is None:
                if marker_grid is not None:
                    measure_marker()
                return None
        xs=[x for x in range(0,width,3) if matches(x,cy)]
        if not xs:
            return None
        if extra is not None:
            gaps = [i for i in range(1,len(xs)) if xs[i]-xs[i-1] > 3]
            if gaps:
                cut, = gaps
                left, xs = xs[:cut], xs[cut:]
                ys = [y for y in range(0,height,3) if matches(left[len(left)//2],y)]
                extra.extend([left[0],left[-1],ys[0],ys[-1]])
        ys=[y for y in range(0,height,3) if matches(xs[len(xs)//2],y)]
        if not ys:
            return None
        return [xs[0],xs[-1],ys[0],ys[-1],width,height]
    finally:
        select(dc,old)
        delete(bmp)
        delete_dc(dc)
        release(hwnd,src)

if not __debug__:
    raise RuntimeError("Playback acceptance requires Python assertions")


PASSES = {
    "repeat": 2, "third_pass": 3, "single_pass": 1,
    "fraction": 1.5, "long_fraction": 2.5, "rounded": 2,
    "limited": 1.5, "long_limit": 2.5, "uncapped": 3,
}

TIMERS = {"timed_push":4000, "later_push":5200, "click_disabled":4000, "click_enabled":4000}
CLICK_TESTS = ("click_disabled", "click_enabled")

# Expected offsets from the original centre, measured in slide fractions.
# These sources go through the exporter, unlike the XML mutations below.
PROJECTED = {
    "parent_to": (.07, .08, .325, -.20),
    "parent_by": (0, 0, .225, .20),
    "motion_conflict": (-.03, .04, .325, -.25),
}
NESTED = {"nested_parent": "parent_to", "nested_by": "parent_by"}
NESTED_CASES = {name: dict.fromkeys((name, name+"_group", name+"_click", name+"_group_click"), "passed")
                for name in NESTED}
NESTED_PATHS = {key: PROJECTED[NESTED[name]] for name, cases_ in NESTED_CASES.items() for key in cases_}
CHILD_TARGETS = {key for key in NESTED_PATHS if key.removesuffix("_click") in NESTED}
GROUPS = {
    **{name: {name:"passed"} for name in PROJECTED},
    **NESTED_CASES,
    "vectors": {"vectors":"passed", "moved_pivot":"passed", "offset_by":"passed",
                "inverted_y":"vertical_inversion_detected"},
    "timed_push": {"timed_push":"passed", "later_push":"passed",
                   "click_disabled":"passed", "click_enabled":"passed"},
    "push": {**dict.fromkeys(masks.EFFECTS, "passed"), "push":"passed", "quick_push":"passed", "right_push":"opposite_direction_detected",
             "wipe":"stationary_bar_detected", "cover":"passed", "pull":"passed",
             "right_cover":"opposite_direction_detected", "right_pull":"opposite_direction_detected"},
    "playback": {"playback": "passed", "reversed": "reversed_order_detected"},
    "dependency": {"dependency": "passed", "stretched": "passed", "early": "early_scale_detected"},
    "join": {"join": "passed", "long_red": "passed", "long_blue": "passed", "early_join": "early_join_detected"},
    "fraction": {"fraction":"passed", "long_fraction":"passed", "rounded":"rounding_detected"},
    "limited": {"limited":"passed", "long_limit":"passed", "uncapped":"limit_loss_detected"},
    "repeat": {"repeat": "passed", "third_pass": "passed", "single_pass": "missing_repeat_detected"},
    "trigger": {"trigger":"passed", "blue_first":"passed", "once_only":"passed", "wrong_button":"wrong_button_detected"},
    "copies": {"copies":"passed", "group_targets":"passed", "reversed_copies":"reversed_copies_detected"},
    "grouped": {"grouped":"passed", "reversed_grouped":"reversed_copies_detected"},
    "cascade": {"cascade": "passed", "long_scale": "passed", "bypass": "bypass_detected"},
}


def group_cases(name):
    return {name:"passed"} if name in masks.EFFECTS else GROUPS[name]


def cases(path, directory):
    from shutil import copyfile
    names = group_cases(path.stem)
    for name in names:
        target = directory / (name + ".pptx")
        if name in masks.EFFECTS:
            # Play the actual re-export, checking that no unrelated object
            # or timing setting changed alongside its effect.
            masks.check_package(path.with_name("push.pptx"), path.with_name(target.name))
            copyfile(path.with_name(target.name), target)
        elif name in NESTED_PATHS and name.endswith("_click"):
            copyfile(directory / (name.removesuffix("_click")+".pptx"), target)
        elif name == path.stem or name in ("blue_first", "click_disabled"):
            copyfile(path, target)
        else:
            playback_control(path, target)
        yield target, names[name] != "passed"


def playback_control(source, target):
    """Alter one duration, event or click order while keeping geometry fixed."""
    from xml.etree import ElementTree as ET
    from zipfile import ZipFile

    with ZipFile(source) as src, ZipFile(target, "w") as dst:
        for entry in src.infolist():
            data = src.read(entry)
            if source.stem in NESTED and entry.filename == "ppt/slides/slide1.xml":
                # Retarget just the motion. Keep the child geometry and path identical.
                assert target.stem == source.stem+"_group" and data.count(b'spid="4"') == 1
                data = data.replace(b'spid="4"', b'spid="2"')
            elif source.stem == "timed_push" and entry.filename == "ppt/slides/slide1.xml":
                assert data.count(b'advTm="4000"') == data.count(b'advClick="0"') == 1
                if target.stem == "later_push":
                    data = data.replace(b'advTm="4000"', b'advTm="5200"')
                else:
                    assert target.stem == "click_enabled"
                    data = data.replace(b'advClick="0"', b'advClick="1"')
            elif source.stem == "push" and entry.filename == "ppt/slides/slide2.xml":
                original = data
                # Keep namespace prefixes referenced by mc:Ignorable intact.
                if target.stem == "quick_push":
                    data = data.replace(b'p14:dur="1600"', b'p14:dur="800"')
                else:
                    effect = target.stem.removeprefix("right_")
                    assert effect in ("push", "wipe", "cover", "pull")
                    direction = "r" if target.stem.startswith("right_") else "l"
                    data = data.replace(b'<p:push dir="l"', f'<p:{effect} dir="{direction}"'.encode("ascii"))
                assert data != original
            elif source.stem not in ("push","timed_push") and entry.filename == "ppt/slides/slide1.xml":
                root = ET.fromstring(data)
                if source.stem == "vectors":
                    motion, = root.findall(".//{*}animMotion")
                    assert motion.get("path") == "M -0.03 0.04 L 0.125 -0.25 E"
                    if target.stem == "moved_pivot":
                        motion.find("{*}rCtr").set("x","80000")
                    elif target.stem == "offset_by":
                        motion.remove(motion.find("{*}from"))
                        dest = motion.find("{*}to")
                        dest.tag = dest.tag.removesuffix("to")+"by"
                        motion.set("path", "M 0 0 L 0.125 -0.25 E")
                    else:
                        assert target.stem == "inverted_y"
                        motion.find("{*}to").set("y","25000")
                        motion.set("path", "M -0.03 0.04 L 0.125 0.25 E")
                elif target.stem == "group_targets":
                    # Keep the same bounds and six behaviors. Give each target
                    # an identity group, moving its drawing to a new child ID.
                    tree = root.find(".//{*}spTree")
                    p = tree.tag.removesuffix("spTree")
                    shapes = tree.findall("{*}sp")
                    assert len(shapes) == 4
                    for shape in shapes:
                        props = shape.find("{*}nvSpPr/{*}cNvPr")
                        ident = props.attrib["id"]
                        props.set("id", str(100+int(ident)))
                        group = ET.Element(p+"grpSp")
                        nv = ET.SubElement(group, p+"nvGrpSpPr")
                        ET.SubElement(nv, p+"cNvPr", id=ident, name="Group "+ident)
                        ET.SubElement(nv, p+"cNvGrpSpPr")
                        ET.SubElement(nv, p+"nvPr")
                        base = shape.find("{*}spPr/{*}xfrm")
                        a = base.tag.removesuffix("xfrm")
                        transform = ET.SubElement(ET.SubElement(group, p+"grpSpPr"), a+"xfrm")
                        for field, original in (("off","off"),("ext","ext"),("chOff","off"),("chExt","ext")):
                            ET.SubElement(transform, a+field, base.find(a+original).attrib)
                        tree[list(tree).index(shape)] = group
                        group.append(shape)
                elif target.stem in ("once_only", "wrong_button"):
                    listener, = root.findall(".//{*}cTn[@nodeType='interactiveSeq']")
                    if target.stem == "once_only":
                        assert listener.get("restart") == "whenNotActive"
                        listener.set("restart", "never")
                    else:
                        button, = listener.findall("{*}stCondLst/{*}cond/{*}tgtEl/{*}spTgt")
                        assert button.get("spid") == "3"
                        button.set("spid", "2")
                elif target.stem in ("long_red", "long_blue"):
                    red, blue = root.findall(".//{*}animMotion/{*}cBhvr/{*}cTn")
                    assert (red.get("dur"), blue.get("dur")) == ("1200", "800")
                    (red if target.stem == "long_red" else blue).set("dur", "2200")
                elif target.stem in ("long_fraction","rounded","long_limit","uncapped"):
                    motion, = root.findall(".//{*}animMotion/{*}cBhvr/{*}cTn")
                    if target.stem in ("long_fraction","rounded"):
                        assert motion.get("repeatCount") == "1500"
                        motion.set("repeatCount","2500" if target.stem == "long_fraction" else "2000")
                    else:
                        assert motion.attrib.pop("repeatDur") == "1800"
                        if target.stem == "long_limit":
                            motion.set("repeatDur","3000")
                        else:
                            motion.set("repeatCount","3000")
                elif target.stem in ("third_pass", "single_pass"):
                    motion, = root.findall(".//{*}animMotion/{*}cBhvr/{*}cTn")
                    assert motion.get("repeatCount") == "2000"
                    motion.set("repeatCount", "3000" if target.stem == "third_pass" else "1000")
                elif target.stem == "long_scale":
                    scale, = root.findall(".//{*}animScale/{*}cBhvr/{*}cTn")
                    assert scale.get("dur") == "1200"
                    scale.set("dur", "2200")
                elif target.stem == "bypass":
                    tail, = root.findall(".//{*}cond/{*}tn[@val='60']")
                    tail.set("val", "50")
                elif target.stem in ("early", "early_join"):
                    cond, = root.findall(".//{*}cond[@evt='end']")
                    cond.set("evt","begin")
                elif target.stem == "stretched":
                    motion = root.find(".//{*}animMotion/{*}cBhvr/{*}cTn")
                    assert motion.get("dur") == "1200"
                    motion.set("dur", "2200")
                else:
                    groups = root.find(".//{*}cTn[@nodeType='mainSeq']/{*}childTnLst")
                    assert len(groups) == 2
                    assert groups[0].find(".//{*}animMotion") is not None
                    assert groups[1].find(".//{*}animScale") is not None
                    groups[0], groups[1] = groups[1], groups[0]
                data = ET.tostring(root)
            dst.writestr(entry, data)


def impress_targets(page):
    """Record actual UNO targets, independent of the package XML."""
    targets = []
    def visit(node):
        target = getattr(node, "Target", None)
        if target is not None:
            targets.append([target.Name, node.Type, node.Duration])
        if hasattr(node, "createEnumeration"):
            children = node.createEnumeration()
            while children.hasMoreElements():
                visit(children.nextElement())
    visit(page.getAnimationNode())
    return targets


def play(doc, toolkit, path, report, version, negative=False, *, windowed=False):
    # Full-screen playback needs the normal frame. Suppress deferred editor
    # layout until its disposal to avoid a resize during document close.
    layout = doc.CurrentController.Frame.LayoutManager
    layout.setVisible(False)
    layout.lock()
    targets = impress_targets(doc.DrawPages[0]) if path.stem in GROUPS["grouped"] or path.stem in NESTED_PATHS else None
    advance_ms = None
    if path.stem in TIMERS:
        page = doc.DrawPages[0]
        assert page.Change == 1
        advance_ms = round(page.HighResDuration*1000)
    imported = None
    if path.stem in masks.RAW_EFFECTS:
        page = doc.DrawPages[1]
        imported = dict(kind=page.TransitionType, subtype=page.TransitionSubtype,
                        duration_ms=round(page.TransitionDuration*1000))
        print("Imported transition", imported, flush=True)
    show = doc.Presentation
    show.IsFullScreen = not windowed
    show.IsAutomatic = False
    show.IsEndless = False
    show.AllowAnimations = True
    def handles():
        return {toolkit.getTopWindow(i).getWindowHandle((),1) for i in range(toolkit.TopWindowCount)}

    print("Starting slideshow",flush=True)
    show.start()
    try:
        sample(handles,lambda:show.Controller.gotoNextEffect(),
               lambda:show.isRunning() and (path.stem in CHILD_TARGETS or path.stem in GROUPS["grouped"] or show.Controller.CurrentSlideIndex == 0),
               path,report,"LibreOffice Impress",version,negative,targets,
               lambda:show.Controller.CurrentSlideIndex+1, advance_ms, windowed=windowed, imported=imported)
        if path.stem in masks.EFFECTS:
            assert show.IsFullScreen == (not windowed), "Unexpected Impress presentation mode"
    finally:
        stop_show(show, toolkit)


def stop_show(show, toolkit):
    # Closing the document while Impress is still disposing the slideshow
    # and presenter console can tear down the UNO bridge between cases.
    show.end()
    deadline = perf_counter() + 5
    while show.isRunning():
        if perf_counter() > deadline:
            raise TimeoutError("Impress did not exit the slideshow")
        toolkit.processEventsToIdle()
        sleep(.05)
    toolkit.processEventsToIdle()


def skipped_group(record, key, initial, missing, duration):
    """The first click advanced the show. Require both UNO and pixel evidence."""
    w,h = record["initial"][-2:]
    last = 0
    advanced = None
    for frame in record["frames"]:
        elapsed = frame["seconds"]
        assert last < elapsed < last+.35
        if frame[key] == missing:
            assert frame.get("marker_grid") == [w,h,32*18] and frame["page"] == 2, frame
            advanced = advanced or elapsed
        else:
            assert advanced is None and elapsed < .35 and frame[key] == initial
        last = elapsed
    assert last >= duration and advanced is not None and advanced < .35
    return dict(result="group_children_not_played", advanced=advanced)


def vector_result(record, name):
    """Recompute motion and optional scale from the measured pixel bounds."""
    left,right,top,bottom,wid,ht = record["initial"]
    width = min(wid, ht*16/9)
    height = width*9/16
    w0, h0 = right-left, bottom-top
    assert abs(w0/width-.1)<.01 and abs(h0/height-.2)<.01
    assert abs((left+right-wid)/(2*width)+.3)<.01 and abs((top+bottom-ht)/(2*height))<.01
    x0,y0 = (0,0) if name == "offset_by" else (-.03,.04)
    x1,y1 = .125, .25 if name == "inverted_y" else -.25
    if name in PROJECTED:
        x0,y0,x1,y1 = PROJECTED[name]
    steps = [(1,"motion94")]
    if name in NESTED_PATHS:
        x0,y0,x1,y1 = NESTED_PATHS[name]
        if name.endswith("_click"):
            assert record.get("click") == [wid//2,ht//2]
        else:
            assert "click" not in record
        if record["reader"] == "LibreOffice Impress":
            target = "Shape 4" if name in CHILD_TARGETS else "Group 2"
            assert record["uno_targets"] == [[target,6,1.2]], record["uno_targets"]
            if name in CHILD_TARGETS and record["frames"][-1]["bounds"] is None:
                assert all(f["step"] == 1 for f in record["frames"])
                return skipped_group(record, "bounds", record["initial"], None, 1.65)
    else:
        steps.append((2,"scale94"))
    result = {"result": GROUPS["vectors"].get(name,"passed")}
    frames = iter(record["frames"])
    for step, key in steps:
        reached = None
        phases = set()
        last = previous = 0
        for frame in frames:
            seconds = frame["seconds"]
            assert frame["step"] == step and last < seconds < last+.35
            last = seconds
            l,r,t,b,w,h = frame["bounds"]
            assert (w,h) == (wid,ht) and 0 <= l < r < w and 0 <= t < b < h
            dx = (l+r-left-right)/(2*width)
            dy = (t+b-top-bottom)/(2*height)
            sx,sy = (r-l)/w0,(b-t)/h0
            if step == 1:
                assert abs(sx-1)<.06 and abs(sy-1)<.06
                if abs(dx)<.003 and abs(dy)<.003 and seconds < .25 and not previous:
                    continue
                progress = (dy-y0)/(y1-y0)
                assert abs(dx-x0-progress*(x1-x0))<.006, frame
            else:
                assert abs(dx-x1)<.006 and abs(dy-y1)<.006, frame
                progress = sx-1
                assert abs((sy-1)*2-progress)<.12, frame
            assert previous-.06 <= progress <= 1.08, (frame,progress)
            if reached is not None:
                assert progress >= .9
            previous = progress
            if .1 < progress < .45 or .55 < progress < .9:
                phases.add(progress > .5)
            if progress >= .94 and reached is None:
                reached = seconds
            if seconds >= 1.65:
                break
        assert phases == {False, True} and last >= 1.65 and abs(previous-1)<.04
        assert reached is not None and .85 <= reached <= 1.55, (key, reached)
        result[key] = reached
    assert next(frames, None) is None
    return result


def parallel(record, name):
    """Both shapes move at once. Scale depends on the end of the parallel container."""
    l, r, t, b, w, h = record["initial"]
    left, right, top, bottom, _, _ = record["marker"]
    width = min(w, h*16/9)
    durations = (2.2 if name == "long_red" else 1.2, 2.2 if name == "long_blue" else .8)
    started = [None, None, None]
    done = [None, None, None]
    middle = [False, False, False]
    previous = [0, 0, 0]
    overlap = False
    for frame in record["frames"]:
        elapsed = frame["seconds"]
        x, z, y, q = frame["rect"]
        a, c, u, v = frame["blue"]
        assert abs((c-a)-(right-left)) < 7 and abs(u-top) < 7 and abs(v-bottom) < 7
        assert abs(y+q-t-b) < .025*width*9/16
        progress = ((x+z-l-r)/(.8*width), (a+c-left-right)/(.2*width), (z-x)/(r-l)-1)
        assert abs(((q-y)/(b-t)-1)*2-progress[2]) < .14
        overlap |= .12 < progress[0] < .85 and .12 < progress[1] < .85
        for i, value in enumerate(progress):
            assert previous[i]-.08 <= value <= 1.08, (elapsed, i, value)
            previous[i] = value
            if value > .08 and started[i] is None:
                started[i] = elapsed
            if .2 < value < .8:
                middle[i] = True
            if value >= .94 and done[i] is None:
                done[i] = elapsed
    assert overlap and all(middle) and all(abs(p-1) < .08 for p in previous)
    for i, duration in enumerate(durations):
        assert started[i] < .50 and abs(done[i]-duration) < .32, (started, done)
    base = 0 if name == "early_join" else max(done[:2])
    assert .30 < started[2]-base < .80 and abs(done[2]-base-1.55) < .28, (started, done)
    return dict(motion94=done[0], marker94=done[1], scale08=started[2], scale94=done[2])


def trigger_steps(name):
    # The first color is the actual pointer target, the second is the
    # shape expected to animate. A plain click advances only the main sequence.
    main, listener = ("red", "blue"), ("blue", "red")
    if name == "wrong_button":
        return [("red", "red")]
    return [listener, main] if name == "blue_first" else [main, listener]


def trigger_result(record, name):
    first = record["initial"]
    marker = record["marker"]
    width = min(first[4], first[5]*16/9)
    assert abs((marker[0]+marker[1]-first[4])/(2*width)-.30) < .01
    assert abs((marker[1]-marker[0])/width-.05) < .01
    steps = trigger_steps(name)
    assert len(record["clicks"]) == len(steps)
    red, blue = first[:4], marker[:4]
    metrics = {}
    duplicate = False
    for i, (target, moving) in enumerate(steps, 1):
        click = record["clicks"][i-1]
        box = red if target == "red" else blue
        assert click == [target, (box[0]+box[1])//2, (box[2]+box[3])//2]
        frames = [f for f in record["frames"] if f["click"] == i]
        assert frames and frames[0]["seconds"] < .25
        assert all(0 < b["seconds"]-a["seconds"] < .30 for a,b in zip(frames,frames[1:]))
        last, middle = 0, False
        for f in frames:
            rect, point = f["rect"], f["blue"]
            assert abs(point[1]-point[0]-marker[1]+marker[0]) < 7
            assert abs(point[2]-marker[2]) < 7 and abs(point[3]-marker[3]) < 7
            if f["extra"]:
                # Impress may draw the original again after a restartable
                # sequence ends. Count it separately from the moving shape.
                assert f["extra"] == first[:4] and record["reader"] == "LibreOffice Impress"
                assert name != "once_only" and abs((rect[1]-rect[0])/(first[1]-first[0])-2) < .08
                duplicate = True
            if moving == "blue":
                assert all(abs(x-y) < 6 for x,y in zip(rect,red))
                progress = (point[0]+point[1]-marker[0]-marker[1])/(.2*width)
                assert last-.08 <= progress <= 1.08
                last = progress
                middle |= .2 < progress < .8
                if progress >= .94:
                    metrics.setdefault("marker94", f["seconds"])
            else:
                assert all(abs(x-y) < 6 for x,y in zip(point,blue))
        if moving == "blue":
            assert middle and abs(last-1) < .08 and abs(metrics["marker94"]-.8) < .32
        else:
            metrics.update(repetition(dict(initial=first, frames=frames), 1))
        red, blue = frames[-1]["rect"], frames[-1]["blue"]
    return dict(metrics, duplicate_at_origin=duplicate)


def click_at(hwnd, x, y):
    # Only address the tested show's client area. Never move the system cursor.
    post = bind(user, "PostMessageW", w.BOOL, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    for msg, flags in ((0x200, 0), (0x201, 1), (0x202, 0)):
        assert post(hwnd, msg, flags, x | y << 16)
        sleep(.02)


def click_shapes(hwnd, handles, running, record, name):
    record["marker"] = bounds(hwnd, True)
    assert record["marker"]
    record["clicks"] = []
    for step, (color, moving) in enumerate(trigger_steps(name), 1):
        box = record["initial"] if color == "red" else record["marker"]
        key = "rect" if color == "red" else "blue"
        if step > 1:
            box = record["frames"][-1][key]
        x, y = (box[0]+box[1])//2, (box[2]+box[3])//2
        record["clicks"].append([color, x, y])
        assert running() and hwnd in handles()
        click_at(hwnd, x, y)
        start = perf_counter()
        while True:
            elapsed = perf_counter()-start
            extra = []
            red = bounds(hwnd, extra=extra)
            blue = bounds(hwnd, True)
            assert red and blue
            record["frames"].append(dict(click=step, seconds=elapsed, rect=red[:4], blue=blue[:4], extra=extra))
            if elapsed >= (1.25 if moving == "blue" else 3.35):
                break
            sleep(.055)
        assert running()
    measured = trigger_result(record, name)
    record.update(measured, result="wrong_button_detected" if name == "wrong_button" else "passed")
    print(f"Shape clicks {name}: {measured}", flush=True)


def repetition(record, expected):
    """Count resets and measure progress within the last (possibly partial) pass."""
    import math
    cycles = math.ceil(expected)
    endpoint = expected - cycles + 1
    l, r, t, b, w, h = record["initial"]
    width = min(w, h*16/9)
    resets = []
    motion_done = None
    last = 0
    middle = scale_middle = False
    scale_start = scale_done = None
    previous = None
    previous_time = -1
    previous_scale = 1
    for frame in record["frames"]:
        elapsed = frame["seconds"]
        assert elapsed > previous_time and (previous_time < 0 or elapsed-previous_time < .30)
        previous_time = elapsed
        x, z, y, q = frame["rect"]
        progress = (x+z-l-r)/(.8*width)
        sx, sy = (z-x)/(r-l), (q-y)/(b-t)
        assert abs(y+q-t-b) < .025*width*9/16
        assert abs((sy-1)*2-(sx-1)) < .14 and previous_scale-.08 <= sx <= 2.08
        previous_scale = sx
        if progress < last-.08:
            assert last > .80 and progress < .20 and middle and scale_start is None
            resets.append(elapsed)
            assert abs(elapsed - len(resets)*1.2) < .32
            middle = False
        assert -.04 <= progress <= 1.04
        distance = endpoint if len(resets) == cycles-1 else 1
        assert progress <= distance+.04
        middle |= .2*distance < progress < .8*distance
        if progress >= .94*distance and last < .94*distance:
            previous = elapsed
        elif progress < .94*distance:
            previous = None
        last = progress
        if sx > 1.08:
            assert abs(progress-endpoint) < .04 and len(resets) == cycles-1 and middle
            if scale_start is None:
                scale_start = elapsed
                assert previous is not None
                motion_done = previous
            scale_middle |= 1.2 < sx < 1.8
            if sx >= 1.94 and scale_done is None:
                scale_done = elapsed
    assert motion_done is not None and len(resets) == cycles-1
    assert scale_middle and scale_done and abs(sx-2) < .08 and abs(sy-1.5) < .08
    assert abs(progress-endpoint) < .04 and abs(motion_done-1.2*expected) < .32
    assert .30 < scale_start-motion_done < .80
    assert abs(scale_done-motion_done-1.55) < .28
    return dict(resets=resets, endpoint=progress, motion94=motion_done, scale08=scale_start, scale94=scale_done)



def initial_slide(row):
    return (row and row["red"][0] > .93 and not row["blue"][0]
            and abs(row["bar"][0]-.05)<.01 and abs(row["bar"][1]-.5)<.01)


def red_slide(handles, opened=None, probes=None, effect=None):
    if probes is not None:
        probe = dict(requested=perf_counter()-opened, samples=[])
        probes.append(probe)
    windows = list(handles())
    if probes is not None:
        probe["enumerated"] = perf_counter()-opened
    for hwnd in windows:
        if effect in masks.EFFECTS:
            grid = bounds(hwnd, transition=effect)
            if grid == masks.marker(effect in masks.VERTICAL):
                return hwnd, grid
            continue
        capture = None if probes is None else dict(origin=opened, requested=perf_counter()-opened)
        row = bounds(hwnd, transition=True, capture=capture)
        if capture is not None:
            capture.pop("origin", None)  # An unavailable window has no bitmap.
            probe["samples"].append(dict(**capture, analyzed=perf_counter()-opened, row=row))
        if initial_slide(row):
            return hwnd, row
    return None, None


def first_visible(probes):
    previous = 0.
    visible = None
    for probe in probes:
        assert visible is None and previous <= probe["requested"] <= probe["enumerated"]
        previous = probe["enumerated"]
        for sample in probe["samples"]:
            assert visible is None and previous <= sample["requested"] <= sample["analyzed"]
            if sample["row"] is None:
                assert "seconds" not in sample
            else:
                assert sample["requested"] <= sample["seconds"] <= sample["analyzed"]
                if initial_slide(sample["row"]):
                    visible = sample["seconds"]
            previous = sample["analyzed"]
    assert visible is not None and visible <= 2
    return visible


def timer_windows(record):
    """Bracket each threshold between the previous and first crossing capture."""
    windows = {}
    previous = 0.
    for index, frame in enumerate(record["frames"], 1):
        row = frame["row"]
        blue, red = row["blue"][0], row["red"][0]
        if blue + red > 0:
            fraction = blue / (blue + red)
            for key, reached in (("start", fraction > .02), ("end", fraction >= .99)):
                if reached and key not in windows:
                    windows[key] = dict(frame=index, fraction=fraction,
                                        previous=previous, captured=frame["seconds"],
                                        gap=frame["requested"]-previous,
                                        capture=frame["seconds"]-frame["requested"],
                                        analysis=frame["analyzed"]-frame["seconds"])
        previous = frame["seconds"]
    return windows


def transition_result(record, name):
    previous = record["advance_seconds"]
    assert 0 <= previous < .35
    frames = record["frames"]
    assert frames and record["final_slide"] == 2
    captured = 0.
    for frame in frames:
        assert previous <= frame["requested"] <= frame["seconds"] <= frame["analyzed"]
        assert 0 < frame["seconds"] - captured < .35
        captured, previous = frame["seconds"], frame["analyzed"]
    observed = dict(max_capture=max(f["seconds"]-f["requested"] for f in frames),
                    max_analysis=max(f["analyzed"]-f["seconds"] for f in frames))
    if name in masks.EFFECTS:
        result = masks.evaluate(record,name)
        if name in masks.SLIDES and "native_seams" in record:
            assert record["native_seams"] == masks.native_seams(frames,result["incoming_side"])
        return {**observed, **result}
    first = record["initial"]
    assert initial_slide(first)
    previous = last = 0.
    started = done = None
    incoming_left = None
    phases = set()
    for frame in record["frames"]:
        elapsed = frame["seconds"]
        last = elapsed
        row = frame["row"]
        r, rx = row["red"]
        b, bx = row["blue"]
        bar, x = row["bar"]
        assert abs(r+b+bar-1) < .025 and abs(bar-.05)<.015, frame
        progress = b/(b+r)
        assert progress >= previous-.02
        previous = progress
        if progress > .02 and started is None:
            started = elapsed
        if progress >= .99 and done is None:
            done = elapsed
        if .1 < progress < .4 or .6 < progress < .9:
            phases.add(progress > .5)
            # Measure the two colours separately. Swapping the blue
            # centroid alone must not pass a reversal test.
            assert min(bx, rx) < .5 < max(bx, rx), frame
            if incoming_left is None:
                incoming_left = bx < rx
            assert (bx < rx) == incoming_left, frame
            # Cover moves only the incoming page, pull only the outgoing one.
            stationary = (name == "wipe" or (name.endswith("cover") and progress < .5)
                          or (name.endswith("pull") and progress > .5))
            expected = .5 if stationary else (.5 + (progress if incoming_left else -progress)) % 1
            assert abs(x-expected) < .05, (frame, expected)
    assert phases == {False,True} and previous == 1 and last>=2.5
    assert abs(x-.5)<.01
    duration = .8 if name == "quick_push" else 1.6
    status = GROUPS["push"].get(name, "passed")
    assert ("click" in record) == (name in CLICK_TESTS)
    if name in CLICK_TESTS:
        x, y = record["click"]
        assert x>0 and y>0
    if name in TIMERS:
        if record["reader"] == "LibreOffice Impress":
            timer = TIMERS[name]
            assert record["uno_advance_ms"] in (timer, timer//1000*1000)
        assert 2 <= record["before_sample"] < 2.5 and last >= TIMERS[name]/1000+.5
    assert started is not None and done is not None and abs(done-started-duration) < .3
    immediate = started < .4 and abs(done-duration) < .32
    if name == "click_disabled" and immediate and record["reader"] == "LibreOffice Impress":
        status = "advanced_despite_click_disabled"
    elif name in TIMERS and name != "click_enabled":
        assert abs(started+record["before_sample"]-TIMERS[name]/1000) < .5, (name, started)
    else:
        assert immediate, (name, started, done)
    # ECMA-376 part 1 §§19.5.32, 58, 59 show l moving left (new
    # colour on the right). Keep the visual difference separate from time.
    differs = incoming_left != name.startswith("right_")
    if differs:
        assert record["reader"] == "LibreOffice Impress" and name != "wipe"
    result = dict(**observed, result=status, start=started, end=done, incoming_side="left" if incoming_left else "right",
                  direction_differs_from_example=differs)
    if name in TIMERS:
        assert record["first_visible"] == first_visible(record["probes"])
        assert record["probes"][-1]["samples"][-1]["analyzed"] <= record["before_sample"]
        result["visible_to_motion"] = record["before_sample"] + started - record["first_visible"]
        assert record["windows"] == timer_windows(record), (name, "stale capture windows")
    return result


def check_transition_controls(record, name):
    """Require the offline checker to reject each corrupted trace on its own."""
    controls = ["wrong_slide", "wrong_speed", "skipped_motion", "truncated",
                "late_advance", "late_request", "early_analysis"]
    if name in masks.RAW_EFFECTS:
        if name in masks.STOCHASTIC:
            controls.append("frozen_middle")
        if "motion" in record and record["motion"]!="wipe":
            controls.append("broken_moving_marker")
        if name == "random" and "choice" not in record:
            controls.append("reversed_pixel")
        if record["result"] == "dissolve_tiles_reverted":
            controls.append("broken_tile")
        if name in masks.ZOOMS or name in masks.SLIDES:
            controls.extend(["missing_viewport", "changed_viewport"])
        if name in masks.SLIDES:
            controls.extend(["missing_native","wrong_native","interior_black"])
            if record["native_seams"]:
                controls.append("wide_seam")
        if name == "newsflash":
            controls.append("erased_marker")
        controls.extend(["unreadable_color", "stale_grid", "changed_duration", "changed_import"])
        if record.get("flash") is not None:
            controls.append("repeated_flash")
        if record["shape"] == "cut":
            controls.remove("wrong_speed")
            controls.extend(["late_cut", "returned_to_red"])
        else:
            controls.extend(["lost_bar", "reverted"])
    elif name in masks.EFFECTS:
        controls.extend(["lost_bar", "lost_color", "reverted", "swapped_cells"])
        if record["result"] == "corner_slide_instead_of_strips":
            controls.extend(["mirrored_corner", "shifted_marker", "broken_seam",
                             "missing_viewport", "changed_viewport"])
        if name == "blinds_horz":
            controls.extend(["broken_slats", "missing_scan"])
        if name == "diamond" and any(f.get("edges") for f in record["frames"]):
            controls.extend(["lost_edge", "wrong_neighbor"])
        if record.get("reversal"):
            controls.append("repeated_reversal")
    else:
        controls.extend(["wrong_direction", "wrong_bar"])
    if name.endswith(("cover", "pull")):
        controls.extend(["both_pages_move", "both_pages_fixed"])
    if name in TIMERS:
        controls.extend(("late_first_frame", "late_enumeration", "missing_initial_bar",
                         "earlier_match", "duplicate_timestamp", "stale_start", "stale_end"))
    if name in CLICK_TESTS:
        controls.append("missing_click")
    def corrupt(broken, control):
        frames = broken["frames"]
        if control == "wrong_slide":
            broken["final_slide"] = 1
        elif control == "late_advance":
            broken["advance_seconds"] = frames[0]["requested"] + .01
        elif control == "late_request":
            frames[0]["requested"] = frames[0]["seconds"] + .01
        elif control == "early_analysis":
            frames[0]["analyzed"] = frames[0]["seconds"] - .01
        elif control == "wrong_speed":
            # Warp all three readings together. Ordering is still valid.
            start, end, last = record["start"], record["end"], frames[-1]["seconds"]
            for frame in frames:
                for field in ("requested", "seconds", "analyzed"):
                    t = frame[field]
                    if start < t <= end:
                        frame[field] = start+(t-start)*.45
                    elif end < t < last:
                        frame[field] -= (end-start)*.55*(last-t)/(last-end)
        elif control == "wrong_direction":
            for frame in frames:
                blue = frame["row"]["blue"]
                if blue[1] is not None:
                    blue[1] = 1-blue[1]
        elif control in ("both_pages_move", "both_pages_fixed"):
            for frame in frames:
                row = frame["row"]
                progress = row["blue"][0] / (row["blue"][0] + row["red"][0])
                delta = progress if record["incoming_side"] == "left" else -progress
                row["bar"][1] = .5 if control == "both_pages_fixed" else (.5+delta) % 1
        elif control == "wrong_bar":
            for frame in frames:
                if .12 < frame["row"]["blue"][0] < .3:
                    frame["row"]["bar"][1] = .01
        elif control == "skipped_motion":
            broken["frames"] = frames[:2]+frames[-2:]
        elif control in ("stale_start", "stale_end"):
            broken["windows"][control.removeprefix("stale_")]["frame"] += 1
        elif control == "duplicate_timestamp":
            # Preserve ordering within each frame and across analysis/request.
            t = frames[0]["analyzed"] = frames[0]["seconds"]
            frames[1].update(requested=t, seconds=t, analyzed=t)
        elif control == "earlier_match":
            samples = broken["probes"][-1]["samples"]
            t = samples[-1]["requested"]
            samples.insert(-1, dict(requested=t, seconds=t, analyzed=t, row=record["initial"]))
        elif control == "late_enumeration":
            broken["probes"][-1]["enumerated"] = record["before_sample"] + .1
        elif control == "missing_initial_bar":
            broken["probes"][-1]["samples"][-1]["row"]["bar"][0] = 0
        elif control == "late_first_frame":
            broken["first_visible"] = record["before_sample"] + .1
        elif control == "missing_click":
            del broken["click"]
        elif control == "truncated":
            del frames[len(frames)//2:]
        else:
            masks.corrupt(broken, control)
    return reject_corruptions(record, name, controls, corrupt, transition_result)


def check_advance_controls(record, name):
    controls = ["wrong_page", "wrong_color", "lost_window", "wrong_target", "gap", "truncated", "reappeared"]
    if name.endswith("_click"):
        controls.append("wrong_click")

    def corrupt(broken, control):
        frames = broken["frames"]
        if control == "wrong_click":
            broken["click"][0] = 0
        elif control == "wrong_page":
            frames[-1]["page"] = 1
        elif control == "wrong_color":
            frames[-1]["marker_grid"][-1] = 0
        elif control == "lost_window":
            frames[-1].pop("marker_grid")
        elif control == "wrong_target":
            broken["uno_targets"][0][0] = "Group 2"
        elif control == "gap":
            frames[-1]["seconds"] += .5
        elif control == "truncated":
            del frames[len(frames)//2:]
        elif name in CHILD_TARGETS:
            frames[-2]["bounds"] = broken["initial"]
        else:
            frames[-2]["rows"] = broken["initial_rows"]
    return reject_corruptions(record, name, controls, corrupt, vector_result if name in CHILD_TARGETS else copy_result)


def check_vector_controls(record, name):
    controls = ["initial", "wrong_axis", "stale_endpoint", "lost_scale", "wrong_speed",
                "skipped_motion", "missing_click", "truncated"]
    if name in NESTED_PATHS:
        controls.remove("lost_scale")
        if name.endswith("_click"):
            controls.append("wrong_click")

    def corrupt(broken, control):
        frames = broken["frames"]
        if control == "initial":
            broken["initial"][0] += 100
        elif control == "skipped_motion":
            broken["frames"] = [f for f in frames if f["step"] != 1 or f["seconds"] > 1.5]
        elif control == "truncated":
            del frames[len(frames)//2:]
        elif control == "missing_click":
            frames[-1]["step"] = 3
        elif control == "lost_scale":
            frames[-1]["bounds"] = frames[0]["bounds"]
        else:
            for frame in frames:
                box = frame["bounds"]
                if control == "wrong_speed":
                    frame["seconds"] *= 1.75
                elif control == "wrong_axis":
                    box[2],box[3] = box[5]-box[3],box[5]-box[2]
                elif frame["step"] == 2 or name in NESTED_PATHS and frame["seconds"] > 1.4:
                    box[0] += round(box[4]*.03)
                    box[1] += round(box[4]*.03)
    return reject_corruptions(record, name, controls, corrupt, vector_result)


def reject_corruptions(record, name, controls, corrupt, evaluate):
    from copy import deepcopy
    for control in controls:
        broken = deepcopy(record)
        corrupt(broken, control)
        try:
            evaluate(broken, name)
        except AssertionError:
            continue
        raise AssertionError((name, "Accepted corrupted evidence", control))
    return controls


def verify_measurements(record, name, evaluate):
    for key, value in evaluate(record, name).items():
        assert record[key] == value, (name, key)


def check_capture_controls(record, name):
    controls = ["mixed_advance", "before_capture", "after_decode", "missing_initial_shape"]
    if "clicks" in record:
        controls.extend(["wrong_scale_frame", "wrong_marker_bound"])

    def corrupt(broken, control):
        frames = broken["frames"]
        if control == "mixed_advance":
            frames[1]["advance"] += .001
        elif control == "before_capture":
            frames[0]["requested"] = frames[0]["seconds"] + .001
        elif control == "after_decode":
            frames[0]["decoded"] = frames[0]["seconds"] - .001
        elif control == "missing_initial_shape":
            broken["initial_rows"][0].pop()
        elif control == "wrong_scale_frame":
            broken["clicks"][0]["start08"][1]["frame"] += 1
        else:
            broken["clicks"][1]["end94"][2]["previous_request"] += .001

    return reject_corruptions(record, name, controls, corrupt,
                              lambda row, case: verify_measurements(row, case, copy_result))


def copy_result(record, name):
    """Compare both rows on both clicks, including the stationary pair."""
    *_, w, h = record["initial"]
    width = min(w, h*16/9)
    height = width*9/16
    reversed_order = name.startswith("reversed_")
    assert len(record["initial_rows"]) == 2
    for i, row in enumerate(record["initial_rows"]):
        assert len(row) == 2
        for (left,right,top,bottom), cx, dx, dy in zip(row, (.2,.8), (.1,.05), (.2,.1)):
            assert abs((right-left)/width-dx) < .008 and abs((bottom-top)/height-dy) < .01
            assert abs((left+right-w)/(2*width)+.5-cx) < .008
            assert abs((top+bottom-h)/(2*height)+.32*i) < .008
    sequence = [frame["click"] for frame in record["frames"]]
    decoded = {}
    calls = {}
    for frame in record["frames"]:
        key = frame["click"]
        assert 0 <= frame["advance"] == calls.setdefault(key, frame["advance"])
        assert decoded.get(key, frame["advance"]) <= frame["requested"] <= frame["seconds"] <= frame["decoded"]
        decoded[key] = frame["decoded"]
    if name in GROUPS["grouped"] and record["reader"] == "LibreOffice Impress":
        pairs = [(3,4),(6,7)]
        if reversed_order:
            pairs.reverse()
        expected = []
        for red, blue in pairs:
            expected.extend([[f"Shape {red}",6,1.2], [f"Shape {red}",8,1.2], [f"Shape {blue}",6,.8]])
        assert record["uno_targets"] == expected
        if set(sequence) == {0}:
            return skipped_group(record, "rows", record["initial_rows"], [[None,None],[None,None]], 4.2)
    assert set(sequence) == {0,1} and sequence == sorted(sequence)
    times = []
    deviations = []
    for click in (0, 1):
        active = 1-click if reversed_order else click
        previous = [0., 0., 0.]
        crossings = {"start08": [None]*3, "end94": [None]*3}
        previous_request = 0.
        middle = [False]*3
        elapsed = 0.
        for index, frame in enumerate(record["frames"], 1):
            if frame["click"] != click:
                continue
            assert elapsed < frame["seconds"] < elapsed + .45
            elapsed = frame["seconds"]
            assert frame["rows"] and len(frame["rows"]) == 2 and all(all(row) for row in frame["rows"]), (click, elapsed, frame["rows"])
            for row, (red, blue) in enumerate(frame["rows"]):
                l, r, t, b = red
                x, z, u, v = blue
                cy = h/2-row*.32*height
                assert abs((t+b)/2-cy) < 7 and abs((u+v)/2-cy) < 7
                assert abs((z-x)/width-.05) < .008 and abs((v-u)/height-.1) < .01
                motion = ((l+r-w)/(2*width)+.3)/.4
                scale = (r-l)/(.1*width)-1
                marker = ((x+z-w)/(2*width)-.3)/.1
                assert abs(((b-t)/(.2*height)-1)*2-scale) < .12
                progress = [motion, scale, marker]
                if row != active:
                    assert all(abs(p-click) < .06 for p in progress), (click, row, elapsed, progress)
                    continue
                for i, p in enumerate(progress):
                    assert previous[i]-.06 <= p <= 1.06, (click, elapsed, progress)
                    middle[i] |= .2 < p < .8
                    for metric, crossed in (("start08", p > .08), ("end94", p >= .94)):
                        if crossed and crossings[metric][i] is None:
                            # Either bitmap could reflect any instant during its capture.
                            crossings[metric][i] = dict(frame=index, previous_request=previous_request,
                                                        captured=elapsed, progress=p)
                previous = progress
            previous_request = frame["requested"]
        assert elapsed >= 4.1 and all(middle) and all(abs(p-1)<.06 for p in previous), (click, previous)
        for i, (begin, duration) in enumerate(((0,1.2),(1.55,1.2),(3.,.8))):
            for metric, fraction in (("start08", .08), ("end94", .94)):
                window = crossings[metric][i]
                expected = begin + duration * fraction
                actual = window["captured"]
                if abs(actual - expected) >= .33:
                    # Keep the strict first-frame gate even if the interval straddles the limit.
                    reason = ("early" if actual < expected else
                              "late" if window["previous_request"] >= expected + .33 else "unresolved")
                    deviations.append(dict(click=click, effect=i, metric=metric, actual=actual,
                                           expected=expected, reason=reason))
        times.append(crossings)
    if deviations:
        # Only classify a timing miss after both rows and the complete trajectory check out.
        assert record["reader"] == "LibreOffice Impress", deviations
        return dict(clicks=times, deviations=deviations, result="copy_timing_difference")
    return dict(clicks=times, result="reversed_copies_detected" if reversed_order else "passed")


def sample_copies(hwnd, advance, running, record, name, slide_number):
    for click in (0, 1):
        start = perf_counter()
        advance()
        advanced = perf_counter() - start
        while True:
            marker_grid = [] if "uno_targets" in record else None
            frame = dict(click=click, origin=start, advance=advanced, requested=perf_counter()-start)
            rows = bounds(hwnd, pairs=True, marker_grid=marker_grid, capture=frame)
            assert rows is not None
            elapsed = frame["seconds"]
            frame.update(rows=rows, decoded=perf_counter()-start)
            if marker_grid:
                frame.update(marker_grid=marker_grid, page=slide_number())
            record["frames"].append(frame)
            if elapsed >= 4.2:
                break
            sleep(max(0, elapsed + .055 - (perf_counter() - start)))
        assert running()
        # Do not advance a second time after reaching the marker slide.
        if click == 0 and "uno_targets" in record and rows == [[None,None],[None,None]]:
            break
    record.update(copy_result(record, name))
    print(name, record["result"], flush=True)


def sample(handles, advance, running, path, report, reader, version, negative, targets=None, slide_number=None, advance_ms=None, *, windowed=False, imported=None):
    opened = perf_counter()
    evidence = {"result": "incomplete", "reader": reader, "version": version,
                "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
                "frames": []}
    report.write_text(json.dumps(evidence), encoding="utf-8")
    if path.stem in masks.EFFECTS and reader == "LibreOffice Impress":
        if path.stem in masks.RAW_EFFECTS:
            evidence["imported"] = imported
        evidence["windowed"] = windowed
        evidence["gl_disabled"] = "SAL_DISABLEGL" in os.environ
    print("Waiting for first frame",flush=True)
    try:
        if path.stem in TIMERS:
            probes = evidence["probes"] = []
            # Measure the first visible slide independently. Do not reset
            # the deadline or subtract startup costs from the acceptance gate.
            while perf_counter()-opened < 2:
                first_hwnd, row = red_slide(handles, opened, probes)
                if row:
                    evidence["first_visible"] = first_visible(probes)
                    break
                sleep(.025)
            else:
                raise AssertionError("No initial slide within two seconds")
        sleep(max(0, 2-(perf_counter()-opened)))
        assert running(), "No live slideshow on the first slide after two seconds"
        if path.stem in GROUPS["push"] or path.stem in TIMERS:
            assert slide_number() == 1
            hwnd, first = red_slide(handles, effect=path.stem)
            assert first, "No red slide with a white bar"
            if path.stem in TIMERS:
                assert hwnd == first_hwnd, "Slideshow window changed before sampling"
            evidence["initial"] = first
            start = perf_counter()
            evidence["before_sample"] = start-opened
            timer = TIMERS.get(path.stem)
            if advance_ms is not None:
                evidence["uno_advance_ms"] = advance_ms
            if path.stem in CLICK_TESTS:
                rect = w.RECT()
                assert hwnd in handles() and get_rect(hwnd,c.byref(rect))
                evidence["click"] = [rect.right//2, rect.bottom//2]
                click_at(hwnd, *evidence["click"])
            elif timer is None:
                advance()
            evidence["advance_seconds"] = perf_counter() - start
            while True:
                capture = {"origin": start}
                requested = perf_counter() - start
                row = bounds(hwnd, transition=path.stem, capture=capture)
                elapsed = perf_counter()-start
                evidence["frames"].append(dict(**capture, requested=requested, analyzed=elapsed, row=row))
                if capture["seconds"] >= (timer/1000+.5 if timer else 2.5):
                    break
                sleep(.025)
            evidence["final_slide"] = slide_number()
            if timer:
                # Retain both capture windows even when the timing gate fails.
                evidence["windows"] = timer_windows(evidence)
            evidence.update(transition_result(evidence, path.stem))
            print(path.stem, evidence["result"], evidence["end"], flush=True)
            return
        # Reject the presenter console and the editor. The initial slide is
        # letterboxed 16:9, with a 10% x 20% rectangle centred at (20%, 50%).
        copies = path.stem in GROUPS["copies"] or path.stem in GROUPS["grouped"]
        for hwnd in handles():
            if copies:
                rows = bounds(hwnd, pairs=True)
                if not rows or not all(all(row) for row in rows):
                    continue
                rect = w.RECT()
                get_rect(hwnd, c.byref(rect))
                first = rows[0][0] + [rect.right,rect.bottom]
            else:
                first = bounds(hwnd)
            if not first:
                continue
            l,r,t,b,wid,ht = first
            width = min(wid,ht*16/9)
            height = width*9/16
            if (abs((r-l)/width-.1)<.01 and abs((b-t)/height-.2)<.01 and
                abs(((l+r)/2-wid/2)/width+.30)<.01 and abs((t+b)/2-ht/2)<8):
                break
        else:
            raise AssertionError("Initial red rectangle not found in slideshow")
        evidence["initial"] = first
        if copies:
            if targets is not None:
                evidence["uno_targets"] = targets
            evidence["initial_rows"] = rows
            sample_copies(hwnd, advance, running, evidence, path.stem, slide_number)
            return
        if path.stem in PROJECTED or path.stem in GROUPS["vectors"] or path.stem in NESTED_PATHS:
            if targets is not None:
                evidence["uno_targets"] = targets
            for step in ((1,) if path.stem in NESTED_PATHS else (1,2)):
                before = bounds(hwnd, diagonal=True)
                sleep(.25)
                assert running() and before and before == bounds(hwnd, diagonal=True)
                start = perf_counter()
                if path.stem in NESTED_PATHS and path.stem.endswith("_click"):
                    assert hwnd in handles()
                    evidence["click"] = [wid//2,ht//2]
                    click_at(hwnd, *evidence["click"])
                else:
                    advance()
                while True:
                    marker_grid = [] if path.stem in CHILD_TARGETS and targets else None
                    frame = bounds(hwnd, diagonal=True, marker_grid=marker_grid)
                    elapsed = perf_counter()-start
                    assert running() and (frame or marker_grid), (step, elapsed)
                    observation = dict(step=step, seconds=elapsed, bounds=frame)
                    if marker_grid:
                        observation.update(marker_grid=marker_grid, page=slide_number())
                    evidence["frames"].append(observation)
                    if elapsed >= 1.65:
                        break
                    sleep(.04)
            evidence.update(vector_result(evidence, path.stem))
            print(path.stem, evidence["result"], evidence.get("motion94"), evidence.get("scale94"), flush=True)
            return
        if path.stem in GROUPS["trigger"]:
            click_shapes(hwnd, handles, running, evidence, path.stem)
            return
        cascade = path.stem in GROUPS["cascade"]
        joining = path.stem in GROUPS["join"]
        repeating = path.stem in PASSES
        chained = joining or repeating or cascade or path.stem in ("dependency", "stretched")
        scale_duration = 2.2 if path.stem == "long_scale" else 1.2
        if cascade or joining:
            marker = bounds(hwnd, blue=True)
            assert marker and abs(((marker[0]+marker[1])-wid)/(2*width)-.30)<.01
            evidence["marker"] = marker
            marker_start = marker_done = None
            marker_middle = False
            previous = 0
        duration = 2.2 if path.stem == "stretched" else 1.2
        for step in ((1,) if chained else (1,2)):
            before = bounds(hwnd)
            sleep(.25)
            assert before == bounds(hwnd), "Advanced before click"
            advance()
            start=perf_counter()
            done = None
            scale_start = scale_done = None
            scale_middle = False
            middle = False
            last = 0
            while True:
                elapsed = perf_counter()-start
                frame = bounds(hwnd)
                assert frame, "Missing rectangle"
                x,z,y,q,_,_ = frame
                movement = ((x+z)-(l+r))/(2*width)
                sx, sy = (z-x)/(r-l), (q-y)/(b-t)
                evidence["frames"].append(dict(click=step,seconds=elapsed,rect=frame[:4]))
                assert abs((y+q-t-b)/height)<.025
                if repeating or joining:
                    if joining:
                        blue = bounds(hwnd, blue=True)
                        assert blue, "Missing blue marker"
                        evidence["frames"][-1]["blue"] = blue[:4]
                    if elapsed >= (4.4 if joining else 5.8):
                        assert running()
                        measured = parallel(evidence, path.stem) if joining else repetition(evidence, PASSES[path.stem])
                        failure = {"early_join":"early_join_detected", "rounded":"rounding_detected",
                                   "uncapped":"limit_loss_detected", "single_pass":"missing_repeat_detected"}
                        evidence.update(measured, result=failure[path.stem] if negative else "passed")
                        print(f"{reader} {path.stem}: {measured}", flush=True)
                        return
                    sleep(.055)
                    continue
                if cascade:
                    blue = bounds(hwnd, blue=True)
                    assert blue and abs(blue[1]-blue[0]-marker[1]+marker[0]) < 7
                    evidence["frames"][-1]["blue"] = blue[:4]
                    tail = ((blue[0]+blue[1])-(marker[0]+marker[1]))/(.2*width)
                    assert previous-.08 <= tail <= 1.08
                    previous = tail
                    if negative:
                        if tail > .25 and 1.08 < sx < 1.85 and abs(movement-.4)<.02:
                            evidence["result"] = "bypass_detected"
                            print(f"{reader} detected skipped dependency",flush=True)
                            return
                        assert elapsed < 2.6, "Expected blue movement during scale"
                    elif tail > .08:
                        assert scale_done and abs(sx-2)<.08
                        if marker_start is None:
                            marker_start = elapsed
                        marker_middle |= .2 < tail < .8
                        if tail >= .94 and marker_done is None:
                            marker_done = elapsed
                elif negative:
                    if path.stem == "early":
                        if .07 < movement < .36 and sx > 1.12 and sy > 1.04:
                            evidence["result"] = "early_scale_detected"
                            print(f"{reader} detected scale during motion", flush=True)
                            return
                        assert elapsed < 1.25, "Expected overlapping motion and scale"
                        sleep(.08)
                        continue
                    # Only accept the specific failure signature. A failed load,
                    # stalled player or missing shape never counts as detection.
                    assert abs(movement) < .015, "Control moved before scaling"
                    if sx > 1.25 and sy > 1.10:
                        evidence["result"] = "reversed_order_detected"
                        print(f"{reader} rejected reversed effect order", flush=True)
                        return
                    assert elapsed < 1.65, "Reversed effect did not play"
                    sleep(.08)
                    continue
                if chained:
                    progress = movement/.4
                    assert abs((sy-1)*2-(sx-1)) < .14
                    if sx > 1.08:
                        assert abs(progress-1) < .04 and done is not None
                        if scale_start is None:
                            scale_start = elapsed
                        scale_middle |= 1.2 < sx < 1.8
                        if sx >= 1.94 and scale_done is None:
                            scale_done = elapsed
                    middle |= .2 < progress < .8 and .12 < elapsed < duration
                    if elapsed >= duration + scale_duration + (2 if cascade else .8):
                        assert middle and done and abs(done-duration) < .32, done
                        assert scale_start and .30 < scale_start-done < .80, (done, scale_start)
                        assert scale_middle and scale_done and abs(scale_done-done-scale_duration-.35) < .28
                        assert abs(sx-2) < .08 and abs(sy-1.5) < .08 and abs(progress-1)<.04
                        assert running()
                        if cascade:
                            assert marker_middle and marker_done and abs(tail-1)<.08
                            assert .18 < marker_start-scale_done < .68
                            assert abs(marker_done-scale_done-1.05)<.28
                            evidence.update(marker08=marker_start,marker94=marker_done)
                            print(f"Blue marker {marker_start:.3f} to {marker_done:.3f}",flush=True)
                        evidence.update(result="passed", motion94=done, scale08=scale_start, scale94=scale_done)
                        print(f"{reader} {path.stem} motion {done:.3f}, scale {scale_start:.3f} to {scale_done:.3f}", flush=True)
                        return
                elif step == 1:
                    progress=movement/.4
                    assert abs(sx-1)<.08 and abs(sy-1)<.08
                else:
                    assert abs(movement-.4)<.015
                    progress=sx-1
                    assert abs((sy-1)*2-progress)<.14
                assert last-.08<=progress<=1.10, (step,elapsed,progress)
                last=progress
                middle |= .2<progress<.8 and .12<elapsed<1.2
                if progress>=.94 and done is None:
                    done=elapsed
                if not chained and elapsed>=1.65:
                    break
                sleep(.08)
            assert middle and done and .85<=done<=1.55 and abs(last-1)<.08, (step,done,last)
            assert running()
            print(f"{reader} click {step}: reached 94% at {done:.3f}s, final bounds {frame[:4]}", flush=True)
        evidence["result"]="passed"
    finally:
        report.write_text(json.dumps(evidence, indent=2), encoding="utf-8")


TARGET_GROUPS = (*NESTED, "copies", "grouped")


def target_paths(root, name, observed):
    """Resolve timing targets through the shape tree, independently of display names."""
    objects = {}

    def collect(container, parents):
        for shape in container:
            kind = shape.tag.rsplit("}",1)[-1]
            if kind not in ("sp","grpSp"):
                continue
            identity = shape.find("./*/{*}cNvPr")
            key = int(identity.attrib["id"])
            assert key not in objects, "duplicate drawing ID"
            objects[key] = dict(id=key, name=identity.attrib["name"], parents=parents, group=kind=="grpSp")
            if kind == "grpSp":
                collect(shape, parents+[key])

    collect(root.find("{*}cSld/{*}spTree"), [])
    targets = []
    for node in root.find("{*}timing").iter():
        behavior = node.find("{*}cBhvr")
        if behavior is None:
            continue
        kind = node.tag.rsplit("}",1)[-1]
        target = int(behavior.find("{*}tgtEl/{*}spTgt").attrib["spid"])
        assert target in objects, "missing drawing ID"
        targets.append(dict(objects[target], effect=kind, ms=int(behavior.find("{*}cTn").attrib["dur"])))
    if name in NESTED_PATHS:
        paths = [([2,3],4,False) if name in CHILD_TARGETS else ([],2,True)]
    else:
        grouped = name in GROUPS["grouped"]
        ids = (3,4,6,7) if grouped else (2,3,4,5)
        if name.startswith("reversed_"):
            ids = ids[2:] + ids[:2]
        paths = [([red-1] if grouped else [],key,name=="group_targets")
                 for red,blue in (ids[:2],ids[2:]) for key in (red,red,blue)]
    assert [(t["parents"], t["id"], t["group"]) for t in targets] == paths, "wrong animation target path"
    if observed is not None:
        types = {"animMotion":6, "animScale":8}
        assert [[t["name"],types[t["effect"]],t["ms"]/1000] for t in targets] == observed, "UNO target mismatch"
    return targets


def inspect_targets(package, observed):
    from xml.etree import ElementTree as ET
    from zipfile import ZipFile

    with ZipFile(package) as archive:
        root = ET.fromstring(archive.read("ppt/slides/slide1.xml"))
    paths = target_paths(root, package.stem, observed)
    # Keep all IDs, names, timing and geometry. Reparent the first targeted
    # child, or put its top-level group under a new outer group. UNO's flat
    # target list alone cannot tell these versions apart.
    tree = root.find("{*}cSld/{*}spTree")
    path = paths[0]
    if path["parents"]:
        owner = next(g for g in tree.iterfind(".//{*}grpSp") if
                     int(g.find("{*}nvGrpSpPr/{*}cNvPr").get("id")) == path["parents"][-1])
        child = next(s for s in owner.findall("{*}sp") if
                     int(s.find("{*}nvSpPr/{*}cNvPr").get("id")) == path["id"])
        owner.remove(child)
        tree.append(child)
    else:
        prefix = tree.tag.removesuffix("spTree")
        container = ET.Element(prefix+"grpSp")
        ET.SubElement(ET.SubElement(container,prefix+"nvGrpSpPr"),prefix+"cNvPr",id="900",name="Wrapper")
        for item in list(tree):
            if item.tag in (prefix+"sp",prefix+"grpSp"):
                tree.remove(item)
                container.append(item)
        tree.append(container)
    try:
        target_paths(root,package.stem,observed)
    except AssertionError as error:
        assert str(error) == "wrong animation target path", error
    else:
        raise AssertionError("Reparented target accepted")
    return paths


MASK_ARTIFACTS = {"black_page_seam", "dissolve_tiles_reverted", "outgoing_spin_before_newsflash", "cut_instead_of_zoom",
                  "white_before_fade", "cut_instead_of_flip", "fade_instead_of_flip", "late_fade_start",
                  "corner_slide_instead_of_strips", "black_comb_seam", "reappearing_bars", "spoke_edge_flash", "last_frame_reverted"}


def verify_group(source, directory, reports, reader, *, capturing=False, windowed=False):
    """Bind results to the current packages and check relative timing across runs."""
    expected = group_cases(source.stem)
    raw = {name: (reports / (name + "-evidence.json")).read_bytes() for name in expected}
    if reader == "LibreOffice Impress" and not capturing:
        import sys
        from pathlib import Path
        sys.path.insert(0, str(Path(__file__).resolve().parents[2]/"tests/office"))
        try:
            from run_checks import verify_playback_session
        finally:
            sys.path.pop(0)
        session = (reports / (source.stem + ".session.jsonl")).read_bytes()
        events = [json.loads(line) for line in session.splitlines()]
        verify_playback_session(events, {name: hashlib.sha256(data).hexdigest() for name, data in raw.items()},
                                windowed=windowed)
    records = {}
    for name, status in expected.items():
        evidence = json.loads(raw[name])
        package = directory / (name + ".pptx")
        assert evidence["reader"] == reader
        if reader == "LibreOffice Impress" and not capturing:
            evidence["session_sha256"] = hashlib.sha256(session).hexdigest()
        if reader == "LibreOffice Impress" and name in masks.EFFECTS:
            assert evidence.get("windowed") is windowed, "Wrong Impress recording mode"
        if reader == "LibreOffice Impress" and (source.stem == "grouped" or name in CHILD_TARGETS) and evidence["result"] == "group_children_not_played":
            assert evidence["uno_targets"]
        elif reader == "LibreOffice Impress" and source.stem in ("copies", "grouped") and evidence["result"] == "copy_timing_difference":
            assert evidence["deviations"]
        elif reader == "LibreOffice Impress" and name in masks.EFFECTS:
            # The effect, reader, geometry and any reported artifacts are
            # checked together by transition_result below.
            assert evidence["result"] in {"passed", "black_instead_of_outgoing",
                                           "four_boxes_instead_of_plus"} | MASK_ARTIFACTS
        elif reader == "LibreOffice Impress" and name == "click_disabled" and evidence["result"] == "advanced_despite_click_disabled":
            assert evidence["click"]
        else:
            assert evidence["result"] == status, name
        assert evidence["frames"] and evidence["sha256"] == hashlib.sha256(package.read_bytes()).hexdigest(), name
        if source.stem in TARGET_GROUPS:
            evidence["target_paths"] = inspect_targets(package, evidence.get("uno_targets"))
        records[name] = evidence
    assert len({r["version"] for r in records.values()}) == 1
    assert records[source.stem]["sha256"] == hashlib.sha256(source.read_bytes()).hexdigest()
    evaluate = {**dict.fromkeys(PROJECTED.keys() | NESTED.keys(), vector_result), "push": transition_result, "timed_push": transition_result,
                "copies": copy_result, "grouped": copy_result, "vectors": vector_result,
                "trigger": trigger_result, "join": parallel}.get(source.stem)
    if source.stem in masks.EFFECTS:
        evaluate = transition_result
    if evaluate:
        for name, record in records.items():
            verify_measurements(record, name, evaluate)
            if name in masks.SLIDES or name == "fade":
                # Blind control for p:random, with original package, import
                # and capture provenance already verified above.
                inferred = masks.pixel_result(record,None)
                assert inferred["choice"] == ("fade" if name=="fade" else record["choice"])
                assert inferred["result"] == record["result"]
            if not capturing and name in masks.SLIDES:
                native = masks.native_seams(record["frames"],record["incoming_side"])
                assert [e["seconds"] for e in native if e["on_grid"]] == [t for t,_ in record["seams"]]
                record["native_seams"] = native
                if native:
                    assert reader == "LibreOffice Impress", "PowerPoint page seam"
                    record["result"] = "black_page_seam"
    if source.stem in NESTED:
        for name in (source.stem,source.stem+"_group"):
            assert records[name]["sha256"] == records[name+"_click"]["sha256"]
    if source.stem == "timed_push":
        base = records["timed_push"]
        blocked = records["click_disabled"]
        assert blocked["sha256"] == base["sha256"]
        reference = base if blocked["result"] == "passed" else records["click_enabled"]
        later = records["later_push"]
        # Timers start at show launch. Account for any difference in the
        # time spent locating the correct window before sampling began.
        # A truncated UNO timer still fails the separate precision check.
        delay = (later.get("uno_advance_ms", TIMERS["later_push"])-TIMERS["timed_push"])/1000
        for metric in ("start", "end"):
            shift = later[metric]+later["before_sample"]-base[metric]-base["before_sample"]
            assert abs(shift-delay) < .3, (metric, shift, delay)
            assert abs(blocked[metric]-reference[metric]) < .3
    if source.stem == "push":
        for effect in ("push", "cover", "pull"):
            assert records[effect]["incoming_side"] != records["right_"+effect]["incoming_side"]
        assert abs(records["push"]["end"]-records["quick_push"]["end"]-.8) < .28
    if source.stem == "trigger":
        assert records["blue_first"]["sha256"] == records["trigger"]["sha256"]
    if source.stem == "join":
        for name, red, blue in (("long_red", 1, 0), ("long_blue", 0, 1.4), ("early_join", 0, 0)):
            scale = -1.2 if name == "early_join" else 1
            for key, delta in (("motion94", red), ("marker94", blue), ("scale08", scale), ("scale94", scale)):
                assert abs(records[name][key] - records["join"][key] - delta) < .32, (name, key)

    if source.stem in PASSES:
        for name, record in records.items():
            for key, value in repetition(record, PASSES[name]).items():
                assert record[key] == value
            shift = 1.2 * (PASSES[name] - PASSES[source.stem])
            for key in ("motion94", "scale08", "scale94"):
                assert abs(record[key] - records[source.stem][key] - shift) < .32, (name, key)

    if source.stem == "dependency":
        for key in ("motion94", "scale08", "scale94"):
            shift = records["stretched"][key] - records["dependency"][key]
            assert abs(shift - 1) < .32, (key, shift)

    if source.stem == "cascade":
        for key in ("motion94", "scale08", "scale94", "marker08", "marker94"):
            shift = records["long_scale"][key] - records["cascade"][key]
            expected_shift = 0 if key in ("motion94", "scale08") else 1
            assert abs(shift - expected_shift) < .32, (key, shift)
    return records


if __name__ == "__main__":
    # Recreate control packages with the same Python runtime used for the
    # show. Reject stale frames or a partial suite, without opening the GUI.
    from pathlib import Path
    import sys
    import tempfile

    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--windowed", action="store_true", help="Check only preview-window mask evidence")
    subset = parser.add_mutually_exclusive_group()
    subset.add_argument("--masks", nargs="+", choices=sorted(masks.EFFECTS),
                        help="Verify specified 2D transitions, without claiming a full run")
    subset.add_argument("--compare-random", type=Path, help="Compare two independent random transition captures")
    subset.add_argument("--timers", action="store_true", help="verify automatic and click-driven page advance")
    subset.add_argument("--copies", action="store_true", help="Verify direct copies, reversed order and group targets")
    subset.add_argument("--group-targets", action="store_true", help="Verify only the 13 group/child comparisons")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions required")
    if args.windowed and not (args.masks or args.compare_random):
        parser.error("--windowed requires --masks or --compare-random")
    folder = args.folder.resolve(strict=True)
    reports = folder / "windowed" if args.windowed else folder
    if args.compare_random:
        summary = reports / "impress-random-comparison.json"
        summary.write_text('{"result":"incomplete"}', encoding="utf8")
        def sample_choice(root):
            path = root / "random.pptx"
            evidence = root / "windowed" if args.windowed else root
            with tempfile.TemporaryDirectory() as tmp:
                list(cases(path, Path(tmp)))
                return verify_group(path, Path(tmp), evidence, "LibreOffice Impress",
                                    windowed=args.windowed)["random"]
        comparison = masks.compare_choices(sample_choice(folder),sample_choice(args.compare_random.resolve(strict=True)))
        summary.write_text(json.dumps(comparison,indent=2),encoding="utf8")
        print(comparison)
        raise SystemExit(0 if comparison["result"]=="distinct_patterns" else 2)
    if args.masks:
        suite, groups = "masks", args.masks
    elif args.copies:
        suite, groups = "copies", ("copies",)
    elif args.group_targets:
        suite, groups = "group-targets", TARGET_GROUPS
    elif args.timers:
        suite, groups = "timers", ("timed_push",)
    else:
        suite, groups = "full", GROUPS
    summary = reports / ("impress-playback.json" if suite == "full" else f"impress-{suite}.json")
    summary.write_text('{"result":"incomplete"}', encoding="utf8")
    measured = {}
    controls = {}
    vector_controls = {}
    advance_controls = {}
    capture_controls = {}
    with tempfile.TemporaryDirectory() as tmp:
        for group in groups:
            source = folder / (group + ".pptx")
            list(cases(source, Path(tmp)))
            records = verify_group(source, Path(tmp), reports, "LibreOffice Impress", windowed=args.windowed)
            for name, record in records.items():
                if group in ("copies", "grouped"):
                    capture_controls[name] = check_capture_controls(record, name)
                if group in ("push", "timed_push") or args.masks:
                    controls[name] = check_transition_controls(record, name)
                if record["result"] == "group_children_not_played":
                    advance_controls[name] = check_advance_controls(record, name)
                elif group in PROJECTED or group == "vectors" or group in NESTED:
                    vector_controls[name] = check_vector_controls(record, name)
                measured[name] = {k:v for k,v in record.items() if k != "frames"}
                measured[name]["frames"] = len(record["frames"])
                measured[name]["evidence_sha256"] = hashlib.sha256(
                    (reports / (name + "-evidence.json")).read_bytes()).hexdigest()
    assert len({r["version"] for r in measured.values()}) == 1
    if args.windowed:
        assert len({r["session_sha256"] for r in measured.values()}) == 1, "Mixed windowed sessions"
    if suite in ("full", "masks"):
        assert all(measured[key]["gl_disabled"] is False for key in (args.masks or masks.EFFECTS))
    duplicates = [name for name, row in measured.items() if row.get("duplicate_at_origin")]
    missing = [name for name, row in measured.items() if row["result"] == "group_children_not_played"]
    early = [name for name, row in measured.items() if row["result"] == "advanced_despite_click_disabled"]
    precision = {name: [timer, measured[name]["uno_advance_ms"]] for name, timer in TIMERS.items()
                 if "timed_push" in groups and timer != measured[name]["uno_advance_ms"]}
    for name in precision:
        measured[name]["result"] = "timer_precision_loss"
    late = {name: row["deviations"] for name, row in measured.items() if row["result"] == "copy_timing_difference"}
    black = {name:row["first_black"] for name,row in measured.items() if row.get("first_black") is not None}
    artifacts = {name:row["result"] for name,row in measured.items()
                 if row["result"] in MASK_ARTIFACTS}
    discrepancies = set(artifacts) | set(missing) | set(early) | set(precision) | set(late) | set(black)
    directions = {name: row["incoming_side"] for name,row in measured.items()
                  if row.get("direction_differs_from_example")}
    shapes = {name:row["shape"] for name,row in measured.items()
              if row.get("shape",name) != name}
    comparison = dict(transition_artifacts=artifacts, black_backdrops=black, shape_differences=shapes, suite=suite,
                      direction_differences=directions, timing="incomplete" if discrepancies else "passed", cases=measured,
                      timer_precision_loss=precision, copy_timing_differences=late, capture_controls=capture_controls,
                      transition_controls=controls, vector_controls=vector_controls, advance_controls=advance_controls,
                      advanced_despite_click_disabled=early,
                      duplicate_at_origin=duplicates, group_children_not_played=missing,
                      result="playback_difference" if discrepancies else "visual_difference" if duplicates or directions or shapes else "passed")
    summary.write_text(json.dumps(comparison, indent=2), encoding="utf8")
    print(f"Verified timing in {len(measured)-len(discrepancies)}/{len(measured)} Impress slideshow cases, "
          f"transition artifacts: {artifacts}, black backdrops: {black}, shape differences: {shapes}, direction differences: {directions}, timer precision loss: {precision}, disabled click advanced: {early}, copy timing differences: {late}, group children not played: {missing}, duplicate at origin: {duplicates}")
    if discrepancies or shapes:
        sys.exit(2)
