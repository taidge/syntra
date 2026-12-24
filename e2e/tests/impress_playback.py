"""Measure the slideshow window on an interactive Windows test desktop."""
import json
import hashlib
import ctypes as c
from ctypes import wintypes as w
import time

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

def bounds(hwnd, blue=False):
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
        def matches(x,y):
            rgb=pixel(dc,x,y)
            if blue:
                return rgb & 255 < 75 and rgb >> 8 & 255 < 100 and rgb >> 16 & 255 > 185
            return rgb & 255 > 185 and rgb >> 8 & 255 < 75 and rgb >> 16 & 255 < 85
        xs=[x for x in range(0,width,3) if matches(x,height//2)]
        if not xs:
            return None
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


GROUPS = {
    "playback": {"playback": "passed", "reversed": "reversed_order_detected"},
    "dependency": {"dependency": "passed", "stretched": "passed", "early": "early_scale_detected"},
    "cascade": {"cascade": "passed", "long_scale": "passed", "bypass": "bypass_detected"},
}


def cases(path, directory):
    from shutil import copyfile
    names = GROUPS[path.stem]
    for name in names:
        target = directory / (name + ".pptx")
        if name == path.stem:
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
            if entry.filename == "ppt/slides/slide1.xml":
                root = ET.fromstring(data)
                if target.stem == "long_scale":
                    scale, = root.findall(".//{*}animScale/{*}cBhvr/{*}cTn")
                    assert scale.get("dur") == "1200"
                    scale.set("dur", "2200")
                elif target.stem == "bypass":
                    tail, = root.findall(".//{*}cond/{*}tn[@val='60']")
                    tail.set("val", "50")
                elif target.stem == "early":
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


def play(doc, toolkit, path, report, version, negative=False):
    show = doc.Presentation
    show.IsFullScreen = True
    show.IsAutomatic = False
    show.IsEndless = False
    show.AllowAnimations = True
    def handles():
        return {toolkit.getTopWindow(i).getWindowHandle((),1) for i in range(toolkit.TopWindowCount)}

    print("Starting slideshow",flush=True)
    show.start()
    try:
        sample(handles,lambda:show.Controller.gotoNextEffect(),
               lambda:show.isRunning() and show.Controller.CurrentSlideIndex == 0,
               path,report,"LibreOffice Impress",version,negative)
    finally:
        show.end()


def sample(handles, advance, running, path, report, reader, version, negative):
    evidence = {"result": "incomplete", "reader": reader, "version": version,
                "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
                "frames": []}
    report.write_text(json.dumps(evidence), encoding="utf-8")
    print("Waiting for first frame",flush=True)
    try:
        time.sleep(2)
        assert running()
        # Reject the presenter console and the editor. The initial slide is
        # letterboxed 16:9, with a 10% x 20% rectangle centred at (20%, 50%).
        for hwnd in handles():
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
        cascade = path.stem in GROUPS["cascade"]
        chained = cascade or path.stem in ("dependency", "stretched")
        scale_duration = 2.2 if path.stem == "long_scale" else 1.2
        if cascade:
            marker = bounds(hwnd, blue=True)
            assert marker and abs(((marker[0]+marker[1])-wid)/(2*width)-.30)<.01
            evidence["marker"] = marker
            marker_start = marker_done = None
            marker_middle = False
            previous = 0
        duration = 2.2 if path.stem == "stretched" else 1.2
        for step in ((1,) if chained else (1,2)):
            before = bounds(hwnd)
            time.sleep(.25)
            assert before == bounds(hwnd), "Advanced before click"
            advance()
            start=time.monotonic()
            done = None
            scale_start = scale_done = None
            scale_middle = False
            middle = False
            last = 0
            while True:
                elapsed = time.monotonic()-start
                frame = bounds(hwnd)
                assert frame, "Missing rectangle"
                x,z,y,q,_,_ = frame
                movement = ((x+z)-(l+r))/(2*width)
                sx, sy = (z-x)/(r-l), (q-y)/(b-t)
                evidence["frames"].append(dict(click=step,seconds=elapsed,rect=frame[:4]))
                assert abs((y+q-t-b)/height)<.025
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
                        time.sleep(.08)
                        continue
                    # Only accept the specific failure signature. A failed load,
                    # stalled player or missing shape never counts as detection.
                    assert abs(movement) < .015, "Control moved before scaling"
                    if sx > 1.25 and sy > 1.10:
                        evidence["result"] = "reversed_order_detected"
                        print(f"{reader} rejected reversed effect order", flush=True)
                        return
                    assert elapsed < 1.65, "Reversed effect did not play"
                    time.sleep(.08)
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
                time.sleep(.08)
            assert middle and done and .85<=done<=1.55 and abs(last-1)<.08, (step,done,last)
            assert running()
            print(f"{reader} click {step}: reached 94% at {done:.3f}s, final bounds {frame[:4]}", flush=True)
        evidence["result"]="passed"
    finally:
        report.write_text(json.dumps(evidence, indent=2), encoding="utf-8")


def verify_group(source, directory, reports, reader):
    """Bind results to the current packages and check relative timing across runs."""
    expected = GROUPS[source.stem]
    records = {}
    for name, status in expected.items():
        evidence = json.loads((reports / (name + "-evidence.json")).read_text(encoding="utf-8"))
        package = directory / (name + ".pptx")
        assert evidence["reader"] == reader and evidence["result"] == status, name
        assert evidence["frames"] and evidence["sha256"] == hashlib.sha256(package.read_bytes()).hexdigest(), name
        records[name] = evidence
    assert len({r["version"] for r in records.values()}) == 1
    assert records[source.stem]["sha256"] == hashlib.sha256(source.read_bytes()).hexdigest()
    if source.stem == "dependency":
        for key in ("motion94", "scale08", "scale94"):
            shift = records["stretched"][key] - records["dependency"][key]
            assert abs(shift - 1) < .32, (key, shift)

    if source.stem == "cascade":
        for key in ("motion94", "scale08", "scale94", "marker08", "marker94"):
            shift = records["long_scale"][key] - records["cascade"][key]
            expected_shift = 0 if key in ("motion94", "scale08") else 1
            assert abs(shift - expected_shift) < .32, (key, shift)
